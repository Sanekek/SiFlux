//! Timer 4 of the ATmega32U4: ten bits, a clock of up to 64 MHz from the PLL, and three output pairs.
//!
//! It counts like the other timers, so only its registers and pins are here. Pin changes round up to
//! a whole CPU cycle. The chip adds a constant delay of about one tick that is left out.
use crate::{
    Avr, Gap,
    timer::{Action, Clock, Kind, Prescaler, Top},
};

const TIMER: usize = 4;

pub(crate) const TIFR4: u16 = 0x39;
const PLLCSR: u16 = 0x49;
const PLLFRQ: u16 = 0x52;
const TIMSK4: u16 = 0x72;
const TCNT4: u16 = 0xbe;
const TC4H: u16 = 0xbf;
const TCCR4A: u16 = 0xc0;
const TCCR4B: u16 = 0xc1;
const TCCR4C: u16 = 0xc2;
const TCCR4D: u16 = 0xc3;
const TCCR4E: u16 = 0xc4;
const OCR4A: u16 = 0xcf;
const OCR4B: u16 = 0xd0;
const OCR4C: u16 = 0xd1;
const OCR4D: u16 = 0xd2;
const DT4: u16 = 0xd4;

pub(crate) const REGISTERS: [u16; 16] = [
    TIFR4, PLLCSR, PLLFRQ, TIMSK4, TCNT4, TC4H, TCCR4A, TCCR4B, TCCR4C, TCCR4D, TCCR4E, OCR4A, OCR4B, OCR4C,
    OCR4D, DT4,
];

/// PLLE and PLOCK.
const ENABLED: u8 = 2;
const INVERTED: u8 = 0x80;
const SIX_OUTPUTS: u8 = 2;
const ENHANCED: u8 = 0x40;
const FAULT_PROTECTION: u8 = 0x40;

/// TIFR4 and TIMSK4 order their bits differently from the other timers.
const fn to_flags(value: u8) -> u8 {
    value >> 2 & 1 | value >> 5 & 2 | value >> 3 & 4 | value >> 4 & 8
}

const fn from_flags(flags: u8) -> u8 {
    (flags & 1) << 2 | (flags & 2) << 5 | (flags & 4) << 3 | (flags & 8) << 4
}

impl Avr {
    pub(crate) fn restart_high_speed(&mut self) {
        self.data[usize::from(PLLFRQ)] = 4;
        let timer = &mut self.timers[TIMER];
        (timer.capture, timer.top) = (0xff, Top::Buffered(0xff));
    }

    pub(crate) fn read_high_speed(&mut self, address: u16, at: u64) -> u8 {
        self.sync_timer(TIMER, at);
        let plain = self.data[usize::from(address)];
        let timer = &mut self.timers[TIMER];
        let value = match address {
            TIFR4 => return from_flags(timer.flags),
            TIMSK4 => return from_flags(timer.mask),
            TC4H => return timer.temp,
            // The PLL locks at once.
            PLLCSR => return plain & !1 | plain >> 1 & 1,
            TCNT4 => timer.count,
            OCR4A => timer.buffer[0],
            OCR4B => timer.buffer[1],
            OCR4C => timer.capture,
            OCR4D => timer.buffer[2],
            _ => return plain,
        };
        let [low, high] = value.to_le_bytes();
        timer.temp = high;
        low
    }

    pub(crate) fn write_high_speed(&mut self, address: u16, value: u8, at: u64) {
        self.sync_timer(TIMER, at);
        let timer = &mut self.timers[TIMER];
        let wide = u16::from_le_bytes([value, timer.temp & 3]);
        let mut forced = 0;
        match address {
            TIFR4 => timer.flags &= !to_flags(value),
            TIMSK4 => timer.mask = to_flags(value),
            TC4H => timer.temp = value & 7,
            TCNT4 => (timer.count, timer.blocked, timer.down) = (wide, true, false),
            OCR4A => timer.set_compare(0, wide),
            OCR4B => timer.set_compare(1, wide),
            OCR4D => timer.set_compare(2, wide),
            OCR4C => {
                // Three is the smallest top.
                timer.capture = wide.max(3);
                if !timer.buffered {
                    timer.load();
                }
            }
            TCCR4A => {
                // The two registers show the same output modes of A and B.
                self.data[usize::from(TCCR4C)] = self.data[usize::from(TCCR4C)] & 0x0f | value & 0xf0;
                self.data[usize::from(TCCR4A)] = value & 0xf3;
                forced = value >> 3 & 1 | value >> 1 & 2;
            }
            TCCR4C => {
                self.data[usize::from(TCCR4A)] = self.data[usize::from(TCCR4A)] & 0x0f | value & 0xf0;
                self.data[usize::from(TCCR4C)] = value & 0xfd;
                forced = value << 1 & 4;
            }
            TCCR4B => {
                self.data[usize::from(TCCR4B)] = value & 0xbf;
                if value & 0x40 != 0 {
                    self.prescalers[2] = Prescaler { base: at, held: false };
                }
            }
            _ => self.data[usize::from(address)] = value,
        }
        self.configure_high_speed();
        let timer = &mut self.timers[TIMER];
        for channel in (0..3).filter(|c| forced & 1 << c != 0) {
            timer.act(channel, timer.actions[channel].force);
        }
        self.plan_timer(TIMER);
        self.timer_pins(TIMER, at);
    }

    fn configure_high_speed(&mut self) {
        let register = |address: u16| self.data[usize::from(address)];
        let [a, b, c, d, e] = [TCCR4A, TCCR4B, TCCR4C, TCCR4D, TCCR4E].map(register);
        let codes = [a >> 6, a >> 4 & 3, c >> 2 & 3];
        let pwm = [a & 2 != 0, a & 1 != 0, c & 1 != 0];
        let clock = self.high_speed_clock(b & 15);
        let unmodeled = e & ENHANCED != 0
            || d & FAULT_PROTECTION != 0
            || register(DT4) != 0 && (0..3).any(|i| pwm[i] && codes[i] == 1);

        let timer = &mut self.timers[TIMER];
        timer.clock = clock;
        timer.buffered = pwm.contains(&true);
        timer.kind = if timer.buffered && d & 1 != 0 { Kind::Phase { at_bottom: true } } else { Kind::Fast };
        timer.down &= timer.kind != Kind::Fast;
        for channel in 0..3 {
            // Mode 1 drives both pins of a pair. The waveform is that of mode 2.
            let code = if pwm[channel] && codes[channel] == 1 { 2 } else { codes[channel] };
            timer.actions[channel] = Action::new(code, pwm[channel].then_some(timer.kind));
        }
        timer.locked = e & 0x80 != 0;
        if !timer.buffered {
            timer.load();
        }
        if unmodeled {
            self.note(Gap::HighSpeedTimer);
        }
    }

    /// The CPU clock or the PLL, divided by powers of two.
    fn high_speed_clock(&self, select: u8) -> Clock {
        let Some(shift) = select.checked_sub(1) else { return Clock::Stopped };
        let pll = self.data[usize::from(PLLFRQ)];
        // Halves of a cycle, because one of the dividers is 1.5.
        let divider = match pll >> 4 & 3 {
            0 => return Clock::Divided(1 << shift),
            1 => 2,
            2 => 3,
            _ => 4,
        };
        let mhz: u64 = match pll & 15 {
            n @ (3..=5 | 7..=10) => 16 + 8 * u64::from(n),
            _ => return Clock::Stopped,
        };
        if self.data[usize::from(PLLCSR)] & ENABLED == 0 {
            return Clock::Stopped;
        }
        Clock::Ratio { ticks: 2 * mhz * 1_000_000, cycles: (divider * u64::from(self.clock_hz)) << shift }
    }

    /// OC4A, OC4B and OC4D, then their inverted partners.
    pub(crate) fn high_speed_output(&self, output: usize) -> Option<bool> {
        let register = |address: u16| self.data[usize::from(address)];
        let [a, c, d] = [TCCR4A, TCCR4C, TCCR4D].map(register);
        let (channel, inverted) = (output % 3, output >= 3);
        let code = [a >> 6, a >> 4 & 3, c >> 2 & 3][channel];
        let pwm = [a & 2, a & 1, c & 1][channel] != 0;
        let flip = inverted ^ (register(TCCR4B) & INVERTED != 0);
        let timer = &self.timers[TIMER];
        if d & SIX_OUTPUTS != 0 && a & 2 != 0 {
            // Channel A drives every pin that is switched on.
            let enabled = register(TCCR4E) >> (2 * channel + usize::from(!inverted)) & 1 != 0;
            return (code != 0 && enabled).then_some(timer.outputs[0] ^ flip);
        }
        (code != 0 && (!inverted || pwm && code == 1)).then_some(timer.outputs[channel] ^ flip)
    }
}
