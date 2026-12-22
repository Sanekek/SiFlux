//! Analog to digital converter.
use crate::{Avr, Chip, Event, Gap, NEVER, slot};

const ENABLE: u8 = 0x80;
const START: u8 = 0x40;
const AUTO_TRIGGER: u8 = 0x20;
const FLAG: u8 = 0x10;
const INTERRUPT: u8 = 0x08;

/// Voltages of the board in millivolts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Supply {
    pub vcc: f32,
    /// The AREF pin. `None` when nothing is connected to it.
    pub aref: Option<f32>,
}

impl Default for Supply {
    fn default() -> Self {
        Self { vcc: 5000.0, aref: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Sample,
    Finish,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Adc {
    pub supply: Supply,
    /// What the host measured for the conversion in progress.
    pub sample: f32,
    second: f32,
    control: u8,
    trigger: u8,
    multiplexer: u8,
    result: u16,
    /// ADCL was read, so the result must not change until ADCH is read too.
    locked: bool,
    warm: bool,
    enabled_at: u64,
    step: Option<Step>,
    finish_at: u64,
    /// Multiplexer and reference belong to the conversion from its start.
    source: (u8, u8),
    trigger_high: bool,
}

/// Where a conversion takes its voltage from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Input {
    Channel(u8),
    Difference {
        plus: u8,
        minus: u8,
        gain: f32,
    },
    /// A fixed voltage inside the chip, in millivolts.
    Internal(f32),
}

impl Adc {
    pub fn restart(&mut self) {
        *self = Self { supply: self.supply, ..Self::default() };
    }

    pub fn set_difference(&mut self, plus: f32, minus: f32) {
        (self.sample, self.second) = (plus, minus);
    }

    pub fn finished(&mut self) {
        self.control &= !FLAG;
    }

    const fn divider(&self) -> u64 {
        match self.control & 7 {
            0 => 2,
            n => 1 << n,
        }
    }

    /// The timer whose flags start conversions, and the flag bit.
    const fn timer_trigger(&self) -> Option<(usize, u8)> {
        if self.control & (ENABLE | AUTO_TRIGGER) != ENABLE | AUTO_TRIGGER {
            return None;
        }
        match self.trigger {
            3 => Some((0, 0x02)),
            4 => Some((0, 0x01)),
            5 => Some((1, 0x04)),
            6 => Some((1, 0x01)),
            7 => Some((1, 0x20)),
            8..12 => Some((4, 1 << (self.trigger - 8))),
            _ => None,
        }
    }

    pub fn waits_for(&self, timer: usize) -> bool {
        matches!(self.timer_trigger(), Some((n, _)) if n == timer)
    }

    fn input(&self, chip: Chip, selected: u8) -> Input {
        const GAP: f32 = 1100.0;
        // About 25 °C.
        const TEMPERATURE: f32 = 314.0;
        let difference = |plus, minus, gain| Input::Difference { plus, minus, gain };
        match (chip, selected) {
            (Chip::Atmega168 | Chip::Atmega328p, n) => match n & 15 {
                n @ 0..=7 => Input::Channel(n),
                8 => Input::Internal(TEMPERATURE),
                14 => Input::Internal(GAP),
                _ => Input::Internal(0.0),
            },
            (Chip::Atmega32u4, n) => match n {
                0 | 1 | 4..=7 => Input::Channel(n),
                0x20..=0x25 => Input::Channel(n - 0x20 + 8),
                0x09 => difference(1, 0, 10.0),
                0x0b => difference(1, 0, 200.0),
                0x10 => difference(0, 1, 1.0),
                0x14..=0x17 => difference(n & 7, 1, 1.0),
                0x1e => Input::Internal(GAP),
                0x27 => Input::Internal(TEMPERATURE),
                0x28..=0x2b => difference(n - 0x28 + 4, 0, 10.0),
                0x2c..=0x2f => difference(n - 0x2c + 4, 1, 10.0),
                0x30..=0x33 => difference(n - 0x30 + 4, 0, 200.0),
                0x34..=0x37 => difference(n - 0x34 + 4, 1, 200.0),
                0x26 => difference(1, 0, 40.0),
                0x38..=0x3b => difference(n - 0x38 + 4, 0, 40.0),
                0x3c..=0x3f => difference(n - 0x3c + 4, 1, 40.0),
                _ => Input::Internal(0.0),
            },
            (_, n) => {
                let bank = n >> 2 & 8;
                match n & 0x1f {
                    n @ 0..=7 => Input::Channel(bank + n),
                    n @ 8..=15 => {
                        let base = bank + (n >> 1 & 2);
                        difference(base + (n & 1), base, if n & 2 == 0 { 10.0 } else { 200.0 })
                    }
                    n @ 0x10..=0x17 => difference(bank + (n & 7), bank + 1, 1.0),
                    n @ 0x18..=0x1d => difference(bank + (n & 7), bank + 2, 1.0),
                    0x1e if bank == 0 => Input::Internal(GAP),
                    _ => Input::Internal(0.0),
                }
            }
        }
    }

    fn reference(&self, chip: Chip, bits: u8) -> f32 {
        let big = matches!(chip, Chip::Atmega1280 | Chip::Atmega2560);
        let small = matches!(chip, Chip::Atmega168 | Chip::Atmega328p);
        match bits {
            1 => self.supply.vcc,
            2 if big => 1100.0,
            3 if small => 1100.0,
            3 => 2560.0,
            // Without a source, AREF only holds the charge of its capacitor.
            _ => self.supply.aref.unwrap_or(self.supply.vcc),
        }
    }

    fn convert(&self, chip: Chip) -> u16 {
        let (selected, reference) = self.source;
        let reference = self.reference(chip, reference).max(1.0);
        let steps = |millivolts: f32| (millivolts * 1024.0 / reference).floor().clamp(0.0, 1023.0) as u16;
        match self.input(chip, selected) {
            Input::Channel(_) => steps(self.sample),
            Input::Internal(millivolts) => steps(millivolts),
            Input::Difference { gain, .. } => {
                let value = ((self.sample - self.second) * gain * 512.0 / reference).floor().clamp(-512.0, 511.0);
                value as i16 as u16 & 0x3ff
            }
        }
    }
}

impl Avr {
    pub fn set_supply(&mut self, supply: Supply) {
        self.adc.supply = supply;
    }

    fn start_conversion(&mut self, at: u64) {
        let adc = &mut self.adc;
        let divider = adc.divider();
        // Channels above 31 have their top bit in ADCSRB.
        let high = match self.chip {
            Chip::Atmega168 | Chip::Atmega328p => 0,
            Chip::Atmega1280 | Chip::Atmega2560 => (self.data[0x7b] & 8) << 2,
            Chip::Atmega32u4 => self.data[0x7b] & 0x20,
        };
        adc.source = (adc.multiplexer & 0x1f | high, adc.multiplexer >> 6);
        // The conversion starts on the next ADC clock. The first one also starts up the circuit.
        let first = at + (divider - (at - adc.enabled_at) % divider) % divider;
        let (sample, finish) = if adc.warm { (3, 26) } else { (27, 50) };
        adc.warm = true;
        adc.control |= START;
        adc.step = Some(Step::Sample);
        adc.finish_at = first + finish * divider / 2;
        self.schedule(slot::ADC, first + sample * divider / 2);
        if self.adc.source.1 == 0 && self.adc.supply.aref.is_none() {
            self.note(Gap::AnalogReference);
        }
    }

    pub(crate) fn adc_due(&mut self, at: u64) {
        match self.adc.step {
            Some(Step::Sample) => {
                self.adc.step = Some(Step::Finish);
                match self.adc.input(self.chip, self.adc.source.0) {
                    Input::Channel(channel) => self.emit(at, Event::Analog { channel }),
                    Input::Difference { plus, minus, .. } => self.emit(at, Event::Difference { plus, minus }),
                    Input::Internal(_) => {}
                }
                self.schedule(slot::ADC, self.adc.finish_at);
            }
            Some(Step::Finish) => {
                self.adc.step = None;
                if !self.adc.locked {
                    self.adc.result = self.adc.convert(self.chip);
                }
                self.adc.control = self.adc.control & !START | FLAG;
                self.adc_request();
                // Free running.
                if self.adc.control & AUTO_TRIGGER != 0 && self.adc.trigger == 0 {
                    self.start_conversion(at);
                }
            }
            None => {}
        }
    }

    fn adc_request(&mut self) {
        let both = FLAG | INTERRUPT;
        self.request(self.spec.adc, self.adc.control & both == both);
    }

    /// Start a conversion when the chosen timer flag rises.
    pub(crate) fn trigger_adc(&mut self, timer: usize) {
        if let Some((n, bit)) = self.adc.timer_trigger()
            && n == timer
        {
            let high = self.timers[n].flags & bit != 0;
            if high && !std::mem::replace(&mut self.adc.trigger_high, high) && self.adc.step.is_none() {
                self.start_conversion(self.timers[n].at);
            }
            self.adc.trigger_high = high;
        }
    }

    pub(crate) fn read_adc(&mut self, offset: u8) -> u8 {
        let adc = &mut self.adc;
        let result = if adc.multiplexer & 0x20 != 0 { adc.result << 6 } else { adc.result };
        match offset {
            0 => {
                adc.locked = true;
                result as u8
            }
            1 => {
                adc.locked = false;
                (result >> 8) as u8
            }
            2 => adc.control,
            3 => self.data[0x7b],
            _ => adc.multiplexer,
        }
    }

    pub(crate) fn write_adc(&mut self, offset: u8, value: u8, at: u64) {
        match offset {
            2 => {
                let old = self.adc.control;
                let flag = old & FLAG & !value;
                self.adc.control = value & !(START | FLAG) | flag | old & START;
                if value & ENABLE == 0 {
                    self.adc.control &= !START;
                    self.adc.step = None;
                    self.adc.warm = false;
                    self.schedule(slot::ADC, NEVER);
                } else {
                    if old & ENABLE == 0 {
                        self.adc.enabled_at = at;
                    }
                    if value & START != 0 && self.adc.step.is_none() {
                        self.start_conversion(at);
                    }
                }
                self.adc_request();
            }
            3 => {
                self.adc.trigger = value & if self.chip == Chip::Atmega32u4 { 15 } else { 7 };
                self.data[0x7b] = value;
            }
            4 => self.adc.multiplexer = value,
            _ => return,
        }
        if let Some((n, bit)) = self.adc.timer_trigger() {
            self.adc.trigger_high = self.timers[n].flags & bit != 0;
            self.plan_timer(n);
        }
    }

    pub(crate) fn trigger_adc_external(&mut self, at: u64) {
        let adc = &self.adc;
        if adc.control & AUTO_TRIGGER != 0 && adc.trigger == 2 {
            self.quiet_conversion(at);
        }
    }

    /// Entering ADC noise reduction starts a conversion.
    pub(crate) fn quiet_conversion(&mut self, at: u64) {
        if self.adc.control & ENABLE != 0 && self.adc.step.is_none() {
            self.start_conversion(at);
        }
    }
}
