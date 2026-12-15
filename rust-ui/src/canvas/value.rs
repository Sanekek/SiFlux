//! Circuit properties use integer base units throughout, including while
//! parsing decimal SI prefixes. Never silently round a fractional base unit.
use serde_json::{Value, json};

pub struct Property {
    key: &'static str,
    pub label: &'static str,
    units: &'static [&'static str],
    pub presets: &'static [&'static str],
}
pub fn property(kind: &str) -> Option<Property> {
    let (key, label, units, presets): (_, _, &[_], &[_]) = match kind {
        "Resistor" | "Potentiometer" | "Photoresistor" => (
            "ohms",
            "Resistance",
            &["Ω", "kΩ", "MΩ", "GΩ"],
            &[
                "100 Ω", "220 Ω", "330 Ω", "470 Ω", "1 kΩ", "4.7 kΩ", "10 kΩ", "100 kΩ", "1 MΩ",
            ],
        ),
        "Capacitor" => (
            "picofarads",
            "Capacitance",
            &["pF", "nF", "µF", "mF"],
            &["22 pF", "10 nF", "100 nF", "1 µF", "10 µF", "100 µF"],
        ),
        "Inductor" => (
            "nanohenries",
            "Inductance",
            &["nH", "µH", "mH", "H"],
            &["1 µH", "10 µH", "100 µH", "1 mH", "10 mH"],
        ),
        "Battery" => (
            "millivolts",
            "Voltage",
            &["mV", "V"],
            &["1.5 V", "3.3 V", "5 V", "9 V", "12 V"],
        ),
        "Fuse" => (
            "milliamps",
            "Current rating",
            &["mA", "A"],
            &["100 mA", "250 mA", "500 mA", "1 A", "2 A"],
        ),
        "LED" => (
            "color",
            "Color",
            &[],
            &["Red", "Green", "Blue", "Amber", "White"],
        ),
        _ => return None,
    };
    Some(Property {
        key,
        label,
        units,
        presets,
    })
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
        let (number, suffix) = s.split_at(
            s.find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(s.len()),
        );
        let suffix = suffix.trim().replace(['μ', 'u'], "µ");
        let unit = match (self.key, suffix.as_str()) {
            ("ohms", "K" | "KΩ" | "k") => "kΩ",
            ("ohms", "M") => "MΩ",
            ("ohms", "G") => "GΩ",
            (_, "") => self.units[0],
            (_, u) => u,
        };
        let index = self.units.iter().position(|&u| u == unit)?;
        let (whole, frac) = number.split_once('.').unwrap_or((number, ""));
        let digits = frac.trim_end_matches('0');
        if number.ends_with('.') || digits.len() > 3 * index || digits.contains('.') {
            return None;
        }
        let n = format!("{whole}{digits}")
            .parse::<u64>()
            .ok()?
            .checked_mul(10u64.pow((3 * index - digits.len()) as u32))?;
        (1..=1_000_000_000)
            .contains(&n)
            .then_some((n, index, suffix.is_empty()))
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
        self.parse(s)
            .map(|(n, _, _)| json!({(self.key):n}))
            .ok_or_else(|| {
                format!(
                    "Use 1–1,000,000,000 whole {} or an equivalent value such as {}.",
                    self.units[0], self.presets[2]
                )
            })
    }
    pub fn hint(&self, s: &str) -> String {
        let Some((n, i, bare)) = self.parse(s) else {
            return String::new();
        };
        let mut hint = if bare {
            format!(" {}", self.units[0])
        } else {
            String::new()
        };
        if i != self.scaled(n) {
            hint += &format!(" -> {}", self.format(n));
        }
        hint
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
    for s in [
        "0",
        "1.2",
        "0.0009k",
        "4..0",
        "-5",
        "1e2",
        "9 V",
        "1000000001",
        "9000000000000000000G",
    ] {
        assert!(r.read(s).is_err(), "{s}");
    }
    assert_eq!(r.hint("4700"), " Ω -> 4.7 kΩ");
    assert_eq!(r.hint("0.001 MΩ"), " -> 1 kΩ");
    assert_eq!(property("Capacitor").unwrap().hint("2200"), " pF -> 2.2 nF");
    assert_eq!(
        property("Inductor").unwrap().read("1.23uH").unwrap(),
        json!({"nanohenries":1230})
    );
    for kind in [
        "LED",
        "Resistor",
        "Capacitor",
        "Inductor",
        "Battery",
        "Fuse",
    ] {
        let p = property(kind).unwrap();
        for s in p.presets {
            assert_eq!(p.display(&json!({"value":p.read(s).unwrap()})), *s);
        }
    }
}
