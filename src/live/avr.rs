//! Runs AVR firmware in the simulator: fixed checks, pin tests and live circuits.
use super::{
    clock::Target,
    debug::{Debugger, Reason},
    devices::Devices,
};
use crate::{
    Event, MAX_EVENTS, Result, Trace, circuit,
    design::{
        adc_pins,
        analog::adc::{Feed, Plan},
    },
    desktop::{
        Contact, Device, Panel, Sample, UartInput,
        capture::{Point, Recorder},
        serial::LineEnd,
    },
    probe::Probe,
    process::Control,
};
use siflux_avr::{Avr, Host, I2c, Pin, Pins, Stop, Supply};
use std::{
    thread,
    time::{Duration, Instant},
};

/// Serial text that a check keeps.
pub(super) const TAIL: usize = 4096;
/// Serial text that waits for the panel, which may be hidden and not ask for a while.
const PANEL_TAIL: usize = 65_536;
/// Looks at the controls per simulated second.
const RATE: u64 = 100;
/// One solver block: 100 rows of 16 inputs in millivolts, 100 µs apart.
const ROWS: usize = 100;

fn start(target: Target, flash: &[u8]) -> Result<Avr> {
    Ok(Avr::new(target.chip, target.clock.hz() as u32, flash)?)
}

fn stopped(error: siflux_avr::Error) -> String {
    format!("The sketch crashed. {error}")
}

/// What a sketch used that the simulator does not model.
fn gaps(avr: &Avr) -> Vec<String> {
    avr.gaps().iter().map(ToString::to_string).collect()
}

/// A few pins with every change of their level and direction.
struct Watch<const N: usize> {
    pins: [Pin; N],
    end: u64,
    changes: Vec<(u64, [(bool, bool); N])>,
    /// When the list was full.
    full: Option<u64>,
    uart: usize,
    serial: Vec<u8>,
    sent: u64,
}

impl<const N: usize> Watch<N> {
    fn new(pins: [Pin; N], target: Target, end: u64) -> Self {
        let changes = vec![(0, [(false, false); N])];
        Self { pins, end, changes, full: None, uart: target.uart(), serial: vec![], sent: 0 }
    }

    /// Run to `until`, or to the end of the slice in which the list filled up.
    fn run(&mut self, avr: &mut Avr, until: u64, control: &Control, deadline: Instant) -> Result<()> {
        while avr.cycle() < until && self.full.is_none() {
            control.check(deadline)?;
            let slice = avr.cycle() + u64::from(avr.clock_hz()) / RATE;
            avr.run(self, slice.min(until)).map_err(stopped)?;
        }
        Ok(())
    }
}

impl<const N: usize> Host for Watch<N> {
    fn pins(&mut self, cycle: u64, port: char, pins: Pins) {
        let &(last, before) = self.changes.last().expect("starts with one entry");
        let mut state = before;
        for (pin, state) in self.pins.iter().zip(&mut state) {
            if pin.port == port {
                *state = (pins.levels >> pin.bit & 1 != 0, pins.outputs >> pin.bit & 1 != 0);
            }
        }
        if state == before || cycle >= self.end || self.full.is_some() {
        } else if cycle == last {
            self.changes.pop();
            // Two changes in one cycle can cancel each other.
            if self.changes.last().is_none_or(|c| c.1 != state) {
                self.changes.push((cycle, state));
            }
        } else if self.changes.len() == MAX_EVENTS {
            self.full = Some(cycle);
        } else {
            self.changes.push((cycle, state));
        }
    }

    fn serial(&mut self, _cycle: u64, uart: usize, byte: u8) {
        if uart == self.uart {
            self.sent += 1;
            if self.serial.len() < TAIL {
                self.serial.push(byte);
            }
        }
    }
}

pub(super) struct Observed {
    pub trace: Trace,
    /// The first bytes a sketch sent, and how many it sent in all.
    pub uart: Vec<u8>,
    pub sent: u64,
    pub unmodeled: Vec<String>,
}

/// Four simulated seconds of pin 13.
pub(super) fn observe(control: &Control, target: Target, flash: &[u8], deadline: Instant) -> Result<Observed> {
    let end = 4 * target.clock.hz();
    let mut avr = start(target, flash)?;
    let mut watch = Watch::new([target.d13()], target, end);
    watch.run(&mut avr, end, control, deadline)?;
    let events = watch
        .changes
        .iter()
        .map(|&(cycle, [(high, output)])| Event { cycle, output: Some(output), high })
        .collect();
    let trace = Trace { events, end_exclusive: watch.full.unwrap_or(end), truncated: watch.full.is_some() };
    Ok(Observed { trace, uart: watch.serial, sent: watch.sent, unmodeled: gaps(&avr) })
}

/// The button kit: D2 follows the schedule while D2 and D13 are recorded.
pub(super) fn button(
    control: &Control,
    target: Target,
    flash: &[u8],
    schedule: &[(u64, bool)],
    deadline: Instant,
) -> Result<(circuit::Capture, Vec<String>)> {
    let input = Pin::new('D', 2);
    let mut avr = start(target, flash)?;
    let mut watch = Watch::new([input, target.d13()], target, crate::END);
    for &(at, high) in schedule {
        watch.run(&mut avr, at, control, deadline)?;
        avr.drive(input, Some(high));
    }
    watch.run(&mut avr, crate::END, control, deadline)?;
    let samples = watch
        .changes
        .iter()
        .map(|&(cycle, [d2, d13])| (cycle, d2.0.into(), d2.1.into(), d13.0.into(), d13.1.into()))
        .collect();
    Ok((circuit::Capture { samples, end_exclusive: watch.full.unwrap_or(crate::END) }, gaps(&avr)))
}

/// Everything wired to the board. Bit n of a mask is Arduino pin n.
struct Bench {
    target: Target,
    /// The Arduino number of each port bit.
    numbers: [[Option<u8>; 8]; 12],
    levels: u128,
    outputs: u128,
    pull_ups: u128,

    /// Pins that a part drives, those that need the chip's pull-up, and those that go high.
    contacts: u128,
    open: u128,
    active_high: u128,
    /// Those with a pull-down resistor.
    pulled_down: u128,
    /// Every pin of the digital circuit.
    wired: u128,
    /// Wired analog inputs, and the Arduino pins they share, which must stay undriven.
    analog: u16,
    analog_pins: u128,
    devices: Devices,

    /// Millivolts of the running solver block.
    rows: Vec<[u16; 16]>,
    row: usize,
    started: u64,

    /// Pins whose changes are recorded, or none.
    recorded: Option<u128>,
    points: Vec<Point>,
    serial: Vec<u8>,
    /// Where lines end in `serial` and when.
    lines: Vec<LineEnd>,
    fault: Option<String>,
}

fn port_index(port: char) -> usize {
    (port as usize - 'A' as usize).min(11)
}

impl Bench {
    fn new(target: Target, board: &str, plan: &Panel) -> Self {
        let mut numbers = [[None; 8]; 12];
        for (n, pin) in (0..).zip(Pin::list(target.pins())) {
            numbers[port_index(pin.port)][usize::from(pin.bit)] = Some(n);
        }
        let contacts = |keep: fn(&Contact) -> bool| {
            plan.inputs.values().filter(|c| keep(c)).fold(0u128, |mask, c| mask | 1 << c.pin)
        };
        let inputs = plan
            .devices
            .values()
            .filter_map(Device::input)
            .fold(contacts(|_| true), |mask, (_, pin)| mask | 1 << pin);
        let signals = plan.devices.values().flat_map(Device::outputs).map(|(_, pin)| pin);
        let outputs = plan.outputs.values().copied().chain(signals);
        let analog = plan.adc.as_ref().map_or(0, |adc| adc.mask);
        let shared = adc_pins(board).iter().enumerate().filter(|(n, _)| analog >> n & 1 != 0);
        Self {
            target,
            numbers,
            levels: 0,
            outputs: 0,
            pull_ups: 0,
            contacts: inputs,
            open: contacts(|c| !c.pull),
            active_high: contacts(|c| c.active_high),
            pulled_down: contacts(|c| c.active_high && !c.driven),
            wired: outputs.fold(inputs, |mask, pin| mask | 1 << pin),
            analog,
            analog_pins: shared.filter_map(|(_, pin)| *pin).fold(0, |mask, pin| mask | 1 << pin),
            devices: Devices::new(target, plan),
            rows: vec![],
            row: 0,
            started: 0,
            recorded: None,
            points: vec![],
            serial: vec![],
            lines: vec![],
            fault: None,
        }
    }

    fn fail(&mut self, message: impl FnOnce() -> String) {
        if self.fault.is_none() {
            self.fault = Some(message());
        }
    }

    fn sample(&self) -> Sample {
        let adc_mv = self.rows.get(self.row).copied();
        Sample { ready: true, levels: self.levels, outputs: self.outputs, adc_mv }
    }

    fn add_point(&mut self, tick: u64) {
        if self.recorded.is_none() {
            return;
        }
        let point = Point { tick, sample: self.sample(), gap: false };
        match self.points.last_mut() {
            Some(last) if last.tick == tick => *last = point,
            _ => self.points.push(point),
        }
    }

    /// Cycles between two rows of the solver.
    fn row_cycles(&self) -> u64 {
        self.target.clock.hz() / RATE / ROWS as u64
    }

    /// Move to the solver row of this cycle and record where the voltages changed.
    fn advance_rows(&mut self, cycle: u64) {
        let row = (cycle.saturating_sub(self.started) / self.row_cycles()).min(ROWS as u64 - 1) as usize;
        while self.row < row && self.row + 1 < self.rows.len() {
            self.row += 1;
            if self.rows[self.row] != self.rows[self.row - 1] {
                self.add_point(self.started + self.row as u64 * self.row_cycles());
            }
        }
    }

    /// Start a block at `cycle`. One point per block shows that time went on.
    fn begin(&mut self, cycle: u64, rows: Vec<[u16; 16]>) {
        (self.started, self.row, self.rows) = (cycle, 0, rows);
        self.add_point(cycle);
    }

    /// Hand over the serial text and the recorded points.
    fn show(&mut self, control: &Control, recorder: &mut Recorder) -> Result<()> {
        publish_serial(control, &std::mem::take(&mut self.serial), &std::mem::take(&mut self.lines));
        // What follows can still change the last point.
        let settled = self.points.len().saturating_sub(1);
        recorder.append(self.points.drain(..settled))?;
        Ok(())
    }

    /// Problems that only count when they last.
    fn end(&mut self, avr: &Avr) {
        self.advance_rows(avr.cycle());
        for &(uart, tx, rx) in self.target.uarts() {
            let wired = |pin: u8| self.wired >> pin & 1 != 0;
            let used = [(tx, avr.is_sending(uart)), (rx, avr.is_receiving(uart))];
            if let Some((pin, _)) = used.into_iter().find(|&(pin, on)| on && wired(pin)) {
                let name = if uart == 0 { "Serial".into() } else { format!("Serial{uart}") };
                // It explains a conflict on that pin better.
                self.fault = Some(format!(
                    "UART enabled on a wired pin. {name} uses D{pin}: move the part to another pin or remove {name}.begin()."
                ));
            }
        }
        let opposed = self.pulled_down & self.pull_ups;
        if opposed != 0 {
            self.fail(|| {
                format!(
                    "Opposing pulls on D{}. Use INPUT instead of INPUT_PULLUP with a pull-down resistor.",
                    opposed.trailing_zeros()
                )
            });
        }
        let floating = self.open & !self.pull_ups & !self.outputs;
        if floating != 0 && avr.cycle() >= self.target.clock.hz() / 10 {
            self.fail(|| {
                format!(
                    "Floating input on D{}. Use INPUT_PULLUP or add a pull-up resistor.",
                    floating.trailing_zeros()
                )
            });
        }
    }
}

impl Host for Bench {
    fn pins(&mut self, cycle: u64, port: char, pins: Pins) {
        self.advance_rows(cycle);
        let before = (self.levels, self.outputs);
        for (bit, number) in self.numbers[port_index(port)].iter().enumerate() {
            let Some(number) = number else { continue };
            let mask = 1u128 << number;
            for (all, port) in [
                (&mut self.levels, pins.levels),
                (&mut self.outputs, pins.outputs),
                (&mut self.pull_ups, pins.pull_ups),
            ] {
                *all = if port >> bit & 1 != 0 { *all | mask } else { *all & !mask };
            }
        }
        self.devices.follow(cycle, self.levels & self.outputs, self.outputs & !self.levels);
        if let Some(mask) = self.recorded
            && ((before.0 ^ self.levels) | (before.1 ^ self.outputs)) & mask != 0
        {
            self.add_point(cycle);
        }
        let driven = self.contacts & self.outputs;
        if driven != 0 {
            self.fail(|| {
                format!(
                    "Driver conflict on D{}. A button, switch or sensor is wired to it, so use INPUT_PULLUP or INPUT instead of OUTPUT.",
                    driven.trailing_zeros()
                )
            });
        }
        let disturbed = self.analog_pins & (self.outputs | self.pull_ups);
        if disturbed != 0 {
            self.fail(|| {
                format!(
                    "D{} is wired as an analog input and must stay high-impedance. Do not use OUTPUT or INPUT_PULLUP on it.",
                    disturbed.trailing_zeros()
                )
            });
        }
    }

    fn serial(&mut self, cycle: u64, uart: usize, byte: u8) {
        if uart == self.target.uart() {
            self.serial.push(byte);
            if byte == b'\n' {
                let micros = u128::from(cycle) * 1_000_000 / u128::from(self.target.clock.hz());
                self.lines.push((self.serial.len() as u64, micros as u64));
            }
        }
    }

    fn spi(&mut self, _cycle: u64, byte: u8) -> Option<u8> {
        self.devices.spi(self.outputs, byte);
        None
    }

    fn i2c(&mut self, cycle: u64, action: I2c) -> Option<u8> {
        self.devices.i2c(cycle, action)
    }

    fn analog(&mut self, cycle: u64, channel: usize) -> f32 {
        self.advance_rows(cycle);
        let input = self.target.channels().iter().position(|&c| c == channel);
        let row = self.rows.get(self.row);
        if let (Some(n), Some(row)) = (input, row)
            && self.analog >> n & 1 != 0
        {
            return row[n].into();
        }
        let wired: Vec<_> = (0..16).filter(|n| self.analog >> n & 1 != 0).map(|n| format!("A{n}")).collect();
        self.fail(|| {
            let name = input.map_or_else(|| format!("channel {channel}"), |n| format!("A{n}"));
            let wired = if wired.is_empty() { "none".into() } else { wired.join(", ") };
            format!(
                "analogRead needs a connected ADC pin, and {name} has no wire. Wired analog inputs: {wired}. Check every analogRead(), including the one in randomSeed()."
            )
        });
        0.0
    }
}

/// Keeps simulated time next to real time.
struct Pace(Instant);

impl Pace {
    fn wait(&mut self) {
        self.0 += Duration::from_millis(1000 / RATE);
        let now = Instant::now();
        match self.0.checked_duration_since(now) {
            Some(early) => thread::sleep(early),
            // A slow computer falls behind. Do not rush later to make up for it.
            None if now - self.0 > Duration::from_millis(100) => self.0 = now,
            None => {}
        }
    }
}

fn lock<T>(slot: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>> {
    slot.lock().map_err(|_| "The simulation panel is unavailable".into())
}

/// Pass a message from the serial monitor on, once the sketch listens and the last one arrived.
fn receive(avr: &mut Avr, uart: usize, control: &Control) -> Result<()> {
    let mut slot = lock(&control.uart_input)?;
    if !avr.is_receiving(uart) {
        if !matches!(*slot, UartInput::Queued(_)) {
            *slot = UartInput::Closed;
        }
    } else if let UartInput::Queued(bytes) = &*slot {
        bytes.iter().for_each(|&byte| avr.receive(uart, byte));
        *slot = UartInput::Pending;
    } else if avr.receive_backlog(uart) == 0 {
        *slot = UartInput::Ready;
    }
    Ok(())
}

/// Append serial output, of which the panel keeps the end. The lines count from its first byte.
fn publish_serial(control: &Control, bytes: &[u8], lines: &[LineEnd]) {
    if !bytes.is_empty()
        && let Ok(mut slot) = control.uart.lock()
    {
        if let Ok(mut ends) = control.line_ends.lock() {
            ends.add(lines.iter().map(|(after, micros)| (slot.0 + after, *micros)));
        }
        slot.0 = slot.0.saturating_add(bytes.len() as u64);
        slot.1.extend_from_slice(bytes);
        let excess = slot.1.len().saturating_sub(PANEL_TAIL);
        slot.1.drain(..excess);
    }
}

pub(super) struct Session<'a> {
    pub control: &'a Control,
    pub board: &'a str,
    pub target: Target,
    pub plan: &'a Panel,
    pub feed: Option<(&'a Plan, Feed)>,
    /// Pulse this contact in a three-second test instead of following the panel.
    pub probe: Option<u8>,
    pub deadline: Instant,
}

impl Session<'_> {
    /// Run to `end` or a breakpoint, and let the parts answer on the way.
    fn advance(avr: &mut Avr, bench: &mut Bench, end: u64) -> std::result::Result<Stop, siflux_avr::Error> {
        loop {
            bench.devices.answer(avr);
            let until = bench.devices.next(avr.cycle()).min(end);
            match avr.run(bench, until)? {
                Stop::Time if avr.cycle() < end => (),
                stop => return Ok(stop),
            }
        }
    }

    /// Show the pins and what the parts made of them.
    fn publish(&self, sample: Sample, cycle: u64, bench: &mut Bench) -> Result<()> {
        lock(&self.control.panel)?.1 = sample;
        if !bench.devices.is_empty() {
            *lock(&self.control.readings)? = bench.devices.readings();
            *lock(&self.control.pictures)? = bench.devices.pictures(cycle);
        }
        Ok(())
    }

    /// Keep the sketch stopped until the person goes on. Returns false if the run ends instead.
    fn hold(
        &self,
        avr: &mut Avr,
        debugger: &mut Debugger,
        bench: &mut Bench,
        why: (Reason, Option<u32>),
    ) -> Result<bool> {
        self.publish(bench.sample(), avr.cycle(), bench)?;
        let stop = debugger.stop(avr, why.0, why.1);
        debugger.publish(avr, Some(stop));
        loop {
            self.control.check(Instant::now() + Duration::from_secs(1))?;
            if lock(&self.control.panel)?.0 & 1 != 0 {
                return Ok(false);
            }
            if debugger.follow(avr) {
                return Ok(true);
            }
            self.control.debug.wait();
        }
    }

    /// Run until the panel or the test says stop. Returns what the test saw. With the ELF file of
    /// the same build, the debugger can stop the sketch meanwhile.
    pub fn run(mut self, flash: &[u8], elf: Option<&[u8]>, recorder: &mut Recorder) -> Result<Probe> {
        let Self { control, target, .. } = self;
        let mut avr = start(target, flash)?;
        let mut debugger = elf.map(|elf| Debugger::new(elf, &control.debug, &mut avr)).transpose()?;
        if let Some((plan, _)) = &self.feed {
            avr.set_supply(Supply { vcc: plan.reference_mv.into(), aref: None });
        }
        let mut bench = Bench::new(target, self.board, self.plan);
        if recorder.is_open() {
            bench.recorded = Some(if self.probe.is_some() { u128::MAX } else { bench.wired });
        }
        let contacts: Vec<(u8, Pin)> = (0..)
            .zip(Pin::list(target.pins()))
            .filter(|(n, _)| self.plan.inputs.values().any(|contact| contact.pin == *n))
            .collect();
        bench.devices.connect(&mut avr);
        let block = target.clock.hz() / RATE;
        let mut probe = Probe::default();
        let mut sample = Sample::default();
        let mut position = None;
        let mut pace = Pace(Instant::now());
        'run: loop {
            control.check(self.deadline)?;
            let command = match self.probe {
                Some(contact) => {
                    // The pulse turns the contact to its other side.
                    match probe.tick(avr.cycle() * 1000 / target.clock.hz(), sample, contact) {
                        1 => 1,
                        pulse => pulse ^ self.plan.initial(),
                    }
                }
                None => {
                    self.publish(sample, avr.cycle(), &mut bench)?;
                    lock(&control.panel)?.0
                }
            };
            if command & 1 != 0 {
                break;
            }
            if command & 2 != 0 && debugger.is_none() {
                thread::sleep(Duration::from_millis(20));
                pace = Pace(Instant::now());
                continue;
            }
            let mut positions = lock(&control.adc)?.clone();
            bench.devices.place(&mut positions)?;
            let rows = match &mut self.feed {
                Some((plan, feed)) => {
                    let bytes = feed.block(plan, &positions)?;
                    let row = |b: &[u8; 32]| std::array::from_fn(|i| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]));
                    bytes.as_chunks::<32>().0.iter().map(row).collect()
                }
                None => vec![],
            };
            if position != Some(command) {
                position = Some(command);
                for &(n, pin) in &contacts {
                    let closed = command >> (n + 2) & 1 != 0;
                    avr.drive(pin, Some(closed == (bench.active_high >> n & 1 != 0)));
                }
            }
            if self.probe.is_none() {
                receive(&mut avr, target.uart(), control)?;
            }
            bench.begin(avr.cycle(), rows);
            let end = avr.cycle() + block;
            let mut pause = debugger.as_mut().is_some_and(|d| d.poll(&mut avr));
            let result = loop {
                let result = if pause { Ok(Stop::Breakpoint) } else { Self::advance(&mut avr, &mut bench, end) };
                let Some(debugger) = &mut debugger else { break result };
                let why = match &result {
                    Ok(Stop::Time) => break result,
                    Ok(Stop::Breakpoint) if pause => (Reason::Pause, None),
                    Ok(Stop::Breakpoint) => match debugger.reached(&mut avr) {
                        Some(reason) => (reason, None),
                        None => continue,
                    },
                    Err(e) => (Reason::Crash(e.to_string()), Some(e.at())),
                };
                pause = false;
                bench.advance_rows(avr.cycle());
                bench.add_point(avr.cycle());
                bench.show(control, recorder)?;
                let began = Instant::now();
                let goes_on = self.hold(&mut avr, debugger, &mut bench, why)?;
                if result.is_err() {
                    break result;
                }
                if !goes_on {
                    break 'run;
                }
                self.deadline += began.elapsed();
                pace.0 += began.elapsed();
            };
            bench.end(&avr);
            bench.devices.turn(1. / RATE as f64);
            *lock(&control.unmodeled)? = gaps(&avr);
            bench.show(control, recorder)?;
            if let Some(fault) = bench.fault {
                return Err(fault.into());
            }
            result.map_err(stopped)?;
            sample = bench.sample();
            if self.probe.is_none() {
                pace.wait();
            }
        }
        bench.add_point(avr.cycle());
        recorder.append(bench.points)?;
        Ok(probe)
    }
}

#[cfg(test)]
mod tests;
