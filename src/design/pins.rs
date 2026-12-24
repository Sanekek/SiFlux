//! Board pins as the wiring editor names them, and what each ESP pin can do.
use super::*;
use crate::boards::{self, Board, Family, Layout, Pins};

pub(super) const UNO: &str = "Uno Rev3";
pub(super) const BOARD: &[&str] = &[
    "5V", "D2", "GND", "D13", "3V3", "D0", "D1", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10", "D11", "D12",
    "A0", "A1", "A2", "A3", "A4", "A5",
];
// Keep the stable "uno" endpoint ID in existing nets. The board part
// carries the exact profile, including processor and clock variants.
pub fn wiring_kind(id: &str) -> Option<String> {
    let family = boards::find(id)?.family();
    Some(if id == "uno" { UNO.into() } else { format!("{} {id}", tag(family)) })
}

/// What stands before the board ID in a circuit file.
const fn tag(family: Family) -> &'static str {
    match family {
        Family::Avr => "AVR",
        Family::Esp32 | Family::Esp8266 => "ESP",
    }
}

pub fn wiring_board(kind: &str) -> Option<&str> {
    if kind == UNO {
        return Some("uno");
    }
    let (start, id) = kind.split_once(' ')?;
    (id != "uno" && start == tag(boards::find(id)?.family())).then_some(id)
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
        Pins::Esp32(_) | Pins::Esp8266 => None,
    }
}

/// GPIO6 to GPIO11 of an ESP8266 belong to its flash.
const ESP8266_GPIO: u64 = 0b1_1111_0000_0011_1111;

// Arduino-ESP32 3.3.12 soc_caps.h valid GPIO and output masks.
// Numbers refer to the SoC, independently of header routing or peripherals.
pub(crate) fn esp_gpio(id: &str) -> Option<(u64, u64)> {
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
        Some(Family::Avr) | None => 30_000.,
    }
}

/// XPD_DCDC in the datasheet of the ESP8266. It has a pull-down where the other pins have a pull-up.
const WAKE_PIN: &str = "uno.GPIO16";

/// Whether a pin such as `uno.GPIO4` has a pull-up inside. Pins that are only inputs are not looked at.
pub(super) fn has_pull_up(kind: &str, pin: &str) -> bool {
    match wiring_family(kind) {
        Some(Family::Esp8266) => pin != WAKE_PIN,
        Some(Family::Avr | Family::Esp32) | None => true,
    }
}

/// Whether it has a pull-down inside.
pub(super) fn has_pull_down(kind: &str, pin: &str) -> bool {
    match wiring_family(kind) {
        Some(Family::Esp32) => true,
        Some(Family::Esp8266) => pin == WAKE_PIN,
        Some(Family::Avr) | None => false,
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
        Pins::Esp32(chip) => u8::try_from(chip).ok(),
        Pins::Avr(_) | Pins::Esp8266 => None,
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
        None => false,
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
        Some(Pins::Esp32(_) | Pins::Esp8266) | None => &[],
    }
}

/// The board pin that a sketch means with `13`, `A0`, `LED_BUILTIN` or `GPIO_NUM_4`, by its name in the
/// wiring editor. None if this board has no such pin or leaves its place open.
pub fn board_pin(board: &str, written: &str) -> Option<String> {
    let number = |text: &str| text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse::<u8>().ok()).flatten();
    match boards::find(board)?.family() {
        Family::Esp32 | Family::Esp8266 => {
            let (valid, _) = esp_gpio(board)?;
            let n = number(written.strip_prefix("GPIO_NUM_").unwrap_or(written))?;
            (n < 64 && valid & (1 << n) != 0).then(|| format!("GPIO{n}"))
        }
        Family::Avr => {
            if let Some(n) = written.strip_prefix('A').and_then(number) {
                return (usize::from(n) < adc_pins(board).len()).then(|| format!("A{n}"));
            }
            let n = if written == "LED_BUILTIN" { 13 } else { number(written)? };
            (n < gpio_count(board)?).then(|| format!("D{n}"))
        }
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
            pins
        }
        Some(Family::Avr) => avr_labels(kind, board),
        None => vec![],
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
