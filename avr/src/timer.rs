//! Timers 0 to 5: counting, compare outputs, input capture and their interrupts.
//!
//! A timer only acts on a tick, and what a tick does depends on the count before it. Between the
//! counts where something happens the timer jumps ahead.
use crate::{Avr, NEVER, Pin, slot};

const OVERFLOW: u8 = 1;
const CAPTURE: u8 = 0x20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Normal,
    /// Clear on compare match.
    Clear,
    Fast,
    /// Counts up and down. The flag is set when new compare values load at the bottom.
    Phase {
        at_bottom: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Top {
    #[default]
    Max,
    Fixed(u16),
    CompareA,
    Capture,
}

#[derive(Clone, Copy, Debug, Default)]
enum Clock {
    #[default]
    Stopped,
    /// CPU cycles per tick.
    Divided(u64),
    /// Ticks on an edge of the clock pin.
    Pin { rising: bool },
}

/// The free-running divider that timers share. Timer 2 has its own.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Prescaler {
    /// The cycle at which it was last zero.
    pub base: u64,
    pub held: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Timer {
    wide: bool,
    control: [u8; 2],
    kind: Kind,
    top: Top,
    clock: Clock,
    pub count: u16,
    down: bool,
    /// Writing the count suppresses the compare match of the next tick.
    blocked: bool,
    compare: [u16; 3],
    /// What the program wrote. PWM modes load it at the end of a period.
    buffer: [u16; 3],
    capture: u16,
    /// Holds the other byte during a 16-bit access.
    temp: u8,
    outputs: [bool; 3],
    pub flags: u8,
    pub mask: u8,
    /// The cycle this state belongs to.
    pub at: u64,
}

impl Timer {
    pub fn start(&mut self, wide: bool, at: u64) {
        (self.wide, self.at) = (wide, at);
    }

    const fn max(&self) -> u16 {
        if self.wide { u16::MAX } else { 0xff }
    }

    const fn top(&self) -> u16 {
        match self.top {
            Top::Max => self.max(),
            Top::Fixed(top) => top,
            Top::CompareA => self.compare[0],
            Top::Capture => self.capture,
        }
    }

    const fn is_pwm(&self) -> bool {
        matches!(self.kind, Kind::Fast | Kind::Phase { .. })
    }

    /// What a channel does to its pin: 0 nothing, 1 toggle, 2 clear or 3 set on a match.
    fn action(&self, channel: usize) -> u8 {
        let action = self.control[0] >> (6 - 2 * channel) & 3;
        let toggles = channel == 0 && matches!(self.top, Top::CompareA | Top::Capture);
        if action == 1 && self.is_pwm() && !toggles { 0 } else { action }
    }

    /// The level a channel puts on its pin while it controls it.
    pub fn output(&self, channel: usize) -> Option<bool> {
        (self.action(channel) != 0).then_some(self.outputs[channel])
    }

    fn configure(&mut self) {
        let [a, b] = self.control;
        let phase = Kind::Phase { at_bottom: false };
        let exact = Kind::Phase { at_bottom: true };
        (self.kind, self.top) = if self.wide {
            match a & 3 | b >> 1 & 12 {
                1 => (phase, Top::Fixed(0xff)),
                2 => (phase, Top::Fixed(0x1ff)),
                3 => (phase, Top::Fixed(0x3ff)),
                4 => (Kind::Clear, Top::CompareA),
                5 => (Kind::Fast, Top::Fixed(0xff)),
                6 => (Kind::Fast, Top::Fixed(0x1ff)),
                7 => (Kind::Fast, Top::Fixed(0x3ff)),
                8 => (exact, Top::Capture),
                9 => (exact, Top::CompareA),
                10 => (phase, Top::Capture),
                11 => (phase, Top::CompareA),
                12 => (Kind::Clear, Top::Capture),
                14 => (Kind::Fast, Top::Capture),
                15 => (Kind::Fast, Top::CompareA),
                _ => (Kind::Normal, Top::Max),
            }
        } else {
            match a & 3 | b >> 1 & 4 {
                1 => (phase, Top::Max),
                2 => (Kind::Clear, Top::CompareA),
                3 => (Kind::Fast, Top::Max),
                5 => (phase, Top::CompareA),
                7 => (Kind::Fast, Top::CompareA),
                _ => (Kind::Normal, Top::Max),
            }
        };
        if !matches!(self.kind, Kind::Phase { .. }) {
            self.down = false;
        }
        if !self.is_pwm() {
            self.compare = self.buffer;
        }
    }

    fn act(&mut self, channel: usize, action: u8) {
        self.outputs[channel] = match action {
            1 => !self.outputs[channel],
            2 => false,
            3 => true,
            _ => return,
        };
    }

    /// Ticks that change nothing but the count.
    fn quiet_ticks(&self) -> u16 {
        if self.blocked {
            return 0;
        }
        let count = self.count;
        let channels = if self.wide { 3 } else { 2 };
        let compare = self.compare[..channels].iter().copied();
        if self.down {
            count - compare.filter(|&c| c <= count).max().unwrap_or(0)
        } else {
            let stops = compare.chain([self.top(), self.max()]);
            stops.filter(|&c| c >= count).min().unwrap_or(count) - count
        }
    }

    fn tick(&mut self) {
        let (count, top, max) = (self.count, self.top(), self.max());
        if !std::mem::take(&mut self.blocked) {
            for channel in 0..if self.wide { 3 } else { 2 } {
                if self.compare[channel] == count {
                    self.flags |= 2 << channel;
                    let rising = count == 0 || !self.down && count != top;
                    let action = match (self.action(channel), self.kind) {
                        (2, Kind::Phase { .. }) if !rising => 3,
                        (3, Kind::Phase { .. }) if !rising => 2,
                        (action, _) => action,
                    };
                    self.act(channel, action);
                }
            }
        }
        if count == top && self.top == Top::Capture && !self.down {
            self.flags |= CAPTURE;
        }
        match self.kind {
            Kind::Normal | Kind::Clear => {
                if count == max {
                    self.flags |= OVERFLOW;
                }
                self.count = if count == max || self.kind == Kind::Clear && count == top { 0 } else { count + 1 };
            }
            Kind::Fast => {
                if count == top || count == max {
                    self.count = 0;
                    self.flags |= OVERFLOW;
                    self.compare = self.buffer;
                    for channel in 0..3 {
                        // The pin starts a period opposite to what a match does.
                        let action = self.action(channel);
                        self.act(channel, if action > 1 { 5 - action } else { 0 });
                    }
                } else {
                    self.count = count + 1;
                }
            }
            Kind::Phase { at_bottom } => {
                if count == 0 {
                    if self.down {
                        self.flags |= OVERFLOW;
                        if at_bottom {
                            self.compare = self.buffer;
                        }
                    }
                    self.down = false;
                } else if count >= top {
                    if !at_bottom && !self.down {
                        self.compare = self.buffer;
                    }
                    self.down = true;
                }
                self.count = match self.down {
                    true => count - 1,
                    false if self.top() == 0 => 0,
                    false => count + 1,
                };
            }
        }
    }

    fn advance(&mut self, mut ticks: u64) {
        while ticks > 0 {
            let quiet = self.quiet_ticks();
            if ticks <= u64::from(quiet) {
                self.count = if self.down { self.count - ticks as u16 } else { self.count + ticks as u16 };
                return;
            }
            self.count = if self.down { self.count - quiet } else { self.count + quiet };
            ticks -= u64::from(quiet) + 1;
            self.tick();
        }
    }

    pub fn read(&mut self, offset: u8) -> u8 {
        if !self.wide {
            return match offset {
                0 | 1 => self.control[usize::from(offset)],
                2 => self.count as u8,
                _ => self.buffer[usize::from(offset) - 3] as u8,
            };
        }
        let value = match offset & !1 {
            4 => self.count,
            6 => self.capture,
            8.. => self.buffer[usize::from(offset) / 2 - 4],
            _ => return if offset < 2 { self.control[usize::from(offset)] } else { 0 },
        };
        let [low, high] = value.to_le_bytes();
        match (offset & 1, offset >= 8) {
            (0, false) => {
                self.temp = high;
                low
            }
            (_, false) => self.temp,
            (0, true) => low,
            (_, true) => high,
        }
    }
}

impl Avr {
    fn prescaler(&self, n: usize) -> Prescaler {
        self.prescalers[usize::from(n == 2)]
    }

    /// Bring a timer up to cycle `at`.
    pub(crate) fn sync_timer(&mut self, n: usize, at: u64) {
        let Prescaler { base, held } = self.prescaler(n);
        let timer = &mut self.timers[n];
        if at <= timer.at {
            return;
        }
        let from = std::mem::replace(&mut timer.at, at);
        if let Clock::Divided(cycles) = timer.clock
            && !held
        {
            timer.advance((at - base) / cycles - (from - base) / cycles);
        }
    }

    pub(crate) fn timer_due(&mut self, n: usize, at: u64) {
        self.sync_timer(n, at);
        self.plan_timer(n);
        self.timer_pins(n, at);
    }

    /// Update the interrupt requests of a timer and when it next needs attention.
    pub(crate) fn plan_timer(&mut self, n: usize) {
        let Some(spec) = self.spec.timers.iter().find(|t| t.index == n) else { return };
        let timer = &self.timers[n];
        let pending = timer.flags & timer.mask;
        let watched =
            timer.mask & !timer.flags != 0 || (0..3).any(|c| timer.action(c) != 0) || self.adc.waits_for(n);
        let Prescaler { base, held } = self.prescaler(n);
        let due = match timer.clock {
            Clock::Divided(cycles) if watched && !held => {
                base + ((timer.at - base) / cycles + u64::from(timer.quiet_ticks()) + 1) * cycles
            }
            _ => NEVER,
        };
        self.schedule(slot::TIMER + n, due);
        for (bit, &vector) in spec.vectors.iter().enumerate() {
            if vector != 0 {
                self.request(vector, pending & 1 << bit != 0);
            }
        }
        self.trigger_adc(n);
    }

    fn timer_pins(&mut self, n: usize, at: u64) {
        let Some(spec) = self.spec.timers.iter().find(|t| t.index == n) else { return };
        for (channel, &pin) in spec.outputs.iter().enumerate() {
            let Some(pin) = pin else { continue };
            let level =
                if pin == Pin::new('B', 7) { self.shared_output(pin) } else { self.timers[n].output(channel) };
            self.take(pin, level, at);
        }
    }

    pub(crate) fn write_timer(&mut self, n: usize, offset: u8, value: u8, at: u64) {
        self.sync_timer(n, at);
        let timer = &mut self.timers[n];
        match (offset, timer.wide) {
            (0, _) => {
                timer.control[0] = value;
                timer.configure();
            }
            (1, wide) => {
                timer.control[1] = value & if wide { 0xdf } else { 0x0f };
                timer.configure();
                timer.clock = match (value & 7, n) {
                    (0, _) => Clock::Stopped,
                    (select, 2) => Clock::Divided([1, 8, 32, 64, 128, 256, 1024][usize::from(select) - 1]),
                    (6, _) => Clock::Pin { rising: false },
                    (7, _) => Clock::Pin { rising: true },
                    (select, _) => Clock::Divided([1, 8, 64, 256, 1024][usize::from(select) - 1]),
                };
                if !wide {
                    self.force_compare(n, value);
                }
            }
            (2, true) => self.force_compare(n, value),
            (2, false) => (timer.count, timer.blocked) = (u16::from(value), true),
            (_, false) => timer.set_compare(usize::from(offset) - 3, u16::from(value)),
            (_, true) if offset & 1 == 1 => timer.temp = value,
            (_, true) => {
                let value = u16::from_le_bytes([value, timer.temp]);
                match offset {
                    4 => (timer.count, timer.blocked) = (value, true),
                    // The program may only write ICR while it sets the top.
                    6 if timer.top == Top::Capture => timer.capture = value,
                    6 => {}
                    _ => timer.set_compare(usize::from(offset) / 2 - 4, value),
                }
            }
        }
        self.plan_timer(n);
        self.timer_pins(n, at);
    }

    /// FOC bits act on the pin as a match would, without a flag.
    fn force_compare(&mut self, n: usize, value: u8) {
        let timer = &mut self.timers[n];
        if !timer.is_pwm() {
            for channel in (0..3).filter(|c| value & 0x80 >> c != 0) {
                timer.act(channel, timer.action(channel));
            }
        }
    }

    pub(crate) fn timer_clock_edge(&mut self, n: usize, rose: bool, at: u64) {
        self.sync_timer(n, at);
        if matches!(self.timers[n].clock, Clock::Pin { rising } if rising == rose) {
            self.timers[n].advance(1);
            self.plan_timer(n);
            self.timer_pins(n, at);
        }
    }

    pub(crate) fn timer_capture_edge(&mut self, n: usize, rose: bool, at: u64) {
        self.sync_timer(n, at);
        let timer = &mut self.timers[n];
        if timer.top != Top::Capture && (timer.control[1] & 0x40 != 0) == rose {
            timer.capture = timer.count;
            timer.flags |= CAPTURE;
            self.plan_timer(n);
        }
    }

    /// GTCCR: restart the prescalers, or hold them so that several timers start together.
    pub(crate) fn reset_prescalers(&mut self, value: u8, at: u64) {
        for n in 0..self.timers.len() {
            self.sync_timer(n, at);
        }
        let hold = value & 0x80 != 0;
        for (group, prescaler) in self.prescalers.iter_mut().enumerate() {
            if value & 1 << group != 0 || prescaler.held {
                *prescaler = Prescaler { base: at, held: hold && value & 1 << group != 0 };
            }
        }
        // The reset bits clear themselves unless the prescalers are held.
        self.data[0x43] = if hold { value } else { 0 };
        for n in 0..self.timers.len() {
            self.plan_timer(n);
        }
    }

    /// Clocks for I/O stood still from `from` to `to`.
    pub(crate) fn pause_timers(&mut self, from: u64, to: u64) {
        for timer in &mut self.timers {
            debug_assert!(timer.at <= to);
            timer.at = to;
        }
        for prescaler in &mut self.prescalers {
            prescaler.base += to - from;
        }
        for n in 0..self.timers.len() {
            self.plan_timer(n);
        }
    }
}

impl Timer {
    fn set_compare(&mut self, channel: usize, value: u16) {
        self.buffer[channel] = value;
        if !self.is_pwm() {
            self.compare[channel] = value;
        }
    }
}
