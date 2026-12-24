//! Finds the pins that a sketch names. It reads the text only, so what is worked out while the sketch runs
//! stays unknown.
use super::{
    syntax::{Kind, Syntax, Token},
    text::is_word,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

/// Calls with pins, and which of their arguments are pins.
const CALLS: &[(&str, &[usize])] = &[
    ("analogRead", &[0]),
    ("analogReadMilliVolts", &[0]),
    ("analogWrite", &[0]),
    ("attach", &[0]),
    ("dacWrite", &[0]),
    ("digitalPinToInterrupt", &[0]),
    ("digitalRead", &[0]),
    ("digitalWrite", &[0]),
    ("gpio_get_level", &[0]),
    ("gpio_set_direction", &[0]),
    ("gpio_set_level", &[0]),
    ("ledcAttach", &[0]),
    ("ledcAttachPin", &[0]),
    ("noTone", &[0]),
    ("pinMode", &[0]),
    ("pulseIn", &[0]),
    ("pulseInLong", &[0]),
    ("shiftIn", &[0, 1]),
    ("shiftOut", &[0, 1]),
    ("tone", &[0]),
    ("touchRead", &[0]),
];
/// Types of common libraries that take pins when a variable is made.
const TYPES: &[(&str, &[usize])] = &[
    ("AccelStepper", &[1, 2, 3, 4]),
    ("Adafruit_NeoPixel", &[1]),
    ("CapacitiveSensor", &[0, 1]),
    ("DHT", &[0]),
    ("Encoder", &[0, 1]),
    ("LiquidCrystal", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
    ("NewPing", &[0, 1]),
    ("OneWire", &[0]),
    ("SoftwareSerial", &[0, 1]),
    ("Stepper", &[1, 2, 3, 4]),
];
/// Names can stand for other names, but not in a circle.
const DEPTH: usize = 4;

/// Something in a file and its place.
type Written = (Range<usize>, String);

/// What one file says about pins.
#[derive(Default)]
struct Scan {
    /// Names and the values they start with, each with its place.
    values: Vec<(String, Vec<Written>)>,
    /// Names that get another value later.
    changed: BTreeSet<String>,
    /// Names in the place of a pin.
    named: BTreeSet<String>,
    /// Numbers and constants in the place of a pin.
    written: Vec<Written>,
    /// All names, so that uses are found without reading the text again.
    names: Vec<Written>,
}

/// The arguments in brackets, without blanks around them and comments before them.
fn arguments(text: &str, syntax: &Syntax, open: usize) -> Vec<Range<usize>> {
    let Ok(pair) = syntax.pairs.binary_search_by_key(&open, |pair| pair.0) else { return Vec::new() };
    let close = syntax.pairs[pair].1;
    let mut parts = vec![];
    let (mut start, mut at, mut depth) = (open + 1, open + 1, 0);
    let mut add = |range: Range<usize>| {
        let skip = |from: usize| range.end - text[from..range.end].trim_start().len();
        let mut from = skip(range.start);
        for token in syntax.within(&range) {
            if token.kind != Kind::Comment || token.range.start != from || token.range.end > range.end {
                break;
            }
            from = skip(token.range.end);
        }
        parts.push(from..from + text[from..range.end].trim_end().len());
    };
    let mut tokens = syntax.within(&(open + 1..close)).iter().peekable();
    while at < close {
        if let Some(token) = tokens.next_if(|token| token.range.start <= at) {
            at = token.range.end.max(at);
            continue;
        }
        match text.as_bytes()[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                add(start..at);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    add(start..close);
    parts
}

impl Scan {
    fn new(text: &str, syntax: &Syntax) -> Self {
        let mut scan = Self::default();
        let tokens: Vec<&Token> = syntax.tokens.iter().filter(|t| t.kind != Kind::Comment).collect();
        let word = |token: &Token| &text[token.range.clone()];
        // Signs between two pieces, without blanks and comments.
        let signs = |from: usize, to: usize| {
            let mut out = String::new();
            let mut at = from;
            for comment in syntax.within(&(from..to)).iter().filter(|t| t.kind == Kind::Comment) {
                out.push_str(&text[at..comment.range.start.max(at)]);
                at = comment.range.end.min(to);
            }
            out.push_str(&text[at..to]);
            out.retain(|c| !c.is_whitespace());
            out
        };
        let after = |i: usize| signs(tokens[i].range.end, tokens.get(i + 1).map_or(text.len(), |t| t.range.start));
        let before = |i: usize| signs(if i == 0 { 0 } else { tokens[i - 1].range.end }, tokens[i].range.start);
        let is_name = |token: &Token| matches!(token.kind, Kind::Name | Kind::Call | Kind::Constant);
        let is_value = |token: &Token| is_name(token) || token.kind == Kind::Number;
        let value = |i: usize| (tokens[i].range.clone(), word(tokens[i]).to_owned());

        for (i, token) in tokens.iter().enumerate().filter(|(_, token)| is_name(token)) {
            let name = word(token);
            let (left, right) = (before(i), after(i));
            if left.ends_with('.') || left.ends_with("->") || left.ends_with("::") {
                // Another thing with the same name. The call can still take a pin.
            } else {
                scan.names.push((token.range.clone(), name.into()));
            }
            // `#define LED 13`, but not a macro with arguments.
            let line = |from: usize| from + text[from..].find('\n').unwrap_or(text.len() - from);
            if i > 0 && tokens[i - 1].kind == Kind::Directive {
                let define = word(tokens[i - 1]).trim_start_matches('#').trim() == "define" && left.is_empty();
                let end = line(token.range.end);
                let plain = !text[token.range.end..].starts_with('(') && matches!(right.as_str(), "" | "(");
                let only = tokens.get(i + 2).is_none_or(|next| next.range.start >= end);
                if define && plain && only && tokens.get(i + 1).is_some_and(|v| v.range.end <= end && is_value(v))
                {
                    scan.values.push((name.into(), vec![value(i + 1)]));
                }
                continue;
            }
            // `int led = 13;`, `int led{13};`, an entry of an enum, or a list of pins.
            let typed = i > 0
                && left.is_empty()
                && matches!(tokens[i - 1].kind, Kind::Type | Kind::Keyword | Kind::Name)
                && !matches!(word(tokens[i - 1]), "return" | "else" | "case");
            let next = |i: usize| tokens.get(i + 1).is_some_and(|token| is_value(token));
            if matches!(right.as_str(), "=" | "{") && next(i) && matches!(token.kind, Kind::Name | Kind::Constant)
            {
                let end = after(i + 1);
                let entry = left.ends_with('{') && end.starts_with([',', '}']);
                let ends = end.starts_with(if right == "=" { &[';', ',', '}'][..] } else { &['}'][..] });
                if ends && (typed || entry || left == ",") {
                    scan.values.push((name.into(), vec![value(i + 1)]));
                    continue;
                }
            }
            if typed && right.starts_with('[') {
                let sized = !right.contains(']');
                let first = if sized { i + 1 } else { i };
                let opens = if sized { tokens.get(first).map(|_| after(first)) } else { Some(right.clone()) };
                if opens.is_some_and(|signs| matches!(signs.as_str(), "[]={" | "]={" | "[]{" | "]{")) {
                    let mut list = Vec::new();
                    let mut at = first + 1;
                    while tokens.get(at).is_some_and(|token| is_value(token)) {
                        list.push(value(at));
                        let signs = after(at);
                        if signs.starts_with('}') || signs.starts_with(",}") {
                            scan.values.push((name.into(), std::mem::take(&mut list)));
                            break;
                        }
                        if signs != "," {
                            break;
                        }
                        at += 1;
                    }
                }
                continue;
            }
            let assigned = right.starts_with('=') && !right.starts_with("==")
                || ["+=", "-=", "++", "--", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>="]
                    .iter()
                    .any(|sign| right.starts_with(sign))
                || left.ends_with("++")
                || left.ends_with("--");
            if assigned {
                scan.changed.insert(name.into());
            }

            let open = text[token.range.end..].find(|c: char| !c.is_whitespace()).map(|at| token.range.end + at);
            let Some(open) = open.filter(|at| text[*at..].starts_with('(')) else { continue };
            let known = |list: &'static [(&str, &[usize])], name: &str| {
                list.iter().find(|(known, _)| *known == name).map(|(_, pins)| *pins)
            };
            let made = (i > 0 && left.is_empty()).then(|| known(TYPES, word(tokens[i - 1]))).flatten();
            let Some(pins) = known(CALLS, name).or(made).or_else(|| known(TYPES, name)) else { continue };
            for (_, part) in
                arguments(text, syntax, open).into_iter().enumerate().filter(|(i, _)| pins.contains(i))
            {
                let written = &text[part.clone()];
                // An entry of a list is a pin like the others in it.
                let name = written.split_once('[').map_or(written, |(name, _)| name.trim_end());
                if name.is_empty() || !name.chars().all(is_word) {
                    continue;
                }
                if is_pin(name) {
                    scan.written.push((part.start..part.start + name.len(), name.into()));
                } else {
                    scan.named.insert(name.into());
                }
            }
        }
        scan
    }
}

/// Whether this is a pin by itself.
fn is_pin(written: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    digits(written)
        || written == "LED_BUILTIN"
        || written.strip_prefix('A').is_some_and(digits)
        || written.strip_prefix("GPIO_NUM_").is_some_and(digits)
}

/// Whether some boards bring this name along for the pin beside which it is printed. On all others, and
/// where a sketch gives it a value itself, it is a name like any other.
fn is_printed(name: &str) -> bool {
    let numbered = |rest: &str| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    matches!(name, "RX" | "TX") || name.strip_prefix('D').is_some_and(numbered)
}

/// The pins that the files of a sketch name.
#[derive(Default)]
pub struct Pins {
    files: BTreeMap<String, (String, Scan)>,
}

impl Pins {
    /// Read the files that changed.
    pub fn read<'a>(&mut self, files: impl Iterator<Item = (&'a String, &'a String)>) {
        let mut old = std::mem::take(&mut self.files);
        for (name, text) in files {
            let known = old.remove(name).filter(|(before, _)| before == text);
            let known = known.unwrap_or_else(|| (text.clone(), Scan::new(text, &Syntax::new(text))));
            self.files.insert(name.clone(), known);
        }
    }

    fn values(&self, name: &str) -> Option<&[Written]> {
        let scans = || self.files.values().map(|(_, scan)| scan);
        if scans().any(|scan| scan.changed.contains(name)) {
            return None;
        }
        let mut all = scans().flat_map(|scan| &scan.values).filter(|(known, _)| known == name);
        let first = &all.next()?.1;
        let written = |list: &[Written]| list.iter().map(|(_, w)| w.clone()).collect::<Vec<_>>();
        // Two different values, such as one for each board, leave it open.
        all.all(|(_, other)| written(other) == written(first)).then_some(first)
    }

    fn resolve(&self, name: &str, depth: usize) -> Vec<String> {
        if is_pin(name) {
            return vec![name.into()];
        }
        let Some(values) = self.values(name).filter(|_| depth < DEPTH) else {
            let known =
                |scan: &Scan| scan.changed.contains(name) || scan.values.iter().any(|(known, _)| known == name);
            let brought = is_printed(name) && !self.files.values().any(|(_, scan)| known(scan));
            return if brought { vec![name.into()] } else { Vec::new() };
        };
        values.iter().flat_map(|(_, value)| self.resolve(value, depth + 1)).collect()
    }

    /// Whether a name stands for a pin and not for some other number.
    fn is_used(&self, name: &str) -> bool {
        let scans = || self.files.values().map(|(_, scan)| scan);
        name.to_ascii_lowercase().contains("pin")
            || scans().any(|scan| scan.named.contains(name))
            // Another name for it is used as a pin.
            || scans().flat_map(|scan| &scan.values).any(|(other, values)| {
                values.iter().any(|(_, value)| value == name)
                    && (other.to_ascii_lowercase().contains("pin") || scans().any(|s| s.named.contains(other)))
            })
            || self.values(name).is_some_and(|values| {
                values.iter().any(|(_, value)| is_pin(value) && !value.starts_with(|c: char| c.is_ascii_digit()))
            })
    }

    /// The places in a file that mean pins, in order, and the pins as they are written.
    pub fn uses(&self, file: &str) -> Vec<(Range<usize>, Vec<String>)> {
        let Some((_, scan)) = self.files.get(file) else { return Vec::new() };
        let mut known: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut found: BTreeMap<usize, (Range<usize>, Vec<String>)> = BTreeMap::new();
        for (range, name) in &scan.names {
            let pins = known.entry(name).or_insert_with(|| {
                let pins = self.resolve(name, 0);
                if is_pin(name) || self.is_used(name) { pins } else { Vec::new() }
            });
            if !pins.is_empty() {
                found.insert(range.start, (range.clone(), pins.clone()));
            }
        }
        for (range, pin) in &scan.written {
            found.insert(range.start, (range.clone(), vec![pin.clone()]));
        }
        // The number behind a name is the pin as well.
        for (name, values) in &scan.values {
            if known.get(name.as_str()).is_some_and(|pins| !pins.is_empty()) {
                for (range, value) in values.iter().filter(|(_, value)| is_pin(value)) {
                    found.insert(range.start, (range.clone(), vec![value.clone()]));
                }
            }
        }
        found.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every use as `text=pins`.
    fn uses(files: &[(&str, &str)]) -> Vec<String> {
        let files: Vec<_> = files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect();
        let mut pins = Pins::default();
        pins.read(files.iter().map(|(name, text)| (name, text)));
        let (name, text) = &files[0];
        pins.uses(name).into_iter().map(|(at, pins)| format!("{}={}", &text[at], pins.join("+"))).collect()
    }

    #[test]
    fn names_and_numbers_in_the_place_of_a_pin() {
        let code = "\
#define LED 13 // the lamp
#define BUTTON (2)
const int RELAY = LED_BUILTIN;
constexpr uint8_t dial{A0};
int count = 8, µled = 5;
enum { RED = 9, GREEN = 10 };
void setup() {
  pinMode(LED, OUTPUT);
  pinMode( /* in */ BUTTON , INPUT_PULLUP);
  digitalWrite(7, count > 3);
  digitalWrite(µled, LOW); analogWrite(RED, 10);
  attachInterrupt(digitalPinToInterrupt(3), f, RISING);
  delay(13);
}";
        assert_eq!(
            uses(&[("a.ino", code)]),
            [
                "LED=13",
                "13=13",
                "BUTTON=2",
                "2=2",
                "RELAY=LED_BUILTIN",
                "LED_BUILTIN=LED_BUILTIN",
                "dial=A0",
                "A0=A0",
                "µled=5",
                "5=5",
                "RED=9",
                "9=9",
                "LED=13",
                "BUTTON=2",
                "7=7",
                "µled=5",
                "RED=9",
                "3=3"
            ]
        );
    }

    #[test]
    fn lists_libraries_and_other_files() {
        let main = "\
#include \"pins.h\"
const int rows[] = {4, 5, KEY};
const byte cols[2] = { 6, 7 };
int speeds[] = {1, 2, 3};
Servo arm;
LiquidCrystal lcd(12, RS);
void setup() { arm.attach(SERVO); }
void loop() { digitalRead(rows[i]); pinMode(cols[0], INPUT); lcd.print(speeds[1]); }";
        let pins = "#pragma once\n#define SERVO SERVO_PIN\n#define SERVO_PIN 11\nconst int KEY = 8, RS = 2;\n";
        assert_eq!(
            uses(&[("a.ino", main), ("pins.h", pins)]),
            [
                "rows=4+5+8",
                "4=4",
                "5=5",
                "KEY=8",
                "cols=6+7",
                "6=6",
                "7=7",
                "12=12",
                "RS=2",
                "SERVO=11",
                "rows=4+5+8",
                "cols=6+7"
            ]
        );
        assert_eq!(
            uses(&[("pins.h", pins), ("a.ino", main)]),
            ["SERVO=11", "SERVO_PIN=11", "SERVO_PIN=11", "11=11", "KEY=8", "8=8", "RS=2", "2=2"]
        );
    }

    #[test]
    fn printed_names_are_pins_unless_the_sketch_says_otherwise() {
        let code = "const int LED = D4;\nvoid setup() { pinMode(D1, OUTPUT); pinMode(LED, OUTPUT); }";
        assert_eq!(uses(&[("a.ino", code)]), ["LED=D4", "D4=D4", "D1=D1", "LED=D4"]);
        assert_eq!(uses(&[("a.ino", "SoftwareSerial s(RX, TX);")]), ["RX=RX", "TX=TX"]);
        let own = "#define RX 10\n#define D4 7\nSoftwareSerial s(RX, D4);";
        assert_eq!(uses(&[("a.ino", own)]), ["RX=10", "10=10", "D4=7", "7=7", "RX=10", "D4=7"]);
        for unknown in [
            "int D1 = 4; void loop() { digitalWrite(D1, 1); D1 = 5; }",
            "int count = D1;",
            "void loop() { digitalWrite(Dx, 1); digitalWrite(D, 1); }",
        ] {
            assert_eq!(uses(&[("a.ino", unknown)]), [""; 0], "{unknown}");
        }
    }

    #[test]
    fn what_is_not_certain_is_left_out() {
        for code in [
            // It gets other values.
            "int led = 2; void loop() { digitalWrite(led, HIGH); led = 3; }",
            "void loop() { for (int pin = 2; pin < 8; pin++) digitalWrite(pin, LOW); }",
            // Each board has another one.
            "#ifdef MEGA\n#define LED 40\n#else\n#define LED 4\n#endif\nvoid setup() { pinMode(LED, OUTPUT); }",
            // Numbers that are no pins, members, macros and circles.
            "const int LIMIT = 13; void loop() { if (x > LIMIT) delay(LIMIT); }",
            "void loop() { lamp.LED = 1; digitalWrite(base + 1, HIGH); digitalWrite(f(2), LOW); }",
            "#define PIN(n) 3\nvoid loop() { digitalWrite(PIN(1), LOW); }",
            "#define A_PIN B_PIN\n#define B_PIN A_PIN\n",
            "// pinMode(3, OUTPUT)\nchar s[] = \"digitalWrite(4, HIGH)\";",
            "void loop() { digitalWrite(",
            "digitalWrite(2",
            "#define",
            "#define LED_PIN",
            "int pin = ",
            "int pins[] = {1, 2",
        ] {
            assert_eq!(uses(&[("a.ino", code)]), [""; 0], "{code}");
        }
        // The same value twice is certain.
        assert_eq!(uses(&[("a.ino", "#define PIN 4\n"), ("b.h", "#define PIN 4\n")]), ["PIN=4", "4=4"]);
    }

    #[test]
    fn only_changed_files_are_read_again() {
        let mut pins = Pins::default();
        let mut files = BTreeMap::from([
            ("a.ino".to_owned(), "void f() { pinMode(LED, 1); }".to_owned()),
            ("b.h".to_owned(), "#define LED 4".to_owned()),
        ]);
        pins.read(files.iter());
        assert_eq!(pins.uses("a.ino")[0].1, ["4"]);
        files.insert("b.h".into(), "#define LED 5".into());
        pins.read(files.iter());
        assert_eq!(pins.uses("a.ino")[0].1, ["5"]);
        files.remove("b.h");
        pins.read(files.iter());
        assert!(pins.uses("a.ino").is_empty() && pins.uses("b.h").is_empty());
    }
}
