//! LCD displays with two lines of 16 characters and an I2C adapter on their back: a PCF8574 whose outputs
//! are the inputs of an HD44780. Written from the datasheets of both chips. The contrast is set right.

use super::{
    display,
    i2c::{Chip, Silence},
};
use font::{KANA, LETTERS};

mod font;

pub const COLUMNS: usize = 16;
pub const LINES: usize = 2;
/// Every dot of a line of a character.
const FULL: u8 = 0x1f;

/// What the outputs of the adapter are connected to. The upper four carry the data.
const DATA: u8 = 1;
const READ: u8 = 1 << 1;
const ENABLE: u8 = 1 << 2;
const LIGHT: u8 = 1 << 3;

/// How long the controller takes at its usual 270 kHz, in microseconds.
const COMMAND: u64 = 37;
const CLEAR: u64 = 1520;
/// A blinking character changes after 409.6 ms at 250 kHz.
const BLINK: u64 = 379_259;

/// What a display shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Eight lines of dots for each character. The lowest five bits are the dots, with the left one highest.
    pub characters: Box<[[[u8; 8]; COLUMNS]; LINES]>,
    /// The first line has a box behind every character. With one line, the controller drives it for twice
    /// as long, so that dots that are off get half dark.
    pub boxes: bool,
    pub light: bool,
    pub state: State,
}

impl Picture {
    /// The lines as text. Characters that are no letter, such as custom ones, become a question mark.
    pub fn lines(&self) -> [String; LINES] {
        let letter = |dots: &[u8; 8]| {
            let found = LETTERS.iter().position(|letter| letter.to_be_bytes() == *dots);
            found.map_or('?', |code| char::from(code as u8 + b' '))
        };
        std::array::from_fn(|line| {
            let line: String = self.characters[line].iter().map(letter).collect();
            line.trim_end().into()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Silent(Silence),
    /// Nothing set it up for an adapter with four data lines.
    Waiting,
    /// It got a text before that.
    Skipped,
    Off,
    /// A text went to the memory of the custom characters.
    Astray,
    /// It ignored what came while it was busy.
    Rushed,
    OneLine,
    /// The sketch never turned the backlight on.
    Unlit,
    /// It turned the backlight off.
    Dark,
    On,
}

impl State {
    pub fn text(&self) -> String {
        match self {
            Self::Silent(why) => return why.text(),
            Self::Waiting => "Not set up yet. Call init() or begin()",
            Self::Skipped => "Got a text before its setup. Call init() or begin() first",
            Self::Off => "Off",
            Self::Astray => "The text went to the custom characters. Call setCursor() after createChar()",
            Self::Rushed => "Missed commands while it was busy. Wait 2 ms after clearing it",
            Self::OneLine => "Set up for one line. Use 16 columns and 2 lines",
            Self::Unlit => "On without its backlight. Call backlight()",
            Self::Dark => "On, backlight off",
            Self::On => "On",
        }
        .into()
    }

    /// Whether this is what a sketch usually wants. `None` if there is nothing to say.
    pub fn good(&self) -> Option<bool> {
        match self {
            Self::Silent(why) => why.good(),
            Self::Waiting | Self::Off | Self::Dark => None,
            Self::On => Some(true),
            _ => Some(false),
        }
    }
}

pub(super) struct Lcd {
    /// Cycles of the board per second.
    hz: u64,
    /// The outputs of the adapter, which start high.
    pins: u8,
    written: bool,
    /// The sketch turned the backlight on.
    lit: bool,

    /// The controller expects eight data lines.
    wide: bool,
    /// The first half of a byte that comes in two.
    half: Option<u8>,
    /// Until when it ignores commands.
    busy: u64,
    skipped: bool,
    rushed: bool,

    two_lines: bool,
    woken: bool,
    on: bool,
    cursor: bool,
    blink: bool,
    /// The way of the cursor after each character.
    forward: bool,
    /// The picture moves instead, so that the cursor seems to stand still.
    follows: bool,

    /// Character codes. The second line starts at 0x40.
    memory: [u8; 128],
    /// Eight lines for each custom character.
    custom: [u8; 64],
    /// Where the next byte goes in one of them.
    address: u8,
    customizes: bool,
    astray: bool,
    /// How many characters the picture is moved to the left.
    shift: u8,
}

impl Lcd {
    pub fn new(hz: u64) -> Self {
        Self {
            hz,
            pins: 0xff,
            written: false,
            lit: false,
            wide: true,
            half: None,
            busy: 0,
            skipped: false,
            rushed: false,
            two_lines: false,
            woken: false,
            on: false,
            cursor: false,
            blink: false,
            forward: true,
            follows: false,
            memory: [b' '; 128],
            custom: [0; 64],
            address: 0,
            customizes: false,
            astray: false,
            shift: 0,
        }
    }

    fn cycles(&self, microseconds: u64) -> u64 {
        self.hz * microseconds / 1_000_000
    }

    /// The adapter had these outputs when ENABLE went low, and the controller takes them.
    fn take(&mut self, cycle: u64, pins: u8) {
        let data = pins & DATA != 0;
        let high = pins & 0xf0;
        let byte = match self.half.take() {
            // The lower data lines are open, and the controller pulls them up.
            None if self.wide => high | 0x0f,
            Some(first) => first | high >> 4,
            None => {
                self.half = Some(high);
                return;
            }
        };
        if pins & READ != 0 {
            if data {
                self.step(self.forward);
            }
            return;
        }
        if cycle < self.busy {
            self.rushed = true;
            return;
        }
        self.busy = cycle + self.cycles(COMMAND);
        if data {
            self.store(byte);
        } else {
            self.run(cycle, byte);
        }
    }

    fn store(&mut self, byte: u8) {
        self.skipped |= self.wide;
        if self.customizes {
            self.custom[usize::from(self.address)] = byte & FULL;
            // The dots of a character need only five bits.
            self.astray |= matches!(byte, b' '..=b'~');
        } else {
            self.memory[usize::from(self.address)] = byte;
            if self.follows {
                self.slide(!self.forward);
            }
        }
        self.step(self.forward);
    }

    fn run(&mut self, cycle: u64, command: u8) {
        let bit = |n: u8| command >> n & 1 != 0;
        match command {
            0x80.. => self.go(command & 0x7f),
            0x40.. => (self.address, self.customizes) = (command & 0x3f, true),
            0x20.. => (self.wide, self.two_lines) = (bit(4), bit(3)),
            0x10.. if bit(3) => self.slide(bit(2)),
            0x10.. => self.step(bit(2)),
            0x08.. => {
                (self.on, self.cursor, self.blink) = (bit(2), bit(1), bit(0));
                self.woken |= self.on;
            }
            0x04.. => (self.forward, self.follows) = (bit(1), bit(0)),
            0 => (),
            _ => {
                if command == 1 {
                    self.memory.fill(b' ');
                    self.forward = true;
                }
                self.go(0);
                self.shift = 0;
                self.busy = cycle + self.cycles(CLEAR);
            }
        }
    }

    fn go(&mut self, address: u8) {
        (self.address, self.customizes, self.astray) = (address, false, false);
    }

    fn step(&mut self, forward: bool) {
        self.address = match (self.address, forward) {
            (n, _) if self.customizes => n.wrapping_add(if forward { 1 } else { 63 }) & 0x3f,
            (0x27, true) if self.two_lines => 0x40,
            (0x67, true) if self.two_lines => 0,
            (0x40, false) if self.two_lines => 0x27,
            (0, false) if self.two_lines => 0x67,
            (0x4f, true) if !self.two_lines => 0,
            (0, false) => 0x4f,
            (n, true) => (n + 1) & 0x7f,
            (n, false) => n - 1,
        };
    }

    fn slide(&mut self, right: bool) {
        self.shift = (self.shift + if right { 79 } else { 1 }) % 80;
    }

    /// The dots of a character of the display.
    fn character(&self, line: usize, column: usize, blinks: bool) -> [u8; 8] {
        if !self.on || line > 0 && !self.two_lines {
            return [0; 8];
        }
        let length = if self.two_lines { 40 } else { 80 };
        let address = 0x40 * line + (column + usize::from(self.shift)) % length;
        let code = usize::from(self.memory[address]);
        let mut dots = match code {
            0..0x10 => std::array::from_fn(|y| self.custom[code % 8 * 8 + y]),
            0x20..0x80 => LETTERS[code - 0x20].to_be_bytes(),
            0xa0.. => KANA[code - 0xa0].to_be_bytes(),
            _ => [0; 8],
        };
        if address == usize::from(self.address) {
            if self.cursor {
                dots[7] = FULL;
            }
            if self.blink && blinks {
                dots = [FULL; 8];
            }
        }
        dots
    }

    fn state(&self, silence: Silence) -> State {
        match () {
            () if !self.written => State::Silent(silence),
            () if self.skipped => State::Skipped,
            () if self.wide || !self.woken => State::Waiting,
            () if !self.on => State::Off,
            () if self.astray => State::Astray,
            () if self.rushed => State::Rushed,
            () if !self.two_lines => State::OneLine,
            () if self.pins & LIGHT != 0 => State::On,
            () if self.lit => State::Dark,
            () => State::Unlit,
        }
    }
}

impl Chip for Lcd {
    /// An adapter could also have the two of an OLED, but hardly any does.
    fn usual(&self, address: u8) -> bool {
        matches!(address, 0x20..=0x27 | 0x38..=0x3b | 0x3e | 0x3f)
    }

    fn write(&mut self, cycle: u64, byte: u8) {
        let before = std::mem::replace(&mut self.pins, byte);
        self.written = true;
        self.lit |= byte & LIGHT != 0;
        if before & !byte & ENABLE != 0 {
            self.take(cycle, before);
        }
    }

    /// The levels of the pins of the adapter. It pulls them up weakly, so that others can pull them down.
    fn read(&self, cycle: u64) -> u8 {
        // The transistor of the backlight does so.
        let mut pins = self.pins & !LIGHT;
        if pins & READ != 0 && pins & ENABLE != 0 {
            let byte = match (pins & DATA != 0, self.customizes) {
                (false, _) => u8::from(cycle < self.busy) << 7 | self.address,
                (true, true) => self.custom[usize::from(self.address)],
                (true, false) => self.memory[usize::from(self.address)],
            };
            pins &= 0x0f | if self.half.is_some() { byte << 4 } else { byte };
        }
        pins
    }

    fn picture(&mut self, cycle: u64, silence: Silence) -> display::Picture {
        let blinks = cycle / self.cycles(BLINK).max(1) % 2 == 1;
        let characters =
            std::array::from_fn(|line| std::array::from_fn(|column| self.character(line, column, blinks)));
        display::Picture::Lcd(Picture {
            characters: Box::new(characters),
            boxes: !self.two_lines,
            light: self.pins & LIGHT != 0,
            state: self.state(silence),
        })
    }
}

#[cfg(test)]
mod tests;
