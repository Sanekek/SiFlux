//! The part library: terminals, values, and what a person can change while a circuit runs.
use super::*;

/// Every part with its terminals, in the order of the component list.
pub(super) const PARTS: &[(&str, &[&str])] = &[
    ("Resistor", &["1", "2"]),
    ("LED", &["A", "K"]),
    ("RGB LED", &["R", "G", "B", "K"]),
    ("Pushbutton", &["A", "B"]),
    ("Switch", &["A", "B"]),
    ("Slide switch", &["1", "C", "2"]),
    ("Limit switch", &["A", "B"]),
    ("Reed switch", &["A", "B"]),
    ("Tilt switch", &["A", "B"]),
    ("Potentiometer", &["1", "W", "2"]),
    ("Photoresistor", &["1", "2"]),
    ("Thermistor", &["1", "2"]),
    ("Moisture sensor", &["VCC", "OUT", "GND"]),
    ("Water sensor", &["VCC", "OUT", "GND"]),
    ("Motion sensor", &["VCC", "OUT", "GND"]),
    ("Obstacle sensor", &["VCC", "OUT", "GND"]),
    ("Touch sensor", &["VCC", "OUT", "GND"]),
    ("Distance sensor", &["VCC", "TRIG", "ECHO", "GND"]),
    ("Servo", &["VCC", "SIG", "GND"]),
    ("LED matrix", &["CLK", "CS", "DIN", "GND", "VCC"]),
    (OLED, &["GND", "VCC", "SCL", "SDA"]),
    (LCD, &["GND", "VCC", "SDA", "SCL"]),
    ("Buzzer", &["+", "-"]),
    ("Relay", &["VCC", "IN", "GND", "NO", "COM", "NC"]),
    ("DC motor", &["+", "-"]),
    ("Capacitor", &["1", "2"]),
    ("Inductor", &["1", "2"]),
    ("Diode", &["A", "K"]),
    ("Schottky diode", &["A", "K"]),
    ("Zener diode", &["A", "K"]),
    ("Fuse", &["1", "2"]),
    ("Battery", &["+", "-"]),
    ("Ground", &["GND"]),
    ("Junction", &["J"]),
];

pub(super) const OLED: &str = "OLED display";
/// Two lines of 16 characters with an I2C adapter.
pub(super) const LCD: &str = "LCD display";

pub(super) fn terminals(kind: &str) -> Option<&'static [&'static str]> {
    PARTS.iter().find(|part| part.0 == kind).map(|part| part.1)
}

/// Terminals that may stay unwired while the rest of the part is in use.
pub(super) fn optional(kind: &str, terminal: &str) -> bool {
    match kind {
        "RGB LED" => terminal != "K",
        "Slide switch" => terminal != "C",
        "Relay" => RELAY_CONTACTS.contains(&terminal),
        _ => false,
    }
}

pub(super) const RELAY_CONTACTS: [&str; 3] = ["NO", "COM", "NC"];

/// Modules with a supply that hold their output at a level.
pub(super) fn powered_sensor(kind: &str) -> bool {
    matches!(kind, "Moisture sensor" | "Water sensor" | "Motion sensor" | "Obstacle sensor" | "Touch sensor")
}

/// Terminals of parts whose pins a run follows cycle by cycle, where they listen to the sketch.
/// Other parts have none.
pub(super) fn listens(kind: &str) -> &'static [&'static str] {
    match kind {
        "Servo" => &["SIG"],
        "Distance sensor" => &["TRIG"],
        "LED matrix" => &["CLK", "CS", "DIN"],
        OLED | LCD => &["SDA", "SCL"],
        _ => &[],
    }
}

/// Parts whose pins a run follows cycle by cycle, which only works on AVR boards.
pub(super) fn timed(kind: &str) -> bool {
    !listens(kind).is_empty()
}

/// The lines of an I2C bus: data and clock. The parts on it only listen to the controller of the chip,
/// which has its own pins.
pub(super) const I2C: [&str; 2] = ["I2C data", "I2C clock"];

/// What a terminal is on a bus. Several parts can share a pin for the same line of it.
pub(super) fn bus_line(kind: &str, terminal: &str) -> Option<&'static str> {
    match (kind, terminal) {
        ("LED matrix", "CLK") => Some("SPI clock"),
        ("LED matrix", "DIN") => Some("SPI data"),
        (OLED | LCD, "SDA") => Some(I2C[0]),
        (OLED | LCD, "SCL") => Some(I2C[1]),
        _ => None,
    }
}

/// The supply that a part needs, in volts, and its document.
pub(super) fn supply_range(kind: &str) -> Option<([f64; 2], &'static str)> {
    match kind {
        "LED matrix" => Some(([4., 5.5], "MAX7219 datasheet 19-4452, electrical characteristics")),
        OLED => Some(([3.3, 5.], "DFRobot DFR0650, a usual module with a regulator")),
        LCD => Some(([4.5, 5.5], "Winstar WH1602A datasheet, electrical characteristics")),
        _ => None,
    }
}

/// Two terminals that touch when the part is on.
pub(super) fn contact(kind: &str) -> bool {
    matches!(kind, "Pushbutton" | "Switch" | "Limit switch" | "Reed switch" | "Tilt switch")
}

/// How a person changes a part while a circuit runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// On or off. A momentary part springs back when it is let go.
    Toggle { momentary: bool },
    /// Whole percent, °C or centimeters. A part starts at `middle`, where a digital input sees it switch.
    Level { low: i16, high: i16, middle: i16 },
}

pub fn handle(kind: &str) -> Option<Handle> {
    Some(match kind {
        "Pushbutton" | "Limit switch" | "Touch sensor" => Handle::Toggle { momentary: true },
        "Switch" | "Slide switch" | "Reed switch" | "Tilt switch" | "Motion sensor" | "Obstacle sensor" => {
            Handle::Toggle { momentary: false }
        }
        "Potentiometer" | "Photoresistor" | "Moisture sensor" | "Water sensor" => {
            Handle::Level { low: 0, high: 100, middle: 50 }
        }
        "Thermistor" => Handle::Level { low: -40, high: 125, middle: 25 },
        "Distance sensor" => Handle::Level { low: 2, high: 400, middle: 50 },
        _ => return None,
    })
}

/// The unit of a [`Handle::Level`].
pub fn unit(kind: &str) -> &'static str {
    match kind {
        "Thermistor" => "°C",
        "Distance sensor" => "cm",
        _ => "%",
    }
}

/// Where a part stands when a run or an analysis starts, and how far its slider goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Start {
    On(bool),
    Level { start: i16, min: i16, max: i16 },
}

impl Start {
    pub fn default_for(kind: &str) -> Option<Self> {
        Some(match handle(kind)? {
            Handle::Toggle { .. } => Self::On(false),
            Handle::Level { low, high, middle } => Self::Level { start: middle, min: low, max: high },
        })
    }

    /// The state in words, for a reviewed change.
    pub fn text(self, kind: &str) -> String {
        match self {
            Self::On(on) => if on { "on" } else { "off" }.into(),
            Self::Level { start, min, max } => {
                let unit = unit(kind);
                format!("at {start} {unit}, {min} to {max} {unit}")
            }
        }
    }

    /// "on", "off", a start level, or a start level with its minimum and maximum.
    pub(super) fn parse(text: &str, kind: &str) -> Result<Self, String> {
        let words: Vec<_> = text.split_whitespace().collect();
        let level = |word: &str| word.parse::<i16>().ok();
        let parsed = match (words.as_slice(), handle(kind)) {
            (["on"], _) => Some(Self::On(true)),
            (["off"], _) => Some(Self::On(false)),
            ([start], Some(Handle::Level { low, high, .. })) => {
                level(start).map(|start| Self::Level { start, min: low, max: high })
            }
            ([start, min, max], _) => match (level(start), level(min), level(max)) {
                (Some(start), Some(min), Some(max)) => Some(Self::Level { start, min, max }),
                _ => None,
            },
            _ => None,
        };
        parsed.ok_or_else(|| {
            format!("Start {kind} with \"on\", \"off\", \"30\" or \"30 10 80\" for start, minimum and maximum")
        })
    }

    pub(super) fn check(self, id: &str, kind: &str) -> Result<(), String> {
        match (self, handle(kind)) {
            (Self::On(_), Some(Handle::Toggle { .. })) => Ok(()),
            (Self::Level { start, min, max }, Some(Handle::Level { low, high, .. })) => {
                if low <= min && min < max && max <= high && (min..=max).contains(&start) {
                    Ok(())
                } else {
                    Err(format!(
                        "{id} needs a minimum below its maximum, both within {low} to {high}, and a start between them"
                    ))
                }
            }
            (_, Some(Handle::Toggle { .. })) => Err(format!("{id} ({kind}) starts on or off, not at a level")),
            (_, Some(Handle::Level { .. })) => Err(format!("{id} ({kind}) starts at a level, not on or off")),
            (_, None) => Err(format!("{id} ({kind}) has no state to set")),
        }
    }
}

impl Design {
    /// The saved start of a part, or the usual one. `None` if nobody can change the part.
    pub(super) fn control(&self, id: &str) -> Option<Start> {
        let kind = component(self.parts.get(id)?).0;
        self.controls.get(id).copied().or_else(|| Start::default_for(kind))
    }

    /// Whether a part starts on, as a digital input sees it.
    pub(super) fn starts_on(&self, id: &str) -> bool {
        let middle = match self.parts.get(id).and_then(|kind| handle(component(kind).0)) {
            Some(Handle::Level { middle, .. }) => middle,
            _ => 0,
        };
        match self.control(id) {
            Some(Start::On(on)) => on,
            Some(Start::Level { start, .. }) => start > middle,
            None => false,
        }
    }
}

/// Whether a part of a described circuit visibly does something at this current.
pub fn part_active(component: &Value, amps: f64) -> bool {
    let value = Property::deserialize(&component["value"]).ok();
    component["kind"].as_str().is_some_and(|kind| active(kind, value.as_ref(), amps))
}

/// Shines, sounds, turns or attracts.
pub(super) fn active(kind: &str, value: Option<&Property>, amps: f64) -> bool {
    match (kind, value) {
        ("Buzzer", _) => amps >= 0.008,
        ("LED" | "RGB LED" | "Diode" | "Schottky diode" | "Zener diode", _) => amps > 1e-6,
        // A small motor needs about a volt to start.
        ("DC motor", Some(Property::Ohms(ohms))) => amps.abs() * f64::from(*ohms) >= 1.,
        // The coil of an energized relay.
        ("Relay", _) => amps > 1e-3,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
