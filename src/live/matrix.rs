//! LED matrix displays with a MAX7219 for every 8 × 8 LEDs, wired like FC-16 modules. Written from the
//! datasheet of the chip (19-4452).

use std::collections::VecDeque;

/// What a display shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// In the order of the data, each as if its connector were on the right.
    pub modules: Vec<Module>,
    pub state: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Module {
    /// From the top. The highest bit is the LED on the left.
    pub rows: [u8; 8],
    /// The share of time that a row is on while its turn lasts, up to 31/32.
    pub brightness: f32,
}

impl Module {
    /// How it looks after quarter turns clockwise.
    pub fn turned(mut self, turns: u8) -> Self {
        for _ in 0..turns % 4 {
            // The lowest row becomes the column on the left.
            let old = self.rows;
            self.rows =
                std::array::from_fn(|n| old.iter().rev().fold(0, |row, &from| row << 1 | from >> (7 - n) & 1));
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Nothing arrived yet.
    Silent,
    /// The sketch uses the SPI controller, which sends on these Arduino pins instead.
    OtherPins([u8; 2]),
    /// Data arrived, but CS did not rise after it.
    NotTaken,
    /// The last command was too short to reach every module.
    Short {
        bits: usize,
        needed: usize,
    },
    /// It starts like this, and the sketch has not turned it on.
    Asleep,
    ShutDown,
    /// Some modules are shut down.
    Partly {
        off: usize,
        all: usize,
    },
    Test,
    Rows(u8),
    /// It turns bytes into the segments of digits.
    Digits,
    /// About this much current, in amperes.
    On(f32),
}

/// What USB gives a board and everything on it.
const USB_AMPS: f32 = 0.5;

impl State {
    pub fn text(&self) -> String {
        match *self {
            Self::Silent => "No data yet".into(),
            Self::OtherPins([data, clock]) => {
                format!("SPI sends on D{data} and D{clock}. Wire DIN and CLK there")
            }
            Self::NotTaken => "Gets data, but CS does not rise after it".into(),
            Self::Short { bits, needed } => {
                format!("CS rises after {bits} bits. {} modules need {needed}", needed / 16)
            }
            Self::Asleep => "Still shut down. Write 1 to register 12".into(),
            Self::ShutDown => "Shut down".into(),
            Self::Partly { off, all } => format!("{off} of {all} modules are shut down"),
            Self::Test => "Display test, all LEDs are on".into(),
            Self::Rows(1) => "Shows 1 of 8 rows. Write 7 to register 11".into(),
            Self::Rows(rows) => format!("Shows {rows} of 8 rows. Write 7 to register 11"),
            Self::Digits => "Decodes digits. Write 0 to register 9".into(),
            Self::On(amps) if amps > USB_AMPS => format!("On · about {amps:.1} A, more than USB gives"),
            Self::On(amps) if amps >= 0.01 => format!("On · about {:.0} mA", amps * 1000.),
            Self::On(_) => "On · all LEDs are dark".into(),
        }
    }

    /// Whether this is what a sketch usually wants. `None` if there is nothing to say.
    pub fn good(&self) -> Option<bool> {
        match self {
            Self::Silent | Self::ShutDown => None,
            Self::On(amps) => Some(*amps <= USB_AMPS),
            _ => Some(false),
        }
    }
}

/// Segments A to G for the characters of the decoder, with A in bit 6.
const DIGITS: [u8; 16] =
    [0x7e, 0x30, 0x6d, 0x79, 0x33, 0x5b, 0x5f, 0x70, 0x7f, 0x7b, 0x01, 0x4f, 0x37, 0x0e, 0x67, 0x00];
/// Current of an LED while it is on, with the usual resistor of 10 kΩ.
const LED_AMPS: f32 = 0.04;

/// The registers of one chip, as they are after power-up.
#[derive(Clone, Default)]
struct Chip {
    digits: [u8; 8],
    decode: u8,
    intensity: u8,
    scan_limit: u8,
    on: bool,
    test: bool,
}

impl Chip {
    fn write(&mut self, word: u16) {
        let value = word as u8;
        match word >> 8 & 0xf {
            digit @ 1..=8 => self.digits[usize::from(digit) - 1] = value,
            9 => self.decode = value,
            10 => self.intensity = value & 0xf,
            11 => self.scan_limit = value & 7,
            12 => self.on = value & 1 != 0,
            15 => self.test = value & 1 != 0,
            // Zero does nothing, so that a chip can pass a command on.
            _ => (),
        }
    }

    /// Digits that take turns.
    fn scanned(&self) -> u8 {
        if self.test { 8 } else { self.scan_limit + 1 }
    }

    fn module(&self) -> Module {
        if self.test {
            return Module { rows: [0xff; 8], brightness: 31. / 32. };
        }
        let mut rows = [0; 8];
        for (n, row) in rows.iter_mut().enumerate().take(usize::from(self.scanned())).filter(|_| self.on) {
            let value = self.digits[n];
            *row = if self.decode >> n & 1 != 0 { value & 0x80 | DIGITS[usize::from(value & 0xf)] } else { value };
        }
        Module { rows, brightness: f32::from(2 * self.intensity + 1) / 32. }
    }

    fn amps(&self) -> f32 {
        let Module { rows, brightness } = self.module();
        let lit: u32 = rows.iter().map(|row| row.count_ones()).sum();
        lit as f32 * LED_AMPS * brightness / f32::from(self.scanned())
    }
}

/// Modules in a chain, wired to three pins.
pub(super) struct Matrix {
    clock: u8,
    select: u8,
    data: u8,
    /// The shift registers of all chips, with the bit that came first in front.
    shift: VecDeque<bool>,
    chips: Vec<Chip>,
    clock_high: bool,
    select_high: bool,
    /// Bits since CS went low.
    bits: usize,
    received: bool,
    /// The length of the last command.
    taken: Option<usize>,
    woken: bool,
    /// Where the SPI controller sends, if that is not here.
    elsewhere: Option<[u8; 2]>,
}

impl Matrix {
    pub fn new([clock, select, data]: [u8; 3], modules: usize) -> Self {
        Self {
            clock,
            select,
            data,
            shift: vec![false; 16 * modules].into(),
            chips: vec![Chip::default(); modules],
            clock_high: false,
            select_high: false,
            bits: 0,
            received: false,
            taken: None,
            woken: false,
            elsewhere: None,
        }
    }

    /// The sketch now drives these pins high.
    pub fn follow(&mut self, high: u128) {
        let level = |pin: u8| high >> pin & 1 != 0;
        let clock = level(self.clock);
        if clock && !std::mem::replace(&mut self.clock_high, clock) {
            self.shift_in(std::iter::once(level(self.data)));
        }
        self.clock_high = clock;
        let select = level(self.select);
        match (std::mem::replace(&mut self.select_high, select), select) {
            (false, true) => self.take(),
            (true, false) => self.bits = 0,
            _ => (),
        }
    }

    /// The SPI controller sends a byte on its data and clock pins.
    pub fn spi(&mut self, pins: [u8; 2], byte: u8) {
        if pins == [self.data, self.clock] {
            self.shift_in((0..8).rev().map(|bit| byte >> bit & 1 != 0));
        } else {
            self.elsewhere = Some(pins);
        }
    }

    /// The chips shift with the clock, whatever CS is. Other parts on the bus rely on that.
    fn shift_in(&mut self, bits: impl Iterator<Item = bool>) {
        let before = self.shift.len();
        self.shift.extend(bits);
        let count = self.shift.len() - before;
        self.shift.drain(..count);
        self.received = true;
        if !self.select_high {
            self.bits += count;
        }
    }

    /// CS rises, and every chip takes the 16 bits that it has at this moment.
    fn take(&mut self) {
        // What came first is in the last chip.
        for (n, chip) in self.chips.iter_mut().rev().enumerate() {
            chip.write(self.shift.range(16 * n..16 * (n + 1)).fold(0, |word, &bit| word << 1 | u16::from(bit)));
        }
        self.woken |= self.chips.iter().any(|chip| chip.on);
        if self.bits > 0 {
            self.taken = Some(self.bits);
        }
    }

    pub fn picture(&self) -> Picture {
        Picture { modules: self.chips.iter().map(Chip::module).collect(), state: self.state() }
    }

    fn state(&self) -> State {
        let all = self.chips.len();
        let count = |is: fn(&Chip) -> bool| self.chips.iter().filter(|chip| is(chip)).count();
        let off = count(|chip| !chip.on && !chip.test);
        let rows = self.chips.iter().filter(|chip| chip.on).map(Chip::scanned).min().unwrap_or(8);
        match (self.taken, self.elsewhere) {
            (None, Some(pins)) if !self.received => State::OtherPins(pins),
            (None, _) if !self.received => State::Silent,
            (None, _) => State::NotTaken,
            (Some(bits), _) if bits < 16 * all => State::Short { bits, needed: 16 * all },
            _ if off == all => {
                if self.woken {
                    State::ShutDown
                } else {
                    State::Asleep
                }
            }
            _ if off > 0 => State::Partly { off, all },
            _ if count(|chip| chip.test) > 0 => State::Test,
            _ if rows < 8 => State::Rows(rows),
            _ if count(|chip| chip.decode != 0) > 0 => State::Digits,
            _ => State::On(self.chips.iter().map(Chip::amps).sum()),
        }
    }
}

#[cfg(test)]
mod tests;
