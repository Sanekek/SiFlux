//! Timers 0 to 5: counting, compare outputs, input capture and their interrupts. Timer 4 of the
//! 32U4 counts the same way behind registers of its own, see `high_speed`.
//!
//! A timer only acts on a tick, and what a tick does depends on the count before it. Between the
//! counts where something happens the timer jumps ahead.
use crate::{Avr, NEVER, slot};

const OVERFLOW: u8 = 1;
const CAPTURE: u8 = 0x20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kind {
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
pub(crate) enum Top {
    #[default]
    Max,
    Fixed(u16),
    CompareA,
    Capture,
    /// Loaded together with the compare values. `capture` holds what the program wrote.
    Buffered(u16),
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Clock {
    #[default]
    Stopped,
    /// CPU cycles per tick.
    Divided(u64),
    /// A clock that does not divide the CPU's: this many ticks in this many cycles.
    Ratio { ticks: u64, cycles: u64 },
    /// Ticks on an edge of the clock pin.
    Pin { rising: bool },
}

impl Clock {
    /// Ticks in the first `cycles` after the divider was zero.
    fn ticks(self, cycles: u64) -> Option<u64> {
        match self {
            Self::Divided(period) => Some(cycles / period),
            Self::Ratio { ticks, cycles: period } => {
                Some((u128::from(cycles) * u128::from(ticks) / u128::from(period)) as u64)
            }
            Self::Stopped | Self::Pin { .. } => None,
        }
    }

    /// Cycles until the divider gave this many ticks.
    fn cycles(self, count: u64) -> u64 {
        match self {
            Self::Divided(period) => count * period,
            Self::Ratio { ticks, cycles: period } => {
                (u128::from(count) * u128::from(period)).div_ceil(u128::from(ticks)) as u64
            }
            Self::Stopped | Self::Pin { .. } => NEVER,
        }
    }
}

/// What a channel does to its pin: 0 nothing, 1 toggle, 2 clear or 3 set.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Action {
    /// The channel controls its pin.
    pub connected: bool,
    /// On a match while counting up, and while counting down.
    pub up: u8,
    pub down: u8,
    /// When a period starts.
    pub start: u8,
    /// When the program forces a match.
    pub force: u8,
}

impl Action {
    pub fn new(code: u8, pwm: Option<Kind>) -> Self {
        let opposite = if code > 1 { 5 - code } else { 0 };
        let action = Self { connected: code != 0, up: code, down: code, start: 0, force: 0 };
        match pwm {
            None => Self { force: code, ..action },
            Some(Kind::Phase { .. }) if code > 1 => Self { down: opposite, ..action },
            Some(Kind::Fast) => Self { start: opposite, ..action },
            Some(_) => action,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Size {
    #[default]
    Byte,
    Word,
    /// The 10-bit timer 4 of the 32U4.
    HighSpeed,
}

/// The free-running divider that timers share. Timer 2 and the high-speed timer have their own.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Prescaler {
    /// The cycle at which it was last zero.
    pub base: u64,
    pub held: bool,
}

const NOISE_CANCELER: u8 = 0x80;
const RISING_CAPTURE: u8 = 0x40;

/// Cycles from a change on a clock or capture pin to the timer acting on it, measured on an Uno.
const SYNCHRONIZER: u64 = 2;
/// The noise canceler passes a level on after this many equal samples.
const NOISE_SAMPLES: u64 = 4;

/// A change on a clock or capture pin that a timer has not noticed yet.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    timer: usize,
    capture: bool,
    rose: bool,
    at: u64,
    due: u64,
}

impl Edge {
    pub fn delay(&mut self, cycles: u64) {
        self.at += cycles;
        self.due += cycles;
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Timer {
    pub size: Size,
    control: [u8; 2],
    pub kind: Kind,
    pub top: Top,
    pub clock: Clock,
    pub count: u16,
    pub down: bool,
    /// Writing the count suppresses the compare match of the next tick.
    pub blocked: bool,
    pub compare: [u16; 3],
    /// What the program wrote.
    pub buffer: [u16; 3],
    /// The buffer waits for the end of a period, as in PWM modes.
    pub buffered: bool,
    /// The program holds the buffer back.
    pub locked: bool,
    pub capture: u16,
    /// Holds the other byte during a 16-bit access.
    pub temp: u8,
    pub actions: [Action; 3],
    pub outputs: [bool; 3],
    pub flags: u8,
    pub mask: u8,
    /// The cycle this state belongs to.
    pub at: u64,
}

impl Timer {
    pub fn start(&mut self, size: Size, at: u64) {
        (self.size, self.at) = (size, at);
    }

    const fn max(&self) -> u16 {
        match self.size {
            Size::Byte => 0xff,
            Size::Word => u16::MAX,
            Size::HighSpeed => 0x3ff,
        }
    }

    const fn channels(&self) -> usize {
        if matches!(self.size, Size::Byte) { 2 } else { 3 }
    }

    const fn top(&self) -> u16 {
        match self.top {
            Top::Max => self.max(),
            Top::Fixed(top) | Top::Buffered(top) => top,
            Top::CompareA => self.compare[0],
            Top::Capture => self.capture,
        }
    }

    /// The level a channel puts on its pin while it controls it.
    pub fn output(&self, channel: usize) -> Option<bool> {
        self.actions[channel].connected.then_some(self.outputs[channel])
    }

    fn configure(&mut self) {
        let [a, b] = self.control;
        let phase = Kind::Phase { at_bottom: false };
        let exact = Kind::Phase { at_bottom: true };
        (self.kind, self.top) = if self.size == Size::Word {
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
        self.buffered = matches!(self.kind, Kind::Fast | Kind::Phase { .. });
        for channel in 0..self.channels() {
            let code = a >> (6 - 2 * channel) & 3;
            // Toggling at a fixed top is reserved in PWM modes.
            let toggles = channel == 0 && matches!(self.top, Top::CompareA | Top::Capture);
            let code = if code == 1 && self.buffered && !toggles { 0 } else { code };
            self.actions[channel] = Action::new(code, self.buffered.then_some(self.kind));
        }
        if !self.buffered {
            self.load();
        }
    }

    /// Take over the values the program wrote.
    pub fn load(&mut self) {
        if !self.locked {
            self.compare = self.buffer;
            if let Top::Buffered(top) = &mut self.top {
                *top = self.capture;
            }
        }
    }

    pub fn act(&mut self, channel: usize, action: u8) {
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
        let compare = self.compare[..self.channels()].iter().copied();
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
            let up = count == 0 || !self.down && count != top;
            for channel in 0..self.channels() {
                if self.compare[channel] == count {
                    self.flags |= 2 << channel;
                    let action = self.actions[channel];
                    self.act(channel, if up { action.up } else { action.down });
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
                    self.load();
                    for channel in 0..self.channels() {
                        self.act(channel, self.actions[channel].start);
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
                            self.load();
                        }
                    }
                    self.down = false;
                } else if count >= top {
                    if !at_bottom && !self.down {
                        self.load();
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
        if self.size == Size::Byte {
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
        self.prescalers[match (n, self.timers[n].size) {
            (2, _) => 1,
            (_, Size::HighSpeed) => 2,
            _ => 0,
        }]
    }

    /// Bring a timer up to cycle `at`.
    pub(crate) fn sync_timer(&mut self, n: usize, at: u64) {
        let Prescaler { base, held } = self.prescaler(n);
        let timer = &mut self.timers[n];
        if at <= timer.at {
            return;
        }
        let from = std::mem::replace(&mut timer.at, at);
        if !held
            && let (Some(ticks), Some(before)) = (timer.clock.ticks(at - base), timer.clock.ticks(from - base))
        {
            timer.advance(ticks - before);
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
            timer.mask & !timer.flags != 0 || timer.actions.iter().any(|a| a.connected) || self.adc.waits_for(n);
        let Prescaler { base, held } = self.prescaler(n);
        let due = match timer.clock.ticks(timer.at - base) {
            Some(ticks) if watched && !held => {
                base + timer.clock.cycles(ticks + u64::from(timer.quiet_ticks()) + 1)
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

    pub(crate) fn timer_pins(&mut self, n: usize, at: u64) {
        let Some(spec) = self.spec.timers.iter().find(|t| t.index == n) else { return };
        for (channel, &pin) in spec.outputs.iter().enumerate() {
            let Some(pin) = pin else { continue };
            let level = if self.spec.shared.contains(&pin) {
                self.shared_output(pin)
            } else {
                self.timer_output(n, channel)
            };
            self.take(pin, level, at);
        }
    }

    /// The level that output `channel` of a timer gives its pin. Outputs 3 to 5 are the inverted
    /// ones of the high-speed timer.
    pub(crate) fn timer_output(&self, n: usize, channel: usize) -> Option<bool> {
        match self.timers[n].size {
            Size::HighSpeed => self.high_speed_output(channel),
            _ if channel < 3 => self.timers[n].output(channel),
            _ => None,
        }
    }

    pub(crate) fn write_timer(&mut self, n: usize, offset: u8, value: u8, at: u64) {
        self.sync_timer(n, at);
        let timer = &mut self.timers[n];
        let wide = timer.size == Size::Word;
        match (offset, wide) {
            (0, _) => {
                timer.control[0] = value;
                timer.configure();
            }
            (1, _) => {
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
                    // The datasheet allows this only while ICR sets the top. A real chip always does it.
                    6 => timer.capture = value,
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
        for channel in (0..3).filter(|c| value & 0x80 >> c != 0) {
            timer.act(channel, timer.actions[channel].force);
        }
    }

    /// A clock or capture pin changed. The timer notices after its synchronizer, and after the noise
    /// canceler if the program turned that on. It needs the I/O clock.
    pub(crate) fn timer_edge(&mut self, n: usize, capture: bool, rose: bool, at: u64) {
        if self.pause.is_some() {
            return;
        }
        let mut delay = SYNCHRONIZER;
        if capture && self.timers[n].control[1] & NOISE_CANCELER != 0 {
            delay += NOISE_SAMPLES - 1;
            // A pulse that is too short for the canceler has neither edge.
            let last = self.edges.iter().rposition(|edge| edge.capture && edge.timer == n);
            if let Some(last) = last
                && at < self.edges[last].at + NOISE_SAMPLES
            {
                self.edges.remove(last);
                return self.plan_edges();
            }
        }
        self.edges.push(Edge { timer: n, capture, rose, at, due: at + delay });
        self.plan_edges();
    }

    fn plan_edges(&mut self) {
        self.schedule(slot::EDGE, self.edges.iter().map(|edge| edge.due).min().unwrap_or(NEVER));
    }

    pub(crate) fn edge_due(&mut self, at: u64) {
        while let Some(i) = self.edges.iter().position(|edge| edge.due <= at) {
            let Edge { timer: n, capture, rose, .. } = self.edges.remove(i);
            if capture {
                self.sync_timer(n, at - 1);
                let timer = &mut self.timers[n];
                if timer.top != Top::Capture && (timer.control[1] & RISING_CAPTURE != 0) == rose {
                    timer.capture = timer.count;
                    timer.flags |= CAPTURE;
                    self.plan_timer(n);
                }
            } else if matches!(self.timers[n].clock, Clock::Pin { rising } if rising == rose) {
                self.sync_timer(n, at);
                self.timers[n].advance(1);
                self.plan_timer(n);
                self.timer_pins(n, at);
            }
        }
        self.plan_edges();
    }

    /// GTCCR: restart the prescalers, or hold them so that several timers start together.
    pub(crate) fn reset_prescalers(&mut self, value: u8, at: u64) {
        for n in 0..self.timers.len() {
            self.sync_timer(n, at);
        }
        let hold = value & 0x80 != 0;
        for (group, prescaler) in self.prescalers[..2].iter_mut().enumerate() {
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
    pub fn set_compare(&mut self, channel: usize, value: u16) {
        self.buffer[channel] = value;
        if !self.buffered {
            self.load();
        }
    }
}
