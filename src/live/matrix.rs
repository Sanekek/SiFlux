//! LED matrix displays with a MAX7219 for every 8 × 8 LEDs, wired like FC-16 modules. Written from the
//! datasheet of the chip (19-4452).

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
    /// Time-averaged on-fraction per LED, from top-left (`[row][col]`), 0 = off, 255 = always on.
    pub levels: [[u8; 8]; 8],
    /// The share of time that a row is on while its turn lasts, up to 31/32.
    pub brightness: f32,
}

impl Module {
    /// How it looks after quarter turns clockwise.
    pub fn turned(mut self, turns: u8) -> Self {
        for _ in 0..turns % 4 {
            // The lowest row becomes the column on the left.
            let old_rows = self.rows;
            self.rows = std::array::from_fn(|n| {
                old_rows.iter().rev().fold(0, |row, &from| row << 1 | from >> (7 - n) & 1)
            });
            let old_levels = self.levels;
            self.levels = std::array::from_fn(|r| std::array::from_fn(|c| old_levels[7 - c][r]));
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
/// Persistence window for fast per-LED flickering (6 × 4 ms = 24 ms).
const BUCKETS: usize = 6;
const BUCKET_US: u64 = 4_000;

/// Time-accumulated LED activity within one sub-window.
#[derive(Clone, Default)]
struct Bucket {
    /// Cycles each LED was lit in this bucket, indexed `[row][col]` (col 0 = left).
    on: [[u32; 8]; 8],
    /// Cycles the chip was active (on or in display test) in this bucket.
    active: u32,
    /// Sum of `dt * chip_brightness` while active.
    bright: f64,
}

impl Bucket {
    fn clear(&mut self) {
        self.on = [[0; 8]; 8];
        self.active = 0;
        self.bright = 0.;
    }

    fn add(&mut self, rows: &[u8; 8], active: bool, brightness: f32, dt: u32) {
        if !active || dt == 0 {
            return;
        }
        self.active += dt;
        self.bright += f64::from(dt) * f64::from(brightness);
        for (r, &row) in rows.iter().enumerate() {
            let mut bits = row;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                self.on[r][7 - bit] += dt;
                bits &= bits - 1;
            }
        }
    }

    fn fill(&mut self, rows: &[u8; 8], active: bool, brightness: f32, dt: u32) {
        self.clear();
        self.add(rows, active, brightness, dt);
    }
}

/// The registers of one chip, as they are after power-up.
#[derive(Clone, Default)]
struct Chip {
    digits: [u8; 8],
    decode: u8,
    intensity: u8,
    scan_limit: u8,
    on: bool,
    test: bool,
    /// Cached visible rows for the current registers.
    shown_rows: [u8; 8],
    /// Sliding persistence window of recent LED activity.
    buckets: [Bucket; BUCKETS],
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
            _ => return,
        }
        self.shown_rows = self.compute_rows();
    }

    /// Digits that take turns.
    fn scanned(&self) -> u8 {
        if self.test { 8 } else { self.scan_limit + 1 }
    }

    fn active(&self) -> bool {
        self.on || self.test
    }

    fn raw_brightness(&self) -> f32 {
        if self.test { 31. / 32. } else { f32::from(2 * self.intensity + 1) / 32. }
    }

    fn compute_rows(&self) -> [u8; 8] {
        if self.test {
            return [0xff; 8];
        }
        let mut rows = [0; 8];
        for (n, row) in rows.iter_mut().enumerate().take(usize::from(self.scanned())).filter(|_| self.on) {
            let value = self.digits[n];
            *row = if self.decode >> n & 1 != 0 { value & 0x80 | DIGITS[usize::from(value & 0xf)] } else { value };
        }
        rows
    }

    fn module(&self, total: u64) -> Module {
        let rows = self.shown_rows;
        if total == 0 {
            let levels = std::array::from_fn(|r| {
                std::array::from_fn(|c| if rows[r] >> (7 - c) & 1 != 0 { 255 } else { 0 })
            });
            return Module { rows, levels, brightness: self.raw_brightness() };
        }
        let mut sum_on = [[0u64; 8]; 8];
        let mut sum_active = 0u64;
        let mut sum_bright = 0f64;
        for bucket in &self.buckets {
            sum_active += u64::from(bucket.active);
            sum_bright += bucket.bright;
            for (dst_row, src_row) in sum_on.iter_mut().zip(&bucket.on) {
                for (dst, &src) in dst_row.iter_mut().zip(src_row) {
                    *dst += u64::from(src);
                }
            }
        }
        let levels = std::array::from_fn(|r| {
            std::array::from_fn(|c| ((sum_on[r][c] * 255 + total / 2) / total).min(255) as u8)
        });
        let brightness =
            if sum_active > 0 { (sum_bright / sum_active as f64) as f32 } else { self.raw_brightness() };
        Module { rows, levels, brightness }
    }

    fn amps(&self, module: &Module) -> f32 {
        let lit: f32 = module.levels.iter().flatten().map(|&v| f32::from(v) / 255.).sum();
        lit * LED_AMPS * module.brightness / f32::from(self.scanned())
    }
}

/// Modules in a chain, wired to three pins.
pub(super) struct Matrix {
    clock: u8,
    select: u8,
    data: u8,
    /// One 16-bit shift register per chip; index 0 is closest to DIN.
    shift: Vec<u16>,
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
    /// Cycles per persistence bucket (0 disables time integration).
    bucket_cycles: u64,
    last_cycle: u64,
    bucket_idx: usize,
    bucket_elapsed: u64,
    bucket_totals: [u64; BUCKETS],
}

impl Matrix {
    pub fn new([clock, select, data]: [u8; 3], modules: usize, hz: u64) -> Self {
        let bucket_cycles = if hz == 0 { 0 } else { (hz * BUCKET_US / 1_000_000).max(1) };
        Self {
            clock,
            select,
            data,
            shift: vec![0; modules],
            chips: vec![Chip::default(); modules],
            clock_high: false,
            select_high: false,
            bits: 0,
            received: false,
            taken: None,
            woken: false,
            elsewhere: None,
            bucket_cycles,
            last_cycle: 0,
            bucket_idx: 0,
            bucket_elapsed: 0,
            bucket_totals: [0; BUCKETS],
        }
    }

    /// The sketch now drives these pins high.
    pub fn follow(&mut self, cycle: u64, high: u128) {
        let level = |pin: u8| high >> pin & 1 != 0;
        let clock = level(self.clock);
        let select = level(self.select);
        if clock == self.clock_high && select == self.select_high {
            return;
        }
        if clock && !self.clock_high {
            self.shift_bit(level(self.data));
        }
        self.clock_high = clock;
        match (std::mem::replace(&mut self.select_high, select), select) {
            (false, true) => self.take(cycle),
            (true, false) => self.bits = 0,
            _ => (),
        }
    }

    /// The SPI controller sends a byte on its data and clock pins.
    pub fn spi(&mut self, pins: [u8; 2], byte: u8) {
        if pins == [self.data, self.clock] {
            let mut carry = u16::from(byte);
            for reg in &mut self.shift {
                let out = *reg >> 8;
                *reg = (*reg << 8) | carry;
                carry = out;
            }
            self.received = true;
            if !self.select_high {
                self.bits += 8;
            }
        } else {
            self.elsewhere = Some(pins);
        }
    }

    /// The chips shift with the clock, whatever CS is. Other parts on the bus rely on that.
    fn shift_bit(&mut self, bit: bool) {
        let mut carry = u16::from(bit);
        for reg in &mut self.shift {
            let out = *reg >> 15;
            *reg = (*reg << 1) | carry;
            carry = out;
        }
        self.received = true;
        if !self.select_high {
            self.bits += 1;
        }
    }

    /// Accumulate elapsed cycles of the current LED state into the sliding persistence window.
    fn advance_to(&mut self, cycle: u64) {
        if self.bucket_cycles == 0 || cycle <= self.last_cycle {
            return;
        }
        let mut remaining = cycle - self.last_cycle;
        self.last_cycle = cycle;
        let full_window = self.bucket_cycles * BUCKETS as u64;
        if remaining >= full_window {
            let dt = self.bucket_cycles as u32;
            self.bucket_totals = [self.bucket_cycles; BUCKETS];
            self.bucket_idx = BUCKETS - 1;
            self.bucket_elapsed = self.bucket_cycles;
            for chip in &mut self.chips {
                let (rows, active, bright) = (chip.shown_rows, chip.active(), chip.raw_brightness());
                for bucket in &mut chip.buckets {
                    bucket.fill(&rows, active, bright, dt);
                }
            }
            return;
        }
        while remaining > 0 {
            if self.bucket_elapsed == self.bucket_cycles {
                self.bucket_idx = (self.bucket_idx + 1) % BUCKETS;
                self.bucket_elapsed = 0;
                self.bucket_totals[self.bucket_idx] = 0;
                for chip in &mut self.chips {
                    chip.buckets[self.bucket_idx].clear();
                }
            }
            let space = self.bucket_cycles - self.bucket_elapsed;
            let step = remaining.min(space);
            let idx = self.bucket_idx;
            let dt = step as u32;
            self.bucket_totals[idx] += step;
            for chip in &mut self.chips {
                let (rows, active, bright) = (chip.shown_rows, chip.active(), chip.raw_brightness());
                chip.buckets[idx].add(&rows, active, bright, dt);
            }
            self.bucket_elapsed += step;
            remaining -= step;
        }
    }

    /// CS rises, and every chip takes the 16 bits that it has at this moment.
    fn take(&mut self, cycle: u64) {
        self.advance_to(cycle);
        for (chip, &word) in self.chips.iter_mut().zip(&self.shift) {
            chip.write(word);
        }
        self.woken |= self.chips.iter().any(|chip| chip.on);
        if self.bits > 0 {
            self.taken = Some(self.bits);
        }
    }

    pub fn picture(&mut self, cycle: u64) -> Picture {
        self.advance_to(cycle);
        let total: u64 = self.bucket_totals.iter().sum();
        let modules: Vec<_> = self.chips.iter().map(|chip| chip.module(total)).collect();
        let state = self.state(&modules);
        Picture { modules, state }
    }

    fn state(&self, modules: &[Module]) -> State {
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
            _ => State::On(self.chips.iter().zip(modules).map(|(chip, m)| chip.amps(m)).sum()),
        }
    }
}

#[cfg(test)]
mod tests;
