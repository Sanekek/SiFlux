//! Fixed profiles for Arduino AVR 1.8.8, ESP32 3.3.12 and ESP8266 3.1.2, and the boards that the user added.
//! Only the ID and settings that a board has cross the build request boundary.
pub mod added;
mod settings;
#[cfg(test)]
mod tests;
use settings::Settings;
pub use settings::{Choice, Setting};

/// Boards that share an Arduino core. Where families differ, use `match` without a catch-all. Then the
/// compiler lists the places that a new family needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Avr,
    Esp32,
    Esp8266,
    /// From a list that the user chose. SiFlux builds for them, and uploads to some.
    Added,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Avr => "Arduino AVR",
            Self::Esp32 => "ESP32",
            Self::Esp8266 => "ESP8266",
            Self::Added => "Added",
        }
    }

    /// What stands before the number of a digital pin.
    pub fn pin_prefix(self) -> &'static str {
        match self {
            Self::Avr | Self::Added => "D",
            Self::Esp32 | Self::Esp8266 => "GPIO",
        }
    }
}

/// Which chip pins the Arduino numbers of an AVR board mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Standard,
    Eight,
    Mega,
    Leonardo,
    Micro,
}

/// What an ESP8266 is soldered to. It gives the pins their names, and some of them a resistor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Carrier {
    NodeMcu,
    D1Mini,
    /// A module such as an ESP-12, without anything else.
    Bare,
}

/// What an ESP32 chip is soldered to. Small boards lead only some of its pins outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Header {
    /// Every pin counts. Boards with a module differ too much to say more.
    All,
    C3SuperMini,
    C6SuperMini,
    XiaoC3,
    XiaoC6,
    XiaoS3,
    NanoEsp32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pins {
    Avr(Layout),
    /// With the chip ID of its programs.
    Esp32(u16, Header),
    Esp8266(Carrier),
    /// SiFlux does not know the pins of these.
    Added(&'static added::Added),
}

/// One that SiFlux can build for, with the settings of the one that the user has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Board {
    pub id: &'static str,
    pub name: &'static str,
    pub processor: &'static str,
    /// What Arduino CLI calls it without settings.
    arduino: &'static str,
    /// Room for a program without settings.
    flash: u64,
    pub(crate) pins: Pins,
    settings: Settings,
}

impl Board {
    pub fn base_fqbn(self) -> &'static str {
        self.arduino
    }

    pub fn base_ram_limit(self) -> u64 {
        match self.pins {
            Pins::Avr(Layout::Mega) => 8192,
            Pins::Avr(Layout::Leonardo | Layout::Micro) => 2560,
            Pins::Avr(_) => {
                if self.id.contains("168") {
                    1024
                } else {
                    2048
                }
            }
            Pins::Esp8266(_) => 81920,
            Pins::Esp32(..) => 327680,
            Pins::Added(_) => 0,
        }
    }

    pub fn family(self) -> Family {
        match self.pins {
            Pins::Avr(_) => Family::Avr,
            Pins::Esp32(..) => Family::Esp32,
            Pins::Esp8266(_) => Family::Esp8266,
            Pins::Added(_) => Family::Added,
        }
    }

    /// What Arduino libraries call it when they list the boards they work with.
    pub fn architecture(self) -> &'static str {
        match self.pins {
            Pins::Avr(_) => "avr",
            Pins::Esp32(..) => "esp32",
            Pins::Esp8266(_) => "esp8266",
            Pins::Added(added) => added.architecture,
        }
    }

    /// Where an added board comes from. None for others, and while its files are not installed.
    pub fn platform(self) -> Option<&'static added::Platform> {
        match self.pins {
            Pins::Added(added) => added.platform,
            Pins::Avr(_) | Pins::Esp32(..) | Pins::Esp8266(_) => None,
        }
    }

    /// Whether SiFlux itself can put a program on it. Others that the user added only get their program as a file.
    pub fn uploads(self) -> bool {
        match self.family() {
            Family::Avr | Family::Esp32 | Family::Esp8266 => true,
            Family::Added => added::upload_spec(self).is_some(),
        }
    }

    /// Whether the USB of the chip is the only one that the board has. Its Serial always goes there.
    pub fn only_native_usb(self) -> bool {
        matches!(self.pins, Pins::Esp32(_, header) if header != Header::All)
    }

    /// The name and the processor, which tells boards with the same name apart.
    pub fn label(self) -> String {
        format!("{} {}", self.name, self.processor).trim_end().into()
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
    arduino: &'static str,
    flash: u64,
    pins: Pins,
) -> Board {
    Board { id, name, processor, arduino, flash, pins, settings: Settings::STANDARD }
}

pub(crate) const UNO: Board =
    profile("uno", "Arduino Uno", "", "arduino:avr:uno", 32256, Pins::Avr(Layout::Standard));

/// The boards that SiFlux knows by itself.
pub fn fixed() -> impl Iterator<Item = Board> {
    BOARDS.iter().copied()
}

/// Every board, those that the user added last.
pub fn all() -> impl Iterator<Item = Board> {
    fixed().chain(added::boards().iter().copied())
}

pub fn find(id: &str) -> Option<Board> {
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

    profile("esp32", "ESP32 Dev Module", "", "esp32:esp32:esp32", 1310720, Pins::Esp32(0, Header::All)),
    profile("esp32s3", "ESP32-S3 Dev Module", "", "esp32:esp32:esp32s3", 1310720, Pins::Esp32(9, Header::All)),
    profile("esp32c3", "ESP32-C3 Dev Module", "", "esp32:esp32:esp32c3", 1310720, Pins::Esp32(5, Header::All)),
    profile("esp32c6", "ESP32-C6 Dev Module", "", "esp32:esp32:esp32c6", 1310720, Pins::Esp32(13, Header::All)),
    profile("esp32s2", "ESP32-S2 Dev Module", "", "esp32:esp32:esp32s2", 1310720, Pins::Esp32(2, Header::All)),
    profile("esp32cam", "AI Thinker ESP32-CAM", "", "esp32:esp32:esp32cam", 3145728, Pins::Esp32(0, Header::All)),
    profile("nodemcu-32s", "NodeMCU-32S", "", "esp32:esp32:nodemcu-32s", 1310720, Pins::Esp32(0, Header::All)),
    profile("esp32doit-devkit-v1", "DOIT ESP32 DEVKIT V1", "", "esp32:esp32:esp32doit-devkit-v1", 1310720, Pins::Esp32(0, Header::All)),
    profile("lolin32", "WEMOS LOLIN32", "", "esp32:esp32:lolin32", 1310720, Pins::Esp32(0, Header::All)),

    // These only have the USB of the chip. Like the modules above, they use its serial port and not TinyUSB,
    // whose port disappears with every restart.
    profile("c3-supermini", "ESP32-C3 SuperMini", "", "esp32:esp32:makergo_c3_supermini", 1310720, Pins::Esp32(5, Header::C3SuperMini)),
    profile("c6-supermini", "ESP32-C6 SuperMini", "", "esp32:esp32:makergo_c6_supermini:CDCOnBoot=cdc", 1310720, Pins::Esp32(13, Header::C6SuperMini)),
    profile("xiao-c3", "Seeed XIAO ESP32-C3", "", "esp32:esp32:XIAO_ESP32C3", 1310720, Pins::Esp32(5, Header::XiaoC3)),
    profile("xiao-c6", "Seeed XIAO ESP32-C6", "", "esp32:esp32:XIAO_ESP32C6", 1310720, Pins::Esp32(13, Header::XiaoC6)),
    profile("xiao-s3", "Seeed XIAO ESP32-S3", "", "esp32:esp32:XIAO_ESP32S3:USBMode=hwcdc", 3342336, Pins::Esp32(9, Header::XiaoS3)),
    profile("nano-esp32", "Arduino Nano ESP32", "", "esp32:esp32:nano_nora:USBMode=hwcdc", 3145728, Pins::Esp32(9, Header::NanoEsp32)),

    // The flash limits come from the linker scripts for 4 MB with 2 MB of files, and 1 MB with 64 KB of files.
    profile("nodemcu", "NodeMCU 1.0", "", "esp8266:esp8266:nodemcuv2", 1044464, Pins::Esp8266(Carrier::NodeMcu)),
    profile("d1-mini", "LOLIN (WEMOS) D1 mini", "", "esp8266:esp8266:d1_mini", 1044464, Pins::Esp8266(Carrier::D1Mini)),
    profile("esp8266", "Generic ESP8266 Module", "", "esp8266:esp8266:generic", 958448, Pins::Esp8266(Carrier::Bare)),
];
