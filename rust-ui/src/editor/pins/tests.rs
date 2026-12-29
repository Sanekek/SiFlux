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
