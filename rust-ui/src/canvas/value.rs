//! Circuit properties use integer base units throughout, including while
//! parsing decimal SI prefixes. Never silently round a fractional base unit.
use super::symbol::{LCD, OLED};
use embedded_lab::desktop::{Grid, i2c_address};
use serde_json::{Value, json};

pub struct Property {
    kind: String,
    key: &'static str,
    pub label: &'static str,
    units: &'static [&'static str],
    pub presets: &'static [&'static str],
}
pub fn property(kind: &str) -> Option<Property> {
    let (key, label, units, presets): (_, _, &[_], &[_]) = match kind {
        "DC motor" => ("ohms", "Winding", &["Ω", "kΩ"], &["5 Ω", "10 Ω", "30 Ω", "100 Ω"]),
        "Resistor" | "Potentiometer" | "Photoresistor" | "Thermistor" => (
            "ohms",
            "Resistance",
            &["Ω", "kΩ", "MΩ", "GΩ"],
            &["100 Ω", "220 Ω", "330 Ω", "470 Ω", "1 kΩ", "4.7 kΩ", "10 kΩ", "100 kΩ", "1 MΩ"],
        ),
        "Capacitor" => (
            "picofarads",
            "Capacitance",
            &["pF", "nF", "µF", "mF"],
            &["22 pF", "10 nF", "100 nF", "1 µF", "10 µF", "100 µF"],
        ),
        "Inductor" => {
            ("nanohenries", "Inductance", &["nH", "µH", "mH", "H"], &["1 µH", "10 µH", "100 µH", "1 mH", "10 mH"])
        }
        "Battery" => ("millivolts", "Voltage", &["mV", "V"], &["1.5 V", "3.3 V", "5 V", "9 V", "12 V"]),
        "Zener diode" => {
            ("millivolts", "Zener voltage", &["mV", "V"], &["3.3 V", "5.1 V", "6.2 V", "9.1 V", "12 V"])
        }
        "Fuse" => ("milliamps", "Current rating", &["mA", "A"], &["100 mA", "250 mA", "500 mA", "1 A", "2 A"]),
        "LED matrix" => ("grid", "Modules", &[], &["1x1", "1x4", "1x8", "2x4", "4x2", "4x4"]),
        OLED => ("address", "I2C address", &[], &["0x3C", "0x3D"]),
        LCD => ("address", "I2C address", &[], &["0x27", "0x3F"]),
        "LED" => ("color", "Color", &[], &["Red", "Green", "Blue", "Amber", "White"]),
        _ => return None,
    };
    Some(Property { kind: kind.into(), key, label, units, presets })
}
/// The modules of an LED matrix with this value.
pub fn grid(value: Option<&Value>) -> Option<Grid> {
    value?["grid"].as_str()?.parse().ok()
}
impl Property {
    fn scaled(&self, n: u64) -> usize {
        (n.max(1).ilog10() as usize / 3).min(self.units.len() - 1)
    }
    fn format(&self, n: u64) -> String {
        let i = self.scaled(n);
        format!("{} {}", n as f64 / 1000_f64.powi(i as i32), self.units[i])
    }
    fn parse(&self, s: &str) -> Option<(u64, usize, bool)> {
        if self.units.is_empty() {
            return None;
        }
        let s = s.trim();
        let (number, suffix) = s.split_at(s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len()));
        let mut suffix = suffix.trim().replace(['μ', 'u'], "µ").replace("ohms", "Ω").replace("ohm", "Ω");
        // "5v" and "100nf" are clear enough.
        let base = self.units[0].chars().last()?;
        if suffix.chars().last().is_some_and(|c| c.eq_ignore_ascii_case(&base)) {
            suffix.pop();
            suffix.push(base);
        }
        let unit = match (self.key, suffix.as_str()) {
            ("ohms", "K" | "KΩ" | "k") => "kΩ",
            ("ohms", "M") => "MΩ",
            ("ohms", "G") => "GΩ",
            (_, "") => self.units[0],
            (_, u) => u,
        };
        // The prefix alone is enough too, as in "100n".
        let index = self.units.iter().position(|&u| u == unit || u.strip_suffix(base) == Some(unit))?;
        let (whole, frac) = number.split_once('.').unwrap_or((number, ""));
        let digits = frac.trim_end_matches('0');
        if number.ends_with('.') || digits.len() > 3 * index || digits.contains('.') {
            return None;
        }
        let n = format!("{whole}{digits}")
            .parse::<u64>()
            .ok()?
            .checked_mul(10u64.pow((3 * index - digits.len()) as u32))?;
        (1..=1_000_000_000).contains(&n).then_some((n, index, suffix.is_empty()))
    }
    pub fn read(&self, s: &str) -> Result<Value, String> {
        if self.key == "color" {
            let color = s.trim().to_ascii_lowercase();
            return self
                .presets
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&color))
                .then(|| json!({"color":color}))
                .ok_or_else(|| "Choose Red, Green, Blue, Amber or White.".into());
        }
        if self.key == "address" {
            return i2c_address(&self.kind, s).map(|address| json!({"address":address}));
        }
        if self.key == "grid" {
            return s.parse::<Grid>().map(|grid| json!({"grid":grid}));
        }
        self.parse(s).map(|(n, _, _)| json!({(self.key):n})).ok_or_else(|| {
            format!(
                "Use 1–1,000,000,000 whole {} or an equivalent value such as {}.",
                self.units[0], self.presets[2]
            )
        })
    }
    /// The unit that a number without one gets.
    pub fn implied_unit(&self, s: &str) -> Option<&'static str> {
        self.parse(s).filter(|&(_, _, bare)| bare).map(|_| self.units[0])
    }
    /// The same value in the unit that suits its size, if it has another one.
    pub fn converted(&self, s: &str) -> Option<String> {
        self.parse(s).filter(|&(n, i, _)| i != self.scaled(n)).map(|(n, ..)| self.format(n))
    }
    pub fn display(&self, component: &Value) -> String {
        let value = &component["value"][self.key];
        if self.key == "color" {
            self.presets
                .iter()
                .find(|s| s.eq_ignore_ascii_case(value.as_str().unwrap_or_default()))
                .copied()
                .unwrap_or_default()
                .to_owned()
        } else if self.key == "address" {
            value.as_str().unwrap_or_default().to_owned()
        } else if self.key == "grid" {
            // A map would be too long.
            grid(Some(&component["value"])).map_or_else(String::new, |grid| match grid.size() {
                _ if grid.rows().is_some() => grid.to_string(),
                Some((rows, columns)) => format!("{rows}x{columns} custom"),
                None => "custom".into(),
            })
        } else {
            value.as_u64().map(|n| self.format(n)).unwrap_or_default()
        }
    }
}
#[test]
fn exact_si_values_and_noneditable_hints() {
    let r = property("Resistor").unwrap();
    for s in ["4.7k", "4700", "4.7000 KΩ", ".0047 MΩ"] {
        assert_eq!(r.read(s).unwrap(), json!({"ohms":4700}));
    }
    for s in ["0", "1.2", "0.0009k", "4..0", "-5", "1e2", "9 V", "1000000001", "9000000000000000000G"] {
        assert!(r.read(s).is_err(), "{s}");
    }
    for (s, unit, converted) in [
        ("4700", Some("Ω"), Some("4.7 kΩ")),
        ("0.001 MΩ", None, Some("1 kΩ")),
        ("470", Some("Ω"), None),
        ("4.7k", None, None),
        ("4.7 q", None, None),
    ] {
        assert_eq!((r.implied_unit(s), r.converted(s).as_deref()), (unit, converted), "{s}");
    }
    for (kind, short, full) in [
        ("Capacitor", "100n", "100 nF"),
        ("Capacitor", ".1uf", "100 nF"),
        ("Inductor", "10u", "10 µH"),
        ("Battery", "5v", "5 V"),
        ("Fuse", "500m", "500 mA"),
        ("Resistor", "47kohm", "47 kΩ"),
    ] {
        let q = property(kind).unwrap();
        assert_eq!(q.read(short).unwrap(), q.read(full).unwrap(), "{short}");
    }
    for (kind, s) in [("Capacitor", "10k"), ("Resistor", "10m"), ("Battery", "5 Ω"), ("Capacitor", "10 n F")] {
        assert!(property(kind).unwrap().read(s).is_err(), "{s}");
    }
    let matrix = property("LED matrix").unwrap();
    for (s, grid) in [("1x4", "1x4"), (" 4 X 2 ", "4x2"), ("2×4 snake", "2x4 snake")] {
        assert_eq!(matrix.read(s).unwrap(), json!({"grid":grid}), "{s}");
    }
    for (map, shown) in [("0 1", "1x2 custom"), ("1 . / . 0", "custom"), ("1 0", "1x2")] {
        assert_eq!(matrix.display(&json!({"value":matrix.read(map).unwrap()})), shown);
    }
    for s in ["4", "", "8x8", "0x1", "4 modules", "0 0"] {
        assert!(matrix.read(s).is_err(), "{s}");
    }
    let oled = property("OLED display").unwrap();
    assert_eq!(oled.read(" 0x3d ").unwrap(), json!({"address":"0x3D"}));
    assert!(oled.read("0x78").unwrap_err().contains("have 0x3C"));
    let lcd = property("LCD display").unwrap();
    assert_eq!(lcd.read("0x20").unwrap(), json!({"address":"0x20"}));
    assert!(lcd.read("0x4e").unwrap_err().contains("0x27 or 0x3F"));
    assert!(lcd.read("27").unwrap_err().contains("like 0x3C"));
    assert_eq!(property("Capacitor").unwrap().converted("2200").unwrap(), "2.2 nF");
    assert_eq!(property("Inductor").unwrap().read("1.23uH").unwrap(), json!({"nanohenries":1230}));
    for kind in [
        "LED",
        "LED matrix",
        "OLED display",
        "LCD display",
        "Resistor",
        "Capacitor",
        "Inductor",
        "Battery",
        "Fuse",
        "Thermistor",
        "DC motor",
        "Zener diode",
    ] {
        let p = property(kind).unwrap();
        for s in p.presets {
            assert_eq!(p.display(&json!({"value":p.read(s).unwrap()})), *s);
        }
    }
}
