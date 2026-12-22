//! Port pins, external interrupts and pin-change interrupts.
use crate::{Avr, Event, Pin, chip, io};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Port {
    pub ddr: u8,
    pub port: u8,
    /// Pins that something outside the chip holds, and their levels.
    driven: u8,
    input: u8,
    /// Pins that a timer or UART took over, and their levels.
    taken: u8,
    taken_level: u8,
    /// Pins that a UART made an output, whatever DDRx says.
    forced: u8,
    levels: u8,
    outputs: u8,
    before: u8,
    changed_at: u64,
}

impl Port {
    /// The input latch follows a pin with a delay, so a pin read right after a write is old.
    pub fn read(&self, at: u64) -> u8 {
        if self.changed_at == at { self.before } else { self.levels }
    }

    pub fn restart(&mut self) {
        *self =
            Self { driven: self.driven, input: self.input, levels: self.levels, outputs: self.outputs, ..*self };
        (self.ddr, self.port, self.taken, self.forced) = (0, 0, 0, 0);
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct External {
    pub flags: u8,
    pub change_flags: u8,
}

const PULL_UP_DISABLE: u8 = 0x10;

impl Avr {
    /// Drive a pin from outside, or let go of it with `None`.
    pub fn drive(&mut self, pin: Pin, level: Option<bool>) {
        let port = &mut self.ports[pin.index()];
        let mask = pin.mask();
        port.driven = if level.is_some() { port.driven | mask } else { port.driven & !mask };
        port.input = if level == Some(true) { port.input | mask } else { port.input & !mask };
        self.settle(pin.index(), self.cycle);
    }

    /// The level on a pin. A floating input reads low.
    pub fn level(&self, pin: Pin) -> bool {
        self.ports[pin.index()].levels & pin.mask() != 0
    }

    /// Whether the chip drives this pin.
    pub fn is_output(&self, pin: Pin) -> bool {
        self.ports[pin.index()].outputs & pin.mask() != 0
    }

    /// Whether the chip's own pull-up holds this pin.
    pub fn has_pull_up(&self, pin: Pin) -> bool {
        let port = &self.ports[pin.index()];
        !port.outputs & port.port & pin.mask() != 0 && self.data[usize::from(io::MCUCR)] & PULL_UP_DISABLE == 0
    }

    /// Whether something outside pulls this input low.
    pub(crate) fn is_held_low(&self, pin: Pin) -> bool {
        let port = &self.ports[pin.index()];
        !port.outputs & port.driven & !port.input & pin.mask() != 0
    }

    /// Let a UART make a pin its output, or give it back.
    pub(crate) fn force(&mut self, pin: Pin, level: Option<bool>, at: u64) {
        let port = &mut self.ports[pin.index()];
        port.forced = if level.is_some() { port.forced | pin.mask() } else { port.forced & !pin.mask() };
        self.take(pin, level, at);
    }

    /// Let a peripheral set the level of an output pin, or give it back.
    pub(crate) fn take(&mut self, pin: Pin, level: Option<bool>, at: u64) {
        let port = &mut self.ports[pin.index()];
        let mask = pin.mask();
        let taken = if level.is_some() { port.taken | mask } else { port.taken & !mask };
        let level = if level == Some(true) { port.taken_level | mask } else { port.taken_level & !mask };
        if (taken, level) != (port.taken, port.taken_level) {
            (port.taken, port.taken_level) = (taken, level);
            self.settle(pin.index(), at);
        }
    }

    /// Work out the levels of a port and tell everything that watches its pins.
    pub(crate) fn settle(&mut self, index: usize, at: u64) {
        let pull_ups = if self.data[usize::from(io::MCUCR)] & PULL_UP_DISABLE == 0 { 0xff } else { 0 };
        let port = &mut self.ports[index];
        let latch = port.port & !port.taken | port.taken_level & port.taken;
        let pulled = port.port & pull_ups;
        let outputs = port.ddr | port.forced;
        let levels = outputs & latch | !outputs & (port.driven & port.input | !port.driven & pulled);
        let changed = levels ^ port.levels;
        if changed == 0 && outputs == port.outputs {
            return;
        }
        if port.changed_at != at {
            port.before = port.levels;
            port.changed_at = at;
        }
        port.levels = levels;
        port.outputs = outputs;
        self.emit(at, Event::Pins { port: index as u8, levels, outputs });
        if changed != 0 {
            self.pins_changed(index, changed, levels, at);
        }
    }

    fn pins_changed(&mut self, index: usize, changed: u8, levels: u8, at: u64) {
        let edge = |pin: Option<Pin>| {
            pin.filter(|p| p.index() == index && changed & p.mask() != 0).map(|p| levels & p.mask() != 0)
        };
        let mut external = false;
        for (n, &pin) in self.spec.external.iter().enumerate() {
            if let Some(rising) = edge(pin) {
                external = true;
                if matches!((self.sense(n), rising), (1, _) | (2, false) | (3, true)) {
                    self.external.flags |= 1 << n;
                    if n == 0 {
                        self.trigger_adc_external(at);
                    }
                }
            }
        }
        for (group, pins) in self.spec.change.iter().enumerate() {
            let enabled = self.data[usize::from(io::PCMSK0) + group];
            if (0..8).any(|bit| enabled & 1 << bit != 0 && edge(pins[bit]).is_some()) {
                self.external.change_flags |= 1 << group;
                external = true;
            }
        }
        if external {
            self.external_requests();
        }
        for timer in self.spec.timers {
            if let Some(rising) = edge(timer.clock) {
                self.timer_clock_edge(timer.index, rising, at);
            }
            if let Some(rising) = edge(timer.capture) {
                self.timer_capture_edge(timer.index, rising, at);
            }
        }
    }

    /// How INTn triggers: low level, any edge, falling or rising.
    fn sense(&self, n: usize) -> u8 {
        self.data[usize::from(io::EICRA) + n / 4] >> (2 * (n % 4)) & 3
    }

    pub(crate) fn external_requests(&mut self) {
        let enabled = self.data[usize::from(io::EIMSK)];
        for (n, &pin) in self.spec.external.iter().enumerate() {
            let Some(pin) = pin else { continue };
            let on = if self.sense(n) == 0 { !self.level(pin) } else { self.external.flags & 1 << n != 0 };
            self.request(n as u8 + 1, on && enabled & 1 << n != 0);
        }
        let enabled = self.data[usize::from(io::PCICR)] & self.external.change_flags;
        for group in 0..self.spec.change.len() as u8 {
            self.request(self.spec.change_vector + group, enabled & 1 << group != 0);
        }
    }

    /// Timer 0A and 1C share pin B7 on the larger chips. PORTB7 picks AND or OR.
    pub(crate) fn shared_output(&self, pin: Pin) -> Option<bool> {
        let mut outputs = self.spec.timers.iter().flat_map(|timer| {
            (0..3)
                .filter(move |&ch| timer.outputs[ch] == Some(pin))
                .filter_map(|ch| self.timers[timer.index].output(ch))
        });
        let first = outputs.next()?;
        Some(outputs.next().map_or(first, |second| {
            let any = self.ports[chip::port_index(pin.port)].port & pin.mask() != 0;
            if any { first || second } else { first && second }
        }))
    }
}
