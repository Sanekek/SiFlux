//! Displays on the I2C bus. The controller of the chip sends on fixed pins, and the check of the wiring
//! already made sure that every display is there.

use super::display::Picture;
use siflux_avr::I2c;

/// Why a display got no commands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Silence {
    #[default]
    Unused,
    /// The sketch switches the pins itself instead of using the controller.
    Software,
    /// It asked for a display at another address.
    Elsewhere { asked: u8, own: u8 },
    /// It only looked whether there is a display at this address.
    Found(u8),
}

impl Silence {
    pub fn text(self) -> String {
        match self {
            Self::Unused => "No data yet".into(),
            Self::Software => "The sketch switches SDA and SCL itself. Use the Wire library".into(),
            Self::Elsewhere { asked, own } if asked == own << 1 => {
                format!("The sketch calls {asked:#04X}. Arduino needs it without the last bit: {own:#04X}")
            }
            Self::Elsewhere { asked, own } => format!("The sketch calls {asked:#04X}, this display is {own:#04X}"),
            Self::Found(own) => format!("Answers at {own:#04X}, no commands yet"),
        }
        .replace("0X", "0x")
    }

    pub fn good(self) -> Option<bool> {
        match self {
            Self::Unused | Self::Found(_) => None,
            Self::Software | Self::Elsewhere { .. } => Some(false),
        }
    }
}

/// What answers at an address.
pub(super) trait Chip {
    /// Whether a sketch that calls this address probably means such a display.
    fn usual(&self, address: u8) -> bool;
    /// The controller called its address.
    fn begin(&mut self) {}
    fn write(&mut self, cycle: u64, byte: u8);
    fn read(&self, cycle: u64) -> u8;
    /// What the display shows at this moment, and why it got no commands if that is so.
    fn picture(&mut self, cycle: u64, silence: Silence) -> Picture;
}

struct Part {
    id: String,
    address: u8,
    clock: u8,
    /// The controller talks to it now.
    selected: bool,
    called: bool,
    /// The last address that nobody answered, if possible one that such a display can have.
    missed: Option<u8>,
    /// How often the sketch pulled the clock down itself.
    pulls: u8,
    pulled: bool,
    chip: Box<dyn Chip>,
}

/// Bits that a sketch sends for an address and its acknowledgement.
const BYTE: u8 = 9;

#[derive(Default)]
pub(super) struct Bus(Vec<Part>);

impl Bus {
    pub fn add(&mut self, id: String, address: u8, clock: u8, chip: Box<dyn Chip>) {
        self.0.push(Part {
            id,
            address,
            clock,
            selected: false,
            called: false,
            missed: None,
            pulls: 0,
            pulled: false,
            chip,
        });
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The sketch now holds these pins low.
    pub fn follow(&mut self, low: u128) {
        for part in &mut self.0 {
            let pulled = low >> part.clock & 1 != 0;
            if pulled && !part.pulled {
                part.pulls = part.pulls.saturating_add(1);
            }
            part.pulled = pulled;
        }
    }

    /// The controller of the chip did something. The answer is a byte to read, or any value to
    /// acknowledge.
    pub fn act(&mut self, cycle: u64, action: I2c) -> Option<u8> {
        if let I2c::Address(address, _) = action {
            for part in &mut self.0 {
                part.selected = part.address == address;
                if part.selected {
                    part.called = true;
                    part.chip.begin();
                }
            }
            if !self.0.iter().any(|part| part.selected) {
                for part in &mut self.0 {
                    if part.chip.usual(address) || !part.missed.is_some_and(|last| part.chip.usual(last)) {
                        part.missed = Some(address);
                    }
                }
            }
        }
        let mut selected = self.0.iter_mut().filter(|part| part.selected).peekable();
        selected.peek()?;
        match action {
            I2c::Address(..) => Some(0),
            I2c::Write(byte) => {
                selected.for_each(|part| part.chip.write(cycle, byte));
                Some(0)
            }
            // Whoever sends a zero wins.
            I2c::Read(_) => Some(selected.fold(0xff, |all, part| all & part.chip.read(cycle))),
            I2c::Start | I2c::Stop => {
                selected.for_each(|part| part.selected = false);
                None
            }
        }
    }

    /// What the displays show at this moment.
    pub fn pictures(&mut self, cycle: u64) -> impl Iterator<Item = (String, Picture)> {
        self.0.iter_mut().map(move |part| {
            let silence = match part.missed {
                _ if part.called => Silence::Found(part.address),
                Some(asked) => Silence::Elsewhere { asked, own: part.address },
                None if part.pulls >= BYTE => Silence::Software,
                None => Silence::Unused,
            };
            (part.id.clone(), part.chip.picture(cycle, silence))
        })
    }
}

#[cfg(test)]
mod tests;
