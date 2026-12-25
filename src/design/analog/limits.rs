//! What pins and parts withstand, each with the document the number comes from. A part without a
//! dependable document has no limit here, and is not checked.
use super::*;
use crate::boards::{self, Carrier, Family, Layout, Pins};

pub(super) struct Limit {
    /// Good practice. More is a warning.
    pub recommended: Option<f64>,
    /// More is an error.
    pub maximum: Option<f64>,
    pub source: &'static str,
}

const fn limit(recommended: f64, maximum: f64, source: &'static str) -> Limit {
    Limit { recommended: Some(recommended), maximum: Some(maximum), source }
}
const fn at_most(maximum: f64, source: &'static str) -> Limit {
    Limit { recommended: None, maximum: Some(maximum), source }
}

impl Limit {
    /// How bad a value is, and the number it exceeds.
    pub fn judge(&self, value: f64) -> Option<(Severity, f64)> {
        let over = |limit: Option<f64>| limit.filter(|limit| value > limit * (1. + 1e-6));
        over(self.maximum)
            .map(|limit| (Severity::Error, limit))
            .or_else(|| over(self.recommended).map(|limit| (Severity::Warning, limit)))
    }

    /// The most a repaired circuit should reach.
    pub fn target(&self) -> Option<f64> {
        self.recommended.or(self.maximum)
    }
}

pub(super) struct Chip {
    pub sourcing: Limit,
    pub sinking: Limit,
    /// All pins together, in each direction.
    pub total: Limit,
    /// Volts beyond the supply or below GND at a digital pin.
    pub beyond: Limit,
}

pub(super) fn chip(kind: &str) -> Chip {
    const AVR: [&str; 3] = [
        "ATmega328P datasheet DS40002061B, absolute maximum ratings, and Arduino pinouts",
        "ATmega2560 datasheet 2549, absolute maximum ratings, and Arduino pinouts",
        "ATmega32U4 datasheet 7766, absolute maximum ratings, and Arduino pinouts",
    ];
    let pins = wiring_board(kind).and_then(boards::find).map(|b| b.pins);
    let source = match pins {
        Some(Pins::Esp32(chip, _)) => {
            let (total, source) = match chip {
                0 => (1.2, "ESP32 datasheet, tables 5-1 and 5-3"),
                2 => (1.8, "ESP32-S2 datasheet, tables 5-1 and 5-4"),
                9 => (1.5, "ESP32-S3 datasheet, tables 5-1 and 5-4"),
                5 => (1., "ESP32-C3 datasheet, tables 5-1 and 5-4"),
                _ => (1., "ESP32-C6 datasheet, tables 5-1 and 5-4"),
            };
            // Pins start with a drive strength of 20 mA. The maximum is what the strongest setting gives.
            return Chip {
                sourcing: limit(0.02, 0.04, source),
                sinking: limit(0.02, 0.028, source),
                total: at_most(total, source),
                beyond: limit(0., 0.3, source),
            };
        }
        Some(Pins::Esp8266(_)) => {
            let source = "ESP8266EX datasheet 7.1, table 5-1";
            return Chip {
                sourcing: at_most(0.012, source),
                sinking: at_most(0.012, source),
                // It has no number for this.
                total: Limit { recommended: None, maximum: None, source },
                beyond: limit(0., 0.3, source),
            };
        }
        Some(Pins::Avr(Layout::Mega)) => AVR[1],
        Some(Pins::Avr(Layout::Leonardo | Layout::Micro)) => AVR[2],
        Some(Pins::Avr(Layout::Standard | Layout::Eight) | Pins::Added(_)) | None => AVR[0],
    };
    // The datasheets promise output levels up to 20 mA at 5 V and 10 mA at 3 V.
    let recommended = if low_voltage(kind) { 0.01 } else { 0.02 };
    Chip {
        sourcing: limit(recommended, 0.04, source),
        sinking: limit(recommended, 0.04, source),
        total: at_most(0.2, source),
        beyond: limit(0., 0.5, source),
    }
}

/// The highest voltage that belongs on a pin such as `uno.D3`, and how far beyond it or below GND it
/// may go.
pub(super) fn range(kind: &str, pin: &str) -> (f64, Limit) {
    let supply = if low_voltage(kind) { 3.3 } else { 5. };
    match wiring_board(kind).and_then(boards::find).map(|board| board.pins) {
        Some(Pins::Esp8266(Carrier::Bare)) if analog_only(kind, pin) => {
            (1., at_most(0., "ESP8266EX datasheet 7.1, section 4.9"))
        }
        // The divider makes 1.03 V of the supply, so readings end a little below it.
        Some(Pins::Esp8266(Carrier::NodeMcu | Carrier::D1Mini)) if analog_only(kind, pin) => {
            (supply, at_most(0., "The divider before A0 in the schematics of these boards"))
        }
        _ => (supply, chip(kind).beyond),
    }
}

/// What a digital input makes of a voltage. Between HIGH and LOW nothing is certain.
pub fn reads_high(kind: &str, volts: f64) -> Option<bool> {
    let supply = if low_voltage(kind) { 3.3 } else { 5. };
    // From the DC characteristics in the datasheets of the chips.
    let (low, high) = match wiring_family(kind) {
        Some(Family::Esp32 | Family::Esp8266) => (0.25, 0.75),
        Some(Family::Avr | Family::Added) | None => (0.3, 0.6),
    };
    let share = volts / supply;
    if share >= high { Some(true) } else { (share <= low).then_some(false) }
}

/// What the 5V and 3V3 pins of a board supply. Boards without a published number have none.
pub(super) fn rail(kind: &str, pin: &str) -> Option<Limit> {
    let id = wiring_board(kind)?;
    let documented: &[&str] = match wiring_family(kind)? {
        Family::Avr => &["uno", "nano", "mega", "leonardo", "micro", "diecimila"],
        Family::Esp32 | Family::Esp8266 | Family::Added => &[],
    };
    if !documented.iter().any(|name| id.starts_with(name)) {
        return None;
    }
    match pin {
        "uno.3V3" => Some(at_most(0.05, "Arduino pinouts, 3.3 V pin")),
        // A power jack or VIN can give more.
        "uno.5V" => Some(Limit { recommended: Some(0.5), maximum: None, source: "USB 2.0, one device" }),
        _ => None,
    }
}

/// Forward current of an LED, in amperes. Green in an RGB LED takes the least.
pub(super) const LED: Limit = limit(0.02, 0.03, "Kingbright WP7113 5 mm LEDs");
pub(super) const RGB: Limit = limit(0.02, 0.025, "Kingbright WP154A4 RGB LED");
pub(super) const LED_REVERSE: Limit = at_most(5., "Kingbright WP7113 5 mm LEDs");
pub(super) const DIODE: Limit = at_most(1., "Vishay 1N4001 to 1N4007");
pub(super) const DIODE_REVERSE: Limit = at_most(50., "Vishay 1N4001, the lowest of its series");
pub(super) const SCHOTTKY: Limit = at_most(1., "Vishay 1N5817 to 1N5819");
pub(super) const SCHOTTKY_REVERSE: Limit = at_most(20., "Vishay 1N5817, the lowest of its series");
pub(super) const ZENER_WATTS: Limit = at_most(0.5, "Vishay BZX55");
pub(super) const RESISTOR_WATTS: Limit = at_most(0.25, "Yageo CFR-25, a common ¼ W resistor");
pub(super) const PHOTORESISTOR_WATTS: Limit = at_most(0.1, "GL5528");
pub(super) const BUTTON: Limit = at_most(0.05, "Omron B3F");
pub(super) const RELAY_CONTACT: Limit = at_most(10., "Songle SRD-05VDC-SL-C");

/// The whole track of a trimmer takes half a watt, so a part of it takes the same current.
pub(super) fn potentiometer(ohms: f64) -> Limit {
    at_most((0.5 / ohms).sqrt(), "Bourns 3362, 0.5 W")
}
