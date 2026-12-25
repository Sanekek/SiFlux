//! OLED displays of 128 × 64 dots with an SSD1306 on I2C, wired like the usual modules: text is upright
//! with the pins above it after the commands 0xA1 and 0xC8. Written from the datasheet of the chip
//! (revision 1.1) and its application note about the charge pump.

use super::{
    display,
    i2c::{Chip, Silence},
};

const COLUMNS: usize = 128;
const LINES: usize = 64;
const PAGES: usize = 8;

/// What a display shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// From the top. The highest bit is the dot on the left.
    pub rows: Box<[u128; LINES]>,
    /// The share of the full current through the dots.
    pub brightness: f32,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Silent(Silence),
    /// It starts like this, and the sketch has not turned it on.
    Asleep,
    Off,
    /// It is on, but nothing makes the voltage for the dots.
    NoPump,
    /// It drives fewer lines than it has.
    Rows(u8),
    /// The lines are not in the order in which the glass is wired.
    Mixed,
    AllOn,
    /// It shows memory that the sketch never wrote.
    Noise,
    On,
}

impl State {
    pub fn text(&self) -> String {
        match self {
            Self::Silent(why) => return why.text(),
            Self::Asleep => "Still off. Send 0xAF, or call begin()",
            Self::Off => "Off",
            Self::NoPump => "Dark, as its charge pump is off. Send 0x8D, 0x14",
            Self::Rows(rows) => return format!("Shows {rows} of 64 lines. Set the sketch to 128 x 64"),
            Self::Mixed => "Mixes up its lines. Send 0xDA, 0x12",
            Self::AllOn => "All dots are on. Send 0xA4 to see the picture",
            Self::Noise => "On · parts that were never written show noise",
            Self::On => "On",
        }
        .into()
    }

    /// Whether this is what a sketch usually wants. `None` if there is nothing to say.
    pub fn good(&self) -> Option<bool> {
        match self {
            Self::Silent(why) => why.good(),
            Self::Off => None,
            Self::On => Some(true),
            _ => Some(false),
        }
    }
}

/// How many bytes follow a command.
const fn arguments(command: u8) -> usize {
    match command {
        0x20 | 0x81 | 0x8d | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb => 1,
        0x21 | 0x22 | 0xa3 => 2,
        0x29 | 0x2a => 5,
        0x26 | 0x27 => 6,
        _ => 0,
    }
}

/// What the next byte on the bus is.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    /// Tells what follows.
    Control,
    One {
        data: bool,
    },
    Rest {
        data: bool,
    },
}

/// Where the next byte of the picture goes, between the ends that the sketch chose.
#[derive(Clone, Copy)]
struct Pointer {
    at: usize,
    first: usize,
    last: usize,
}

impl Pointer {
    fn new(first: u8, last: u8, count: usize) -> Self {
        let [first, last] = [first, last].map(|n| usize::from(n) % count);
        Self { at: first, first, last }
    }

    /// Whether it starts again.
    fn advance(&mut self, count: usize) -> bool {
        let wraps = self.at == self.last || self.at + 1 == count;
        self.at = if wraps { self.first } else { self.at + 1 };
        wraps
    }
}

#[derive(Clone, Copy)]
struct Scroll {
    /// Towards the last segment.
    up: bool,
    pages: [usize; 2],
    frames: u32,
    lines: usize,
}

pub(super) struct Oled {
    /// Cycles of the board per second.
    hz: u64,
    next: Next,
    /// A command that waits for more bytes. They may come in another transmission.
    command: Vec<u8>,
    commanded: bool,
    woken: bool,

    /// By page and segment. The lowest bit is the first line of the page.
    memory: [[u8; COLUMNS]; PAGES],
    /// Segments of each page that the sketch wrote.
    written: [u128; PAGES],
    mode: u8,
    column: Pointer,
    page: Pointer,
    /// Where a line starts in page mode.
    left: usize,

    on: bool,
    pump: bool,
    contrast: u8,
    all_on: bool,
    inverse: bool,
    /// Column 0 is on the last segment, for bytes that arrive from now on.
    mirrored: bool,
    /// It drives the last line first.
    upward: bool,
    lines: usize,
    start: usize,
    offset: usize,
    /// The wiring of the glass that the chip assumes.
    pins: u8,
    clock: u8,
    precharge: u8,

    /// The first line and the number of lines that move up.
    area: [usize; 2],
    scroll: Option<Scroll>,
    scrolling: bool,
    raised: usize,
    /// When it moves next.
    due: u64,
}

impl Oled {
    pub fn new(hz: u64) -> Self {
        // The memory starts with anything in it. This is as good as any and always the same.
        let mut noise = 0x2545_f491_u32;
        let memory = std::array::from_fn(|_| {
            std::array::from_fn(|_| {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                noise as u8
            })
        });
        Self {
            hz,
            next: Next::Control,
            command: vec![],
            commanded: false,
            woken: false,
            memory,
            written: [0; PAGES],
            mode: 2,
            column: Pointer::new(0, 127, COLUMNS),
            page: Pointer::new(0, 7, PAGES),
            left: 0,
            on: false,
            pump: false,
            contrast: 0x7f,
            all_on: false,
            inverse: false,
            mirrored: false,
            upward: false,
            lines: LINES,
            start: 0,
            offset: 0,
            pins: 0x12,
            clock: 0x80,
            precharge: 0x22,
            area: [0, LINES],
            scroll: None,
            scrolling: false,
            raised: 0,
            due: 0,
        }
    }

    fn store(&mut self, byte: u8) {
        let column = self.column.at;
        let segment = if self.mirrored { COLUMNS - 1 - column } else { column };
        self.memory[self.page.at][segment] = byte;
        self.written[self.page.at] |= 1 << segment;
        match self.mode {
            0 if self.column.advance(COLUMNS) => _ = self.page.advance(PAGES),
            1 if self.page.advance(PAGES) => _ = self.column.advance(COLUMNS),
            0 | 1 => (),
            _ => self.column.at = if column + 1 == COLUMNS { self.left } else { column + 1 },
        }
    }

    fn run(&mut self, cycle: u64, command: u8, values: &[u8]) {
        let value = values.first().copied().unwrap_or_default();
        match command {
            // The datasheet has these for page mode only, but libraries rely on them in every mode.
            0x00..=0x0f => self.move_to(self.column.at & 0x70 | usize::from(command)),
            0x10..=0x1f => self.move_to(self.column.at & 0x0f | usize::from(command & 7) << 4),
            0xb0..=0xb7 => self.page.at = usize::from(command & 7),
            0x20 => self.mode = value & 3,
            0x21 => self.column = Pointer::new(value, values[1], COLUMNS),
            0x22 => self.page = Pointer::new(value, values[1], PAGES),
            0x40..=0x7f => self.start = usize::from(command & 0x3f),
            0x81 => self.contrast = value,
            0x8d => self.pump = value & 4 != 0,
            0xa0 | 0xa1 => self.mirrored = command & 1 != 0,
            0xa4 | 0xa5 => self.all_on = command & 1 != 0,
            0xa6 | 0xa7 => self.inverse = command & 1 != 0,
            // Fewer than 16 lines are invalid.
            0xa8 if value & 0x3f >= 15 => self.lines = usize::from(value & 0x3f) + 1,
            0xae | 0xaf => {
                self.on = command & 1 != 0;
                self.woken |= self.on;
            }
            0xc0..=0xc7 => self.upward = false,
            0xc8..=0xcf => self.upward = true,
            0xd3 => self.offset = usize::from(value & 0x3f),
            0xd5 => self.clock = value,
            0xd9 => self.precharge = value,
            0xda => self.pins = value,
            0x26 | 0x27 | 0x29 | 0x2a => {
                let lines = if command >= 0x29 { usize::from(values[4] & 0x3f) } else { 0 };
                self.scroll = Some(Scroll {
                    // Right is the way to the higher columns, which is right on the glass if text is upright.
                    up: matches!(command, 0x26 | 0x29) != self.mirrored,
                    pages: [values[1], values[3]].map(|page| usize::from(page & 7)),
                    frames: [5, 64, 128, 256, 3, 4, 25, 2][usize::from(values[2] & 7)],
                    lines,
                });
            }
            0x2e => (self.scrolling, self.raised) = (false, 0),
            0x2f if self.scroll.is_some() => {
                self.scrolling = true;
                self.due = cycle + self.interval();
            }
            0xa3 => {
                let first = usize::from(value & 0x3f);
                self.area = [first, usize::from(values[1] & 0x7f).min(LINES - first)];
            }
            _ => (),
        }
    }

    fn move_to(&mut self, column: usize) {
        (self.column.at, self.left) = (column, column);
    }

    /// Cycles between two steps of the scroll. Only one speed of the oscillator is in the datasheet.
    fn interval(&self) -> u64 {
        let frames = self.scroll.map_or(1, |scroll| scroll.frames);
        let oscillator = 370_000. * (0.5 + f64::from(self.clock >> 4) / 16.);
        let row = f64::from(self.precharge & 0xf) + f64::from(self.precharge >> 4) + 50.;
        let frame = f64::from((self.clock & 0xf) + 1) * row * self.lines as f64 / oscillator;
        (f64::from(frames) * frame * self.hz as f64) as u64
    }

    /// Scroll until this moment.
    fn advance(&mut self, cycle: u64) {
        while self.scrolling
            && self.due <= cycle
            && let Some(Scroll { up, pages: [first, last], lines, .. }) = self.scroll
        {
            for page in first..=last {
                if up {
                    self.memory[page].rotate_right(1);
                    self.written[page] = self.written[page].rotate_left(1);
                } else {
                    self.memory[page].rotate_left(1);
                    self.written[page] = self.written[page].rotate_right(1);
                }
            }
            self.raised = (self.raised + lines) % self.area[1].max(1);
            self.due += self.interval();
        }
    }

    /// The line of the memory that a line of the glass shows.
    fn source(&self, line: usize) -> Option<usize> {
        // The glass has its lines on both sides in turns, with the first output of the chip at the bottom.
        let output = LINES - 1 - line;
        let mut pad = output / 2 + 32 * (output & 1);
        if self.pins & 0x20 != 0 {
            pad ^= 32;
        }
        let common = if self.pins & 0x10 != 0 { 2 * (pad & 31) + pad / 32 } else { pad };
        let place = if self.upward { self.lines + LINES - 1 - common } else { common };
        let row = (place + self.offset) % LINES;
        if row >= self.lines {
            return None;
        }
        let row = (row + self.start) % LINES;
        let [first, count] = self.area;
        let moves = (first..first + count).contains(&row);
        Some(if moves { first + (row - first + self.raised) % count } else { row })
    }

    fn shown(&self, silence: Silence) -> Picture {
        let lit = self.on && self.pump;
        let rows = std::array::from_fn(|line| {
            let Some(row) = self.source(line).filter(|_| lit) else { return 0 };
            if self.all_on {
                return u128::MAX;
            }
            // The last segment is on the left.
            let dots = self.memory[row / 8].iter().rev();
            let dots = dots.fold(0, |dots, byte| dots << 1 | u128::from(byte >> (row % 8) & 1));
            if self.inverse { !dots } else { dots }
        });
        Picture {
            rows: Box::new(rows),
            brightness: (f32::from(self.contrast) + 1.) / 256.,
            state: self.state(silence),
        }
    }

    fn state(&self, silence: Silence) -> State {
        let unwritten = || (0..LINES).filter_map(|line| self.source(line)).any(|row| self.written[row / 8] != !0);
        match () {
            () if !self.commanded => State::Silent(silence),
            () if !self.on && self.woken => State::Off,
            () if !self.on => State::Asleep,
            () if !self.pump => State::NoPump,
            () if self.lines < LINES => State::Rows(self.lines as u8),
            () if self.pins & 0x30 != 0x10 => State::Mixed,
            () if self.all_on => State::AllOn,
            () if unwritten() => State::Noise,
            () => State::On,
        }
    }
}

impl Chip for Oled {
    /// The last two are what many boards print.
    fn usual(&self, address: u8) -> bool {
        matches!(address, 0x3c | 0x3d | 0x78 | 0x7a)
    }

    fn begin(&mut self) {
        self.next = Next::Control;
    }

    fn write(&mut self, cycle: u64, byte: u8) {
        self.advance(cycle);
        let data = match self.next {
            Next::Control => {
                let data = byte & 0x40 != 0;
                self.next = if byte & 0x80 != 0 { Next::One { data } } else { Next::Rest { data } };
                return;
            }
            Next::One { data } => {
                self.next = Next::Control;
                data
            }
            Next::Rest { data } => data,
        };
        if data {
            self.store(byte);
            return;
        }
        self.commanded = true;
        self.command.push(byte);
        if self.command.len() > arguments(self.command[0]) {
            let command = std::mem::take(&mut self.command);
            self.run(cycle, command[0], &command[1..]);
        }
    }

    /// Its status, which only tells whether it is off.
    fn read(&self, _cycle: u64) -> u8 {
        u8::from(!self.on) << 6
    }

    fn picture(&mut self, cycle: u64, silence: Silence) -> display::Picture {
        self.advance(cycle);
        display::Picture::Oled(self.shown(silence))
    }
}

#[cfg(test)]
mod tests;
