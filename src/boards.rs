//! Fixed Arduino AVR 1.8.8 and ESP32 3.3.12 profiles. Only the short ID crosses the build request boundary.
use serde::{Deserialize, Serialize};

/// Boards that share a compiler, an uploader and a simulator. Where families differ, use `match` without a
/// catch-all. Then the compiler lists every place that a new family needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Avr,
    Esp32,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Avr => "Arduino AVR",
            Self::Esp32 => "ESP32",
        }
    }

    /// What Arduino libraries call it when they list the boards they work with.
    pub fn architecture(self) -> &'static str {
        match self {
            Self::Avr => "avr",
            Self::Esp32 => "esp32",
        }
    }

    /// What stands before the number of a digital pin.
    pub fn pin_prefix(self) -> &'static str {
        match self {
            Self::Avr => "D",
            Self::Esp32 => "GPIO",
        }
    }
}

/// Which chip pins the Arduino numbers of an AVR board mean.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Layout {
    Standard,
    Eight,
    Mega,
    Leonardo,
    Micro,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pins {
    Avr(Layout),
    Esp32(u16), // Application image chip ID
}

#[derive(Clone, Copy, PartialEq, Serialize)]
pub(crate) struct Board {
    pub id: &'static str,
    pub name: &'static str,
    pub processor: &'static str,
    #[serde(skip)]
    pub fqbn: &'static str,
    #[serde(skip)]
    pub flash_limit: u64,
    #[serde(skip)]
    pub pins: Pins,
}

impl Board {
    pub fn family(self) -> Family {
        match self.pins {
            Pins::Avr(_) => Family::Avr,
            Pins::Esp32(_) => Family::Esp32,
        }
    }
}

impl<'de> Deserialize<'de> for Board {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let id = String::deserialize(input)?;
        find(&id).ok_or_else(|| serde::de::Error::custom("Unknown board or processor"))
    }
}

impl Default for Board {
    fn default() -> Self {
        UNO
    }
}

const fn profile(
    id: &'static str,
    name: &'static str,
    processor: &'static str,
    fqbn: &'static str,
    flash_limit: u64,
    pins: Pins,
) -> Board {
    Board { id, name, processor, fqbn, flash_limit, pins }
}

pub(crate) const UNO: Board =
    profile("uno", "Arduino Uno", "", "arduino:avr:uno", 32256, Pins::Avr(Layout::Standard));

/// Every board. The list below is only read here, so boards can later come from other places too.
pub(crate) fn all() -> impl Iterator<Item = Board> {
    BOARDS.iter().copied()
}

pub(crate) fn find(id: &str) -> Option<Board> {
    all().find(|board| board.id == id)
}

// The first profile with a name is the default when selecting that board.
#[rustfmt::skip]
const BOARDS: &[Board] = &[
    UNO,
    profile("nano", "Arduino Nano", "ATmega328P", "arduino:avr:nano:cpu=atmega328", 30720, Pins::Avr(Layout::Eight)),
    profile("nano-old", "Arduino Nano", "ATmega328P (Old Bootloader)", "arduino:avr:nano:cpu=atmega328old", 30720, Pins::Avr(Layout::Eight)),
    profile("nano168", "Arduino Nano", "ATmega168", "arduino:avr:nano:cpu=atmega168", 14336, Pins::Avr(Layout::Eight)),
    profile("mega2560", "Arduino Mega", "ATmega2560", "arduino:avr:mega:cpu=atmega2560", 253952, Pins::Avr(Layout::Mega)),
    profile("mega1280", "Arduino Mega", "ATmega1280", "arduino:avr:mega:cpu=atmega1280", 126976, Pins::Avr(Layout::Mega)),
    profile("leonardo", "Arduino Leonardo", "", "arduino:avr:leonardo", 28672, Pins::Avr(Layout::Leonardo)),
    profile("micro", "Arduino Micro", "", "arduino:avr:micro", 28672, Pins::Avr(Layout::Micro)),
    profile("pro", "Pro / Pro Mini", "ATmega328P (5 V, 16 MHz)", "arduino:avr:pro:cpu=16MHzatmega328", 30720, Pins::Avr(Layout::Eight)),
    profile("pro328-8", "Pro / Pro Mini", "ATmega328P (3.3 V, 8 MHz)", "arduino:avr:pro:cpu=8MHzatmega328", 30720, Pins::Avr(Layout::Eight)),
    profile("pro168", "Pro / Pro Mini", "ATmega168 (5 V, 16 MHz)", "arduino:avr:pro:cpu=16MHzatmega168", 14336, Pins::Avr(Layout::Eight)),
    profile("pro168-8", "Pro / Pro Mini", "ATmega168 (3.3 V, 8 MHz)", "arduino:avr:pro:cpu=8MHzatmega168", 14336, Pins::Avr(Layout::Eight)),
    profile("mini", "Arduino Mini", "ATmega328P", "arduino:avr:mini:cpu=atmega328", 28672, Pins::Avr(Layout::Eight)),
    profile("mini168", "Arduino Mini", "ATmega168", "arduino:avr:mini:cpu=atmega168", 14336, Pins::Avr(Layout::Eight)),
    profile("diecimila", "Duemilanove / Diecimila", "ATmega328P", "arduino:avr:diecimila:cpu=atmega328", 30720, Pins::Avr(Layout::Standard)),
    profile("diecimila168", "Duemilanove / Diecimila", "ATmega168", "arduino:avr:diecimila:cpu=atmega168", 14336, Pins::Avr(Layout::Standard)),
    profile("lilypad", "LilyPad Arduino", "ATmega328P", "arduino:avr:lilypad:cpu=atmega328", 30720, Pins::Avr(Layout::Standard)),
    profile("lilypad168", "LilyPad Arduino", "ATmega168", "arduino:avr:lilypad:cpu=atmega168", 14336, Pins::Avr(Layout::Standard)),
    profile("fio", "Arduino Fio", "", "arduino:avr:fio", 30720, Pins::Avr(Layout::Eight)),

    profile("esp32", "ESP32 Dev Module", "", "esp32:esp32:esp32", 1310720, Pins::Esp32(0)),
    profile("esp32s3", "ESP32-S3 Dev Module", "", "esp32:esp32:esp32s3", 1310720, Pins::Esp32(9)),
    profile("esp32c3", "ESP32-C3 Dev Module", "", "esp32:esp32:esp32c3", 1310720, Pins::Esp32(5)),
    profile("esp32c6", "ESP32-C6 Dev Module", "", "esp32:esp32:esp32c6", 1310720, Pins::Esp32(13)),
    profile("esp32s2", "ESP32-S2 Dev Module", "", "esp32:esp32:esp32s2", 1310720, Pins::Esp32(2)),
    profile("esp32cam", "AI Thinker ESP32-CAM", "", "esp32:esp32:esp32cam", 3145728, Pins::Esp32(0)),
    profile("nodemcu-32s", "NodeMCU-32S", "", "esp32:esp32:nodemcu-32s", 1310720, Pins::Esp32(0)),
    profile("esp32doit-devkit-v1", "DOIT ESP32 DEVKIT V1", "", "esp32:esp32:esp32doit-devkit-v1", 1310720, Pins::Esp32(0)),
    profile("lolin32", "WEMOS LOLIN32", "", "esp32:esp32:lolin32", 1310720, Pins::Esp32(0)),
];
