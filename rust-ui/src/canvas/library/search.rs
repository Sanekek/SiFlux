//! The parts of the library by category, and finding one by its name, another word or a value.
use crate::canvas::{prefix, value::property};
use serde_json::Value;
use std::ops::Range;

#[derive(Debug)]
pub struct Part {
    pub kind: &'static str,
    /// Below the symbol in the grid.
    pub short: &'static str,
    /// Other words that find it.
    words: &'static str,
    pub about: &'static str,
}

const fn part(kind: &'static str, short: &'static str, words: &'static str, about: &'static str) -> Part {
    Part { kind, short, words, about }
}

pub const GROUPS: &[(&str, &[Part])] = &[
    (
        "Passive",
        &[
            part("Resistor", "Resistor", "ohm pull-up pull-down", "Limits current or divides a voltage."),
            part(
                "Capacitor",
                "Capacitor",
                "condenser farad decoupling",
                "Smooths a supply or sets a delay. Nonpolarized.",
            ),
            part("Inductor", "Inductor", "coil choke henry", "Resists changes in current."),
            part("Potentiometer", "Pot", "trimmer knob wiper", "Adjustable divider. W moves from 1 to 2."),
        ],
    ),
    (
        "Switches",
        &[
            part(
                "Pushbutton",
                "Pushbutton",
                "button btn key tactile momentary",
                "Connects A and B while pressed.",
            ),
            part("Switch", "Switch", "toggle spst latch", "Connects A and B until you open it."),
            part("Slide switch", "Slide", "spdt changeover", "Connects C to either 1 or 2."),
            part("Limit switch", "Limit", "endstop microswitch lever", "Closes while something pushes its lever."),
            part("Reed switch", "Reed", "magnet door", "Closes while a magnet is near."),
            part("Tilt switch", "Tilt", "ball angle", "Closes when it is tilted."),
        ],
    ),
    (
        "Diodes",
        &[
            part("LED", "LED", "light lamp indicator", "Lights from A to K. Needs a series resistor."),
            part(
                "RGB LED",
                "RGB LED",
                "color cathode",
                "Three LEDs with a common cathode. Use one resistor per color.",
            ),
            part("Diode", "Diode", "rectifier flyback", "Conducts from A to K only."),
            part("Schottky diode", "Schottky", "rectifier", "Like a diode, with a lower forward voltage."),
            part(
                "Zener diode",
                "Zener",
                "clamp regulator breakdown",
                "Conducts from K to A above its Zener voltage.",
            ),
        ],
    ),
    (
        "Sensors",
        &[
            part(
                "Photoresistor",
                "LDR",
                "ldr light photocell",
                "Resistance falls with light. Use it in a divider.",
            ),
            part(
                "Thermistor",
                "Thermistor",
                "ntc temperature heat",
                "NTC, B = 3950. Resistance falls as it warms. Use it in a divider.",
            ),
            part("Moisture sensor", "Moisture", "soil plant", "OUT is at VCC when dry and at GND when wet."),
            part("Water sensor", "Water", "level rain leak", "OUT rises from GND when dry to VCC when wet."),
            part("Motion sensor", "Motion", "presence", "PIR module. OUT is HIGH while something moves."),
            part(
                "Obstacle sensor",
                "Obstacle",
                "infrared proximity",
                "Infrared module. OUT is LOW while something is in front of it.",
            ),
            part("Touch sensor", "Touch", "capacitive", "OUT is HIGH while it is touched."),
            part(
                "Distance sensor",
                "Distance",
                "hc-sr04 ultrasonic range",
                "HC-SR04. Pulse TRIG, then time ECHO with pulseIn.",
            ),
        ],
    ),
    (
        "Outputs",
        &[
            part("Servo", "Servo", "motor arm", "Turns from 0 to 180° with the Servo library."),
            part(
                "DC motor",
                "DC motor",
                "fan pump",
                "Turns above about 1 V. Drive it through a relay, not a pin.",
            ),
            part("Buzzer", "Buzzer", "piezo beeper speaker sound", "Sounds during a run. 250 Ω load."),
            part("Relay", "Relay", "contact coil module", "HIGH on IN connects COM to NO, otherwise to NC."),
        ],
    ),
    (
        "Displays",
        &[
            part(
                "LED matrix",
                "Matrix",
                "max7219 dot display 8x8 8x32 32x8 fc-16 text scroll",
                "MAX7219 modules with 8×8 LEDs each, in one or more rows. The text is upright with the pins on the right.",
            ),
            part(
                "OLED display",
                "OLED",
                "ssd1306 i2c screen 128x64 0.96 inch graphic text",
                "128×64 dots with an SSD1306 on I2C. SDA and SCL go to A4 and A5 on an Uno, and to 20 and 21 on a Mega.",
            ),
            part(
                "LCD display",
                "LCD",
                "lcd1602 1602 16x2 character text i2c hd44780 pcf8574 liquidcrystal screen",
                "Two lines of 16 characters with an I2C adapter. SDA and SCL go to A4 and A5 on an Uno, and to 20 and 21 on a Mega.",
            ),
        ],
    ),
    (
        "Power",
        &[
            part("Battery", "Battery", "supply cell source", "Supplies the voltage you set."),
            part("Ground", "Ground", "0v earth", "Joins the GND of the board without a long wire."),
            part("Fuse", "Fuse", "protection", "Opens above its current rating."),
            part("Junction", "Junction", "node dot net", "Joins several wires at one point."),
        ],
    ),
];

/// Parts that only run on AVR boards.
pub fn avr_only(kind: &str) -> bool {
    matches!(kind, "Servo" | "Distance sensor" | "LED matrix" | "OLED display" | "LCD display")
}

pub struct Found {
    pub part: &'static Part,
    /// The value that was searched for.
    pub value: Option<Value>,
    /// The other word that matched.
    pub word: Option<&'static str>,
    /// The letters of the name that matched.
    pub mark: Range<usize>,
}

/// The value in a query, such as "10k" or "4.7 kΩ", and the words around it.
fn split(query: &str) -> (Vec<&str>, Option<String>) {
    let mut words: Vec<_> = query.split_whitespace().collect();
    let any = |found: &dyn Fn(&Part) -> bool| GROUPS.iter().flat_map(|(_, parts)| *parts).any(found);
    let known = |text: &str| any(&|part| property(part.kind).is_some_and(|q| q.read(text).is_ok()));
    // Some parts have a number for a name, such as 1602.
    let named = |text: &str| any(&|part| part.words.split(' ').any(|word| word == text));
    let start = words.iter().position(|word| word.starts_with(|c: char| c.is_ascii_digit() || c == '.'));
    let Some(at) = start else { return (words, None) };
    if let Some(unit) = words.get(at + 1) {
        let value = format!("{} {unit}", words[at]);
        if known(&value) {
            words.drain(at..at + 2);
            return (words, Some(value));
        }
    }
    let value = (known(words[at]) && !named(words[at])).then(|| words.remove(at).to_owned());
    (words, value)
}

/// Parts of a category, or of all of them, with the best match first.
pub fn search(query: &str, group: Option<usize>) -> Vec<Found> {
    let (mut words, value) = split(query);
    let led = property("LED");
    let color = words.iter().position(|word| led.as_ref().is_some_and(|q| q.read(word).is_ok()));
    let color = color.map(|at| words.remove(at));
    let bare = value.as_ref().is_some_and(|value| value.parse::<f64>().is_ok());
    let parts = GROUPS.iter().enumerate().filter(|(i, _)| group.is_none_or(|group| group == *i));
    let mut found: Vec<_> = parts
        .flat_map(|(_, (_, parts))| *parts)
        .filter_map(|part| {
            let value = match (&value, color) {
                (None, None) => None,
                (Some(value), None) => {
                    let q = property(part.kind)?;
                    // A number alone means ohms, and nobody looks for a motor by its winding.
                    if words.is_empty() && (bare && q.label != "Resistance" || part.kind == "DC motor") {
                        return None;
                    }
                    Some(q.read(value).ok()?)
                }
                (None, Some(color)) if part.kind == "LED" => Some(led.as_ref()?.read(color).ok()?),
                _ => return None,
            };
            let name = part.kind.to_ascii_lowercase();
            let starts = |word: &str| {
                name.match_indices(word).map(|(at, _)| at).find(|&at| at == 0 || name.as_bytes()[at - 1] == b' ')
            };
            let mut found = Found { part, value, word: None, mark: 0..0 };
            let mut score = 0;
            for word in &words {
                let word = word.to_ascii_lowercase();
                let inside = || name.find(&word).filter(|_| word.len() > 2);
                if let Some(at) = starts(&word) {
                    score += if at == 0 { 0 } else { 2 };
                    found.mark = at..at + word.len();
                } else if prefix(part.kind).eq_ignore_ascii_case(&word) {
                    score += 1;
                } else if let Some(other) = part.words.split(' ').find(|other| other.starts_with(&word)) {
                    score += 3;
                    found.word = Some(other);
                } else {
                    let at = inside()?;
                    score += 4;
                    found.mark = at..at + word.len();
                }
            }
            Some((score, found))
        })
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found.into_iter().map(|(_, found)| found).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shown(query: &str) -> Vec<String> {
        let name = |found: Found| match found.value {
            Some(value) => {
                let value = property(found.part.kind).unwrap().display(&json!({"value":value}));
                format!("{} {value}", found.part.kind)
            }
            None => found.part.kind.to_owned(),
        };
        search(query, None).into_iter().map(name).collect()
    }

    #[test]
    fn a_value_finds_the_parts_that_can_have_it() {
        let ohms =
            |v: &str| ["Resistor", "Potentiometer", "Photoresistor", "Thermistor"].map(|k| format!("{k} {v}"));
        for query in ["10k", "10 k", "10K", "10 kΩ", "10kohm", "10000"] {
            assert_eq!(shown(query), ohms("10 kΩ"), "{query}");
        }
        assert_eq!(shown("1M"), ohms("1 MΩ"));
        for query in ["100nF", "100 nf", ".1uF", "cap 100n", "100n cap"] {
            assert_eq!(shown(query), ["Capacitor 100 nF"], "{query}");
        }
        assert_eq!(shown("100n"), ["Capacitor 100 nF", "Inductor 100 nH"]);
        assert_eq!(shown("12v"), ["Zener diode 12 V", "Battery 12 V"]);
        assert_eq!(shown("500 mA"), ["Fuse 500 mA"]);
        assert_eq!(shown("motor 10"), ["DC motor 10 Ω"]);
        assert_eq!(shown("r 4.7k")[0], "Resistor 4.7 kΩ");
        assert_eq!(shown("c 100n")[0], "Capacitor 100 nF");
        assert_eq!(shown("2x4"), ["LED matrix 2x4"]);
        assert_eq!(shown("matrix 1x1"), ["LED matrix 1x1"]);
        // These are LEDs, not modules.
        assert_eq!(shown("8x8"), ["LED matrix"]);
        assert_eq!(shown("8x32 matrix"), ["LED matrix"]);
        assert_eq!(shown("0x3d"), ["OLED display 0x3D", "LCD display 0x3D"]);
        assert_eq!(shown("0x27"), ["LCD display 0x27"]);
        assert_eq!(shown("1602"), ["LCD display"]);
        assert_eq!(shown("1602 ohm"), ohms("1.602 kΩ"));
        assert_eq!(shown("green led"), ["LED Green"]);
        assert_eq!(shown("BLUE"), ["LED Blue"]);
        for query in ["0k", "1.2.3", "10 parsecs", "led 10k", "99999999999999999999k", "relay red"] {
            assert!(shown(query).is_empty(), "{query}");
        }
    }

    #[test]
    fn names_come_before_other_words() {
        for (query, first) in [
            ("led", "LED"),
            ("sw", "Switch"),
            ("rv", "Potentiometer"),
            ("pot", "Potentiometer"),
            ("ldr", "Photoresistor"),
            ("LIGHT", "LED"),
            ("ntc", "Thermistor"),
            ("pir", "Motion sensor"),
            ("hc-sr04", "Distance sensor"),
            ("btn", "Pushbutton"),
            ("max7219", "LED matrix"),
            ("matrix", "LED matrix"),
            ("ssd1306", "OLED display"),
            ("oled", "OLED display"),
            ("1602", "LCD display"),
            ("lcd", "LCD display"),
            ("gnd", "Ground"),
            ("tor", "Resistor"),
        ] {
            assert_eq!(shown(query)[0], first, "{query}");
        }
        assert_eq!(shown("sensor").len(), 6);
        assert_eq!(shown("dist sens"), ["Distance sensor"]);
        assert!(shown("Ω µ ß").is_empty());
        let found = search("sens", None);
        assert_eq!(&found[0].part.kind[found[0].mark.clone()], "sens");
        assert_eq!(search("ldr", None)[0].word, Some("ldr"));
        assert_eq!(search("  ", Some(1)).len(), 6);
        assert!(search("led", Some(1)).is_empty());
    }

    #[test]
    fn the_library_has_every_part_of_the_engine() {
        let graph = crate::project::Project::new("Circuit").graph.unwrap();
        let canvas = crate::canvas::Canvas::load(&graph).unwrap();
        let mut kinds: Vec<_> = GROUPS.iter().flat_map(|(_, parts)| *parts).map(|part| part.kind).collect();
        kinds.sort_unstable();
        let engine: Vec<_> = canvas.info["library"].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(kinds, engine);
    }
}
