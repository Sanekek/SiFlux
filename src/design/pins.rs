//! Board pins as the wiring editor names them, and what each ESP pin can do.
use super::*;
use crate::boards::{self, Board, Carrier, Family, Header, Layout, Pins};

pub(super) const UNO: &str = "Uno Rev3";
pub(super) const BOARD: &[&str] = &[
    "5V", "D2", "GND", "D13", "3V3", "D0", "D1", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10", "D11", "D12",
    "A0", "A1", "A2", "A3", "A4", "A5",
];
// Keep the stable "uno" endpoint ID in existing nets. The board part
// carries the exact profile, including processor and clock variants.
pub fn wiring_kind(id: &str) -> Option<String> {
    let tag = tag(boards::find(id)?.family())?;
    Some(if id == "uno" { UNO.into() } else { format!("{tag} {id}") })
}

/// What stands before the board ID in a circuit file. None if there is no wiring for these boards.
const fn tag(family: Family) -> Option<&'static str> {
    match family {
        Family::Avr => Some("AVR"),
        Family::Esp32 | Family::Esp8266 => Some("ESP"),
        Family::Added => None,
    }
}

pub fn wiring_board(kind: &str) -> Option<&str> {
    if kind == UNO {
        return Some("uno");
    }
    let (start, id) = kind.split_once(' ')?;
    (id != "uno" && Some(start) == tag(boards::find(id)?.family())).then_some(id)
}

/// The family of a board in a circuit.
pub fn wiring_family(kind: &str) -> Option<Family> {
    boards::find(wiring_board(kind)?).map(Board::family)
}

pub(crate) fn gpio_count(id: &str) -> Option<u8> {
    match boards::find(id)?.pins {
        Pins::Avr(Layout::Mega) => Some(70),
        Pins::Avr(Layout::Leonardo | Layout::Micro) => Some(24),
        Pins::Avr(Layout::Standard | Layout::Eight) => Some(20),
        Pins::Esp32(..) | Pins::Esp8266(_) | Pins::Added(_) => None,
    }
}

const ESP8266_GPIO: u64 = 0b1_1111_0000_0011_1111;

/// Whether the flash memory of an ESP8266 needs a pin such as `GPIO6`. A sketch that uses it crashes.
pub fn flash_pin(kind: &str, label: &str) -> bool {
    let gpio = label.strip_prefix("GPIO").and_then(|n| n.parse::<u8>().ok());
    carrier(kind).is_some() && gpio.is_some_and(|n| (6..=11).contains(&n))
}

fn carrier(kind: &str) -> Option<Carrier> {
    match boards::find(wiring_board(kind)?)?.pins {
        Pins::Esp8266(carrier) => Some(carrier),
        Pins::Avr(_) | Pins::Esp32(..) | Pins::Added(_) => None,
    }
}

/// What NodeMCU and D1 mini print beside their pins, and the GPIO of each. Sketches have these names
/// too, from the variants of Arduino-ESP8266 3.1.2. Only there NodeMCU has D9 and D10, not RX and TX.
#[rustfmt::skip]
const PRINTED: Names = &[
    ("D0", 16), ("D1", 5), ("D2", 4), ("D3", 0), ("D4", 2), ("D5", 14), ("D6", 12), ("D7", 13), ("D8", 15),
    ("RX", 3), ("TX", 1),
];

/// Names of pins and the GPIO of each.
type Names = &'static [(&'static str, u8)];

/// What an ESP32 board without a module leads outside, from the variants of Arduino-ESP32 3.3.12.
struct Edge {
    /// Every pin at the edge.
    gpios: &'static [u8],
    /// What the board prints instead of the GPIO.
    printed: Names,
    /// More names that only sketches have.
    more: Names,
}

impl Header {
    #[rustfmt::skip]
    fn edge(self) -> Option<&'static Edge> {
        Some(match self {
            Self::All => return None,
            Self::C3SuperMini => &Edge {
                gpios: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 20, 21],
                printed: &[],
                more: &[
                    ("A0", 0), ("A1", 1), ("A2", 2), ("A3", 3), ("A4", 4), ("A5", 5), ("RX", 20), ("TX", 21),
                    ("LED_BUILTIN", 8),
                ],
            },
            // Some pins are pads inside or below. GPIO12 and GPIO13 are left out. They are the USB of the board.
            Self::C6SuperMini => &Edge {
                gpios: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23],
                printed: &[("RX", 17), ("TX", 16)],
                more: &[
                    ("A0", 0), ("A1", 1), ("A2", 2), ("A3", 3), ("A4", 4), ("A5", 5), ("A6", 6),
                    ("D0", 0), ("D1", 1), ("D2", 2), ("D3", 3), ("D4", 4), ("D5", 5), ("D6", 6), ("D7", 7),
                    ("D8", 8), ("D9", 9), ("D10", 14), ("D11", 18), ("D12", 19), ("D13", 15), ("D14", 20),
                    ("D16", 16), ("D17", 17), ("D19", 21), ("D20", 22), ("D21", 23),
                    ("LED_BUILTIN", 15),
                ],
            },
            Self::XiaoC3 => &Edge {
                gpios: &[2, 3, 4, 5, 6, 7, 8, 9, 10, 20, 21],
                printed: &[
                    ("D0", 2), ("D1", 3), ("D2", 4), ("D3", 5), ("D4", 6), ("D5", 7), ("D6", 21), ("D7", 20),
                    ("D8", 8), ("D9", 9), ("D10", 10),
                ],
                more: &[("A0", 2), ("A1", 3), ("A2", 4), ("RX", 20), ("TX", 21)],
            },
            Self::XiaoC6 => &Edge {
                gpios: &[0, 1, 2, 16, 17, 18, 19, 20, 21, 22, 23],
                printed: &[
                    ("D0", 0), ("D1", 1), ("D2", 2), ("D3", 21), ("D4", 22), ("D5", 23), ("D6", 16), ("D7", 17),
                    ("D8", 19), ("D9", 20), ("D10", 18),
                ],
                more: &[("A0", 0), ("A1", 1), ("A2", 2), ("RX", 17), ("TX", 16)],
            },
            Self::XiaoS3 => &Edge {
                gpios: &[1, 2, 3, 4, 5, 6, 7, 8, 9, 43, 44],
                printed: &[
                    ("D0", 1), ("D1", 2), ("D2", 3), ("D3", 4), ("D4", 5), ("D5", 6), ("D6", 43), ("D7", 44),
                    ("D8", 7), ("D9", 8), ("D10", 9),
                ],
                more: &[
                    ("A0", 1), ("A1", 2), ("A2", 3), ("A3", 4), ("A4", 5), ("A5", 6), ("A8", 7), ("A9", 8),
                    ("A10", 9), ("RX", 44), ("TX", 43),
                ],
            },
            Self::NanoEsp32 => &Edge {
                gpios: &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 17, 18, 21, 38, 43, 44, 47, 48],
                printed: &[
                    ("D0", 44), ("D1", 43), ("D2", 5), ("D3", 6), ("D4", 7), ("D5", 8), ("D6", 9), ("D7", 10),
                    ("D8", 17), ("D9", 18), ("D10", 21), ("D11", 38), ("D12", 47), ("D13", 48),
                    ("A0", 1), ("A1", 2), ("A2", 3), ("A3", 4), ("A4", 11), ("A5", 12), ("A6", 13), ("A7", 14),
                ],
                more: &[("RX", 44), ("TX", 43), ("LED_BUILTIN", 48)],
            },
        })
    }
}

/// The names that a board prints beside its pins.
fn printed_names(board: Board) -> Names {
    match board.pins {
        Pins::Esp8266(Carrier::NodeMcu | Carrier::D1Mini) => PRINTED,
        Pins::Esp32(_, header) => header.edge().map_or(&[], |edge| edge.printed),
        Pins::Avr(_) | Pins::Esp8266(Carrier::Bare) | Pins::Added(_) => &[],
    }
}

/// The name and its place for a pin such as `GPIO5`.
fn printed(kind: &str, label: &str) -> Option<(usize, &'static str)> {
    let gpio = label.strip_prefix("GPIO")?.parse::<u8>().ok()?;
    let mut names = printed_names(boards::find(wiring_board(kind)?)?).iter().enumerate();
    names.find(|(_, (_, n))| *n == gpio).map(|(at, (name, _))| (at, *name))
}

/// `D1` for `GPIO5`, if the board prints another name than the wiring uses.
pub fn printed_name(kind: &str, label: &str) -> Option<&'static str> {
    printed(kind, label).map(|(_, name)| name)
}

/// The pin behind a name such as `D1`, as the wiring calls it.
fn printed_pin(board: Board, name: &str) -> Option<String> {
    let more: Names = match board.pins {
        // They are RX and TX on the board.
        Pins::Esp8266(Carrier::NodeMcu) => &[("D9", 3), ("D10", 1)],
        Pins::Esp32(_, header) => header.edge().map_or(&[], |edge| edge.more),
        Pins::Avr(_) | Pins::Esp8266(_) | Pins::Added(_) => &[],
    };
    let (_, gpio) = printed_names(board).iter().chain(more).find(|(known, _)| *known == name)?;
    Some(format!("GPIO{gpio}"))
}

/// Whether the simulator needs a pin such as `GPIO21` for Serial, although the board has Serial on its USB.
pub fn simulated_serial(kind: &str, label: &str) -> bool {
    wiring_board(kind).and_then(boards::find).is_some_and(|board| {
        board.only_native_usb()
            && ["RX", "TX"].iter().any(|name| printed_pin(board, name).as_deref() == Some(label))
    })
}

/// Whether the pin numbers in a sketch are those of the board, although the wiring has those of the chip.
pub fn own_pin_numbers(board: Board) -> bool {
    matches!(board.pins, Pins::Esp32(_, Header::NanoEsp32))
}

/// What Arduino makes of a pin number. On a Nano ESP32, 13 is D13, and 17 is A0 because three numbers are
/// for its RGB LED.
fn numbered_pin(board: Board, number: u8) -> Option<String> {
    if !own_pin_numbers(board) {
        return Some(format!("GPIO{number}"));
    }
    let name = match number {
        0..=13 => format!("D{number}"),
        17..=24 => format!("A{}", number - 17),
        _ => return None,
    };
    printed_pin(board, &name)
}

/// The same endpoint as the wiring calls it, for example `uno.GPIO5` for `uno.D1` on a D1 mini.
pub(super) fn wiring_name(kind: &str, endpoint: String) -> String {
    let board = wiring_board(kind).and_then(boards::find);
    let known = endpoint.strip_prefix("uno.").and_then(|name| printed_pin(board?, name));
    known.map_or(endpoint, |label| format!("uno.{label}"))
}

/// How to call `uno.GPIO5` in a sentence: `D1 (GPIO5)` if the board prints D1 there. Terminals of
/// parts keep the name of the part.
pub fn pin_name(kind: &str, pin: &str) -> String {
    let Some(label) = pin.strip_prefix("uno.") else { return pin.to_owned() };
    printed_name(kind, label).map_or_else(|| label.to_owned(), |name| format!("{name} ({label})"))
}

/// Where a pin such as `uno.D10` belongs in a list: digital pins by their numbers, then analog inputs.
pub(super) fn pin_order(kind: &str, pin: &str) -> (bool, u32) {
    let label = pin.strip_prefix("uno.").unwrap_or(pin);
    let digits: String = label.chars().filter(char::is_ascii_digit).collect();
    let number = match printed(kind, label) {
        // Boards that print numbers have them last.
        Some((_, "RX" | "TX")) => None,
        Some((at, _)) => Some(at as u32),
        None => digits.parse().ok(),
    };
    (label.starts_with('A'), number.unwrap_or(u32::MAX))
}

/// The level that a pin such as `GPIO0` needs while the board starts. With another one an ESP8266 waits
/// for an upload, looks for its program elsewhere or stays silent. From section 2 of its datasheet.
pub(super) fn start_level(kind: &str, label: &str) -> Option<bool> {
    carrier(kind)?;
    match label {
        "GPIO0" | "GPIO1" | "GPIO2" => Some(true),
        "GPIO15" => Some(false),
        _ => None,
    }
}

/// What to know about a pin before using it.
pub fn pin_note(kind: &str, label: &str) -> Option<&'static str> {
    let carrier = carrier(kind)?;
    Some(match label {
        "GPIO0" | "GPIO2" => "Must be HIGH during start-up",
        "GPIO1" => "Serial TX, HIGH at start-up",
        "GPIO3" => "Serial RX",
        "GPIO15" => "Must be LOW during start-up",
        "GPIO16" => "No interrupts and no pull-up",
        "A0" if carrier == Carrier::Bare => "0 to 1 V only",
        "A0" => "0 to 3.2 V",
        _ => return None,
    })
}

/// The resistor that the board itself has between a pin and a supply or GND, as volts and ohms. The
/// schematics of NodeMCU 1.0 and of D1 mini 4.0.0 have the same ones. At A0 it is a divider.
pub(super) fn board_resistor(kind: &str, pin: &str) -> Option<(f64, f64)> {
    match (carrier(kind)?, pin) {
        (Carrier::Bare, _) => None,
        (_, "uno.GPIO0" | "uno.GPIO2") => Some((3.3, 12_000.)),
        (_, "uno.GPIO15") => Some((0., 12_000.)),
        (_, "uno.A0") => Some((0., 320_000.)),
        _ => None,
    }
}

/// The voltage at which `analogRead` of a pin such as `uno.A0` gives its highest value.
pub fn analog_range(kind: &str, pin: &str) -> Option<f64> {
    let n = pin.strip_prefix("uno.A")?.parse::<usize>().ok()?;
    adc_pins(wiring_board(kind)?).get(n)?;
    Some(match carrier(kind) {
        Some(Carrier::Bare) => 1.,
        // The divider leaves 1 V of it.
        Some(Carrier::NodeMcu | Carrier::D1Mini) => 3.2,
        None if low_voltage(kind) => 3.3,
        None => 5.,
    })
}

/// The pins that wiring can use on an ESP board, and which of them can be outputs.
pub(crate) fn esp_gpio(id: &str) -> Option<(u64, u64)> {
    let (valid, outputs) = chip_gpio(id)?;
    let outside = match boards::find(id)?.pins {
        Pins::Esp32(_, header) => header.edge().map(|edge| edge.gpios.iter().fold(0, |mask, n| mask | 1 << n)),
        Pins::Avr(_) | Pins::Esp8266(_) | Pins::Added(_) => None,
    };
    let mask = outside.unwrap_or(u64::MAX);
    Some((valid & mask, outputs & mask))
}

// Arduino-ESP32 3.3.12 soc_caps.h valid GPIO and output masks.
/// Every pin of the chip on an ESP board, also those that end at an LED or nowhere.
pub(crate) fn chip_gpio(id: &str) -> Option<(u64, u64)> {
    if boards::find(id)?.family() == Family::Esp8266 {
        return Some((ESP8266_GPIO, ESP8266_GPIO));
    }
    let (count, holes, inputs) = match esp_chip(id)? {
        0 => (40, 0xf100_0000u64, 0x3f_u64 << 34),
        2 => (47, 0xf << 22, 1 << 46),
        9 => (49, 0xf << 22, 0),
        5 => (22, 0, 0),
        13 => (31, 0, 0),
        _ => return None,
    };
    let valid = ((1u64 << count) - 1) & !holes;
    Some((valid, valid & !inputs))
}

pub(super) fn prefix(kind: &str) -> &'static str {
    wiring_family(kind).unwrap_or(Family::Avr).pin_prefix()
}

/// The typical pull-up inside a pin, in ohms.
pub(super) fn pull_ohms(kind: &str) -> f64 {
    match wiring_family(kind) {
        Some(Family::Esp32) => 45_000.,
        // The datasheet has no number. People measure 30 to 100 kΩ.
        Some(Family::Esp8266) => 50_000.,
        Some(Family::Avr | Family::Added) | None => 30_000.,
    }
}

/// XPD_DCDC in the datasheet of the ESP8266. It has a pull-down where the other pins have a pull-up.
const WAKE_PIN: &str = "uno.GPIO16";

/// Whether a pin such as `uno.GPIO4` has a pull-up inside. Pins that are only inputs are not looked at.
pub(super) fn has_pull_up(kind: &str, pin: &str) -> bool {
    match wiring_family(kind) {
        Some(Family::Esp8266) => pin != WAKE_PIN,
        Some(Family::Avr | Family::Esp32 | Family::Added) | None => true,
    }
}

/// Whether it has a pull-down inside.
pub(super) fn has_pull_down(kind: &str, pin: &str) -> bool {
    match wiring_family(kind) {
        Some(Family::Esp32) => true,
        Some(Family::Esp8266) => pin == WAKE_PIN,
        Some(Family::Avr | Family::Added) | None => false,
    }
}

/// Typed ADC unit and channel for one ESP GPIO.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EspAdc {
    pub unit: u8,
    pub channel: u8,
}

// Arduino-ESP32 3.3.12 include/soc/<chip>/include/soc/adc_channel.h.
// Each entry is (GPIO number, ADC unit, channel).
#[rustfmt::skip]
pub(super) const ESP32_ADC: &[(u8, u8, u8)] = &[
    (36, 1, 0), (37, 1, 1), (38, 1, 2), (39, 1, 3),
    (32, 1, 4), (33, 1, 5), (34, 1, 6), (35, 1, 7),
    (4, 2, 0), (0, 2, 1), (2, 2, 2), (15, 2, 3), (13, 2, 4),
    (12, 2, 5), (14, 2, 6), (27, 2, 7), (25, 2, 8), (26, 2, 9),
];
#[rustfmt::skip]
pub(super) const ESP32S2_ADC: &[(u8, u8, u8)] = &[
    (1, 1, 0), (2, 1, 1), (3, 1, 2), (4, 1, 3), (5, 1, 4),
    (6, 1, 5), (7, 1, 6), (8, 1, 7), (9, 1, 8), (10, 1, 9),
    (11, 2, 0), (12, 2, 1), (13, 2, 2), (14, 2, 3), (15, 2, 4),
    (16, 2, 5), (17, 2, 6), (18, 2, 7), (19, 2, 8), (20, 2, 9),
];
#[rustfmt::skip]
pub(super) const ESP32S3_ADC: &[(u8, u8, u8)] = &[
    (1, 1, 0), (2, 1, 1), (3, 1, 2), (4, 1, 3), (5, 1, 4),
    (6, 1, 5), (7, 1, 6), (8, 1, 7), (9, 1, 8), (10, 1, 9),
    (11, 2, 0), (12, 2, 1), (13, 2, 2), (14, 2, 3), (15, 2, 4),
    (16, 2, 5), (17, 2, 6), (18, 2, 7), (19, 2, 8), (20, 2, 9),
];
#[rustfmt::skip]
pub(super) const ESP32C3_ADC: &[(u8, u8, u8)] = &[
    (0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3), (4, 1, 4),
    (5, 2, 0),
];
#[rustfmt::skip]
pub(super) const ESP32C6_ADC: &[(u8, u8, u8)] = &[
    (0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3),
    (4, 1, 4), (5, 1, 5), (6, 1, 6),
];

pub(super) fn esp_chip(id: &str) -> Option<u8> {
    match boards::find(id)?.pins {
        Pins::Esp32(chip, _) => u8::try_from(chip).ok(),
        Pins::Avr(_) | Pins::Esp8266(_) | Pins::Added(_) => None,
    }
}

pub(super) fn esp_adc_table(id: &str) -> Option<&'static [(u8, u8, u8)]> {
    Some(match esp_chip(id)? {
        0 => ESP32_ADC,
        2 => ESP32S2_ADC,
        9 => ESP32S3_ADC,
        5 => ESP32C3_ADC,
        13 => ESP32C6_ADC,
        _ => return None,
    })
}

/// ADC unit and channel for a valid ESP GPIO, if that pin has an ADC channel.
pub fn esp_adc(id: &str, pin: u8) -> Option<EspAdc> {
    let table = esp_adc_table(id)?;
    let (valid, _) = esp_gpio(id)?;
    if pin >= 64 || valid & (1u64 << pin) == 0 {
        return None;
    }
    let &(_, unit, channel) = table.iter().find(|&&(gpio, _, _)| gpio == pin)?;
    Some(EspAdc { unit, channel })
}

/// GPIO for an ESP ADC unit and channel, if that channel exists on the profile.
pub fn esp_adc_pin(id: &str, adc: EspAdc) -> Option<u8> {
    let &(gpio, _, _) =
        esp_adc_table(id)?.iter().find(|&&(_, unit, channel)| unit == adc.unit && channel == adc.channel)?;
    (esp_adc(id, gpio) == Some(adc)).then_some(gpio)
}

/// Known one-shot restrictions in the pinned Arduino-ESP32 3.3.12 configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EspAdcFirmware {
    NoKnownRestriction,
    Restricted,
}

/// Shared explanation for the installed-driver ADC2 restriction.
pub const ESP_ADC2_FIRMWARE_RESTRICTED: &str = "Firmware ADC2 restricted by installed driver";

/// Physical ADC mapping for a valid ESP GPIO plus installed-driver availability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EspAdcCapability {
    pub adc: EspAdc,
    pub firmware: EspAdcFirmware,
}

impl EspAdcCapability {
    pub fn warning(self) -> Option<&'static str> {
        (self.firmware == EspAdcFirmware::Restricted).then_some(ESP_ADC2_FIRMWARE_RESTRICTED)
    }
}

/// Physical ADC metadata and installed-driver availability for one ESP GPIO.
/// Arduino-ESP32 3.3.12 for ESP32-C3 leaves
/// CONFIG_ADC_ONESHOT_FORCE_USE_ADC2_ON_C3 unset. Continuous sampling
/// has separate restrictions and is outside this one-shot model.
pub fn esp_adc_capability(id: &str, pin: u8) -> Option<EspAdcCapability> {
    let adc = esp_adc(id, pin)?;
    let firmware = if esp_chip(id) == Some(5) && adc.unit == 2 {
        EspAdcFirmware::Restricted
    } else {
        EspAdcFirmware::NoKnownRestriction
    };
    Some(EspAdcCapability { adc, firmware })
}

/// Digital direction capability for a valid ESP GPIO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EspGpioDirection {
    InputOnly,
    InputOutput,
}

/// Digital direction capability for a valid ESP GPIO.
pub fn esp_gpio_direction(id: &str, pin: u8) -> Option<EspGpioDirection> {
    let (valid, outputs) = esp_gpio(id)?;
    if pin >= 64 || valid & (1u64 << pin) == 0 {
        return None;
    }
    Some(if outputs & (1u64 << pin) == 0 { EspGpioDirection::InputOnly } else { EspGpioDirection::InputOutput })
}

/// Whether this wiring profile uses the 3V3 logic rail.
pub fn low_voltage(kind: &str) -> bool {
    match wiring_family(kind) {
        Some(Family::Esp32 | Family::Esp8266) => true,
        Some(Family::Avr) => matches!(wiring_board(kind), Some("pro328-8" | "pro168-8" | "fio")),
        Some(Family::Added) | None => false,
    }
}

pub(super) fn board_context(kind: &str) -> String {
    let Some(id) = wiring_board(kind) else { return kind.to_owned() };
    let name = boards::find(id).map_or(kind, |b| b.name);
    format!("{name} ({id})")
}

pub(super) fn bit_ranges(mask: u64) -> String {
    let mut ranges = vec![];
    let mut pin = 0;
    while pin < 64 {
        if mask & (1u64 << pin) == 0 {
            pin += 1;
            continue;
        }
        let start = pin;
        while pin < 64 && mask & (1u64 << pin) != 0 {
            pin += 1;
        }
        ranges.push(if pin == start + 1 { format!("{start}") } else { format!("{start}–{}", pin - 1) });
    }
    ranges.join(", ")
}

/// The pins of an AVR board that the I2C controller uses for data and clock, by their numbers and as the
/// board calls them.
pub fn i2c_pins(kind: &str) -> Option<[(u8, &'static str); 2]> {
    let Pins::Avr(layout) = boards::find(wiring_board(kind)?)?.pins else { return None };
    Some(match layout {
        Layout::Standard | Layout::Eight => [(18, "A4"), (19, "A5")],
        Layout::Mega => [(20, "D20"), (21, "D21")],
        Layout::Leonardo | Layout::Micro => [(2, "D2"), (3, "D3")],
    })
}

/// What to do about SDA (0) or SCL (1) of a part that is not on its pin.
pub(super) fn i2c_only(pins: [(u8, &str); 2], line: usize, signal: &str) -> Issue {
    let [(_, data), (_, clock)] = pins;
    Issue::warning(
        vec![signal.to_owned()],
        format!("{signal} must use {} for I2C", pins[line].1),
        format!("Connect {signal} directly to {} (I2C uses {data} for SDA and {clock} for SCL).", pins[line].1),
    )
}

// Arduino AVR 1.8.8 variants. The two extra channels on eight-input
// variants have no digital aliases.
pub(crate) fn adc_pins(id: &str) -> &'static [Option<u8>] {
    const STANDARD: [Option<u8>; 8] = [Some(14), Some(15), Some(16), Some(17), Some(18), Some(19), None, None];
    const MEGA: [Option<u8>; 16] = {
        let mut pins = [None; 16];
        let mut i = 0;
        while i < 16 {
            pins[i] = Some(54 + i as u8);
            i += 1;
        }
        pins
    };
    const USB: [Option<u8>; 12] = [
        Some(18),
        Some(19),
        Some(20),
        Some(21),
        Some(22),
        Some(23),
        Some(4),
        Some(6),
        Some(8),
        Some(9),
        Some(10),
        Some(12),
    ];
    match boards::find(id).map(|b| b.pins) {
        Some(Pins::Avr(Layout::Standard)) => &STANDARD[..6],
        Some(Pins::Avr(Layout::Eight)) => &STANDARD,
        Some(Pins::Avr(Layout::Mega)) => &MEGA,
        Some(Pins::Avr(Layout::Leonardo | Layout::Micro)) => &USB,
        // Its only analog input has no other use.
        Some(Pins::Esp8266(_)) => &[None],
        Some(Pins::Esp32(..) | Pins::Added(_)) | None => &[],
    }
}

/// The board pin that a sketch means with `13`, `D1`, `A0`, `LED_BUILTIN` or `GPIO_NUM_4`, by its name in
/// the wiring editor. None if this board has no such pin or leaves its place open.
pub fn board_pin(board: &str, written: &str) -> Option<String> {
    let number = |text: &str| text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse::<u8>().ok()).flatten();
    let gpio = |text: &str| {
        let (valid, _) = esp_gpio(board)?;
        let n = number(text)?;
        (n < 64 && valid & (1 << n) != 0).then(|| format!("GPIO{n}"))
    };
    let found = boards::find(board)?;
    match found.family() {
        Family::Esp32 => match written.strip_prefix("GPIO_NUM_") {
            // Arduino counts this one as another pin there, and the functions of the chip do not.
            Some(_) if own_pin_numbers(found) => None,
            Some(n) => gpio(n),
            None => printed_pin(found, written)
                .or_else(|| gpio(numbered_pin(found, number(written)?)?.strip_prefix("GPIO")?)),
        },
        Family::Esp8266 => match written {
            "A0" => Some(written.into()),
            // All three have it at GPIO2.
            "LED_BUILTIN" => gpio("2"),
            "RX" | "TX" if matches!(found.pins, Pins::Esp8266(Carrier::NodeMcu)) => None,
            _ => printed_pin(found, written).or_else(|| gpio(written)),
        },
        Family::Avr => {
            if let Some(n) = written.strip_prefix('A').and_then(number) {
                return (usize::from(n) < adc_pins(board).len()).then(|| format!("A{n}"));
            }
            let n = if written == "LED_BUILTIN" { 13 } else { number(written)? };
            (n < gpio_count(board)?).then(|| format!("D{n}"))
        }
        Family::Added => None,
    }
}

pub fn analog_only(kind: &str, endpoint: &str) -> bool {
    let Some(n) = endpoint.strip_prefix("uno.A").and_then(|n| n.parse::<usize>().ok()) else { return false };
    wiring_board(kind).is_some_and(|id| adc_pins(id).get(n) == Some(&None))
}

pub(super) fn pin_choices(kind: &str) -> String {
    let choices = wiring_board(kind).and_then(|id| match boards::find(id)?.family() {
        Family::Esp32 | Family::Esp8266 => Some(format!("GPIO {}", bit_ranges(esp_gpio(id)?.0))),
        Family::Avr => Some(format!("D0–D{}", gpio_count(id)? - 1)),
        Family::Added => None,
    });
    choices.unwrap_or_else(|| "a supported board pin".into())
}

pub(super) fn output_pin_choices(kind: &str) -> String {
    let Some(id) = wiring_board(kind) else { return "an output-capable pin".into() };
    if let Some((_, outputs)) = esp_gpio(id) {
        return format!("GPIO {}", bit_ranges(outputs));
    }
    pin_choices(kind)
}

pub(super) fn find_gpio(nodes: &Nets, prefix: &str, signal: &str) -> Option<u8> {
    (0..70).find(|i| connected(nodes, signal, &format!("uno.{prefix}{i}")))
}

pub(super) fn labels(kind: &str) -> Vec<String> {
    let Some(board) = wiring_board(kind) else { return vec![] };
    match boards::find(board).map(Board::family) {
        Some(Family::Esp32 | Family::Esp8266) => {
            let valid = esp_gpio(board).map_or(0, |(valid, _)| valid);
            let mut pins = vec!["3V3".into(), "GND".into()];
            pins.extend((0..64).filter(|n| valid & (1u64 << n) != 0).map(|p| format!("GPIO{p}")));
            pins.extend((0..adc_pins(board).len()).map(|p| format!("A{p}")));
            pins
        }
        Some(Family::Avr) => avr_labels(kind, board),
        Some(Family::Added) | None => vec![],
    }
}

fn avr_labels(kind: &str, board: &str) -> Vec<String> {
    let low = low_voltage(kind);
    let mut pins = BOARD
        .iter()
        .filter(|p| (board == "uno" || !p.starts_with('A')) && !(low && **p == "5V"))
        .map(|p| p.to_string())
        .collect::<Vec<_>>();
    pins.extend((14..gpio_count(board).unwrap_or_default()).map(|p| format!("D{p}")));
    if board != "uno" {
        pins.extend((0..adc_pins(board).len()).map(|p| format!("A{p}")));
    }
    pins
}
