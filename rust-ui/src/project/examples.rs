//! Bundled example projects.
use embedded_lab::desktop;
use serde_json::{Value, json};

pub const GPIO_EXAMPLES: &[(&str, &str)] = &[
    ("GPIO LED", "GPIO LED example"),
    ("GPIO Pull-up", "GPIO pull-up example"),
    ("GPIO Pull-down", "GPIO pull-down example"),
    ("ESP32 Pull-down", "ESP32 pull-down example"),
    ("GPIO Switch", "GPIO switch example"),
    ("GPIO Two Buttons", "GPIO two buttons example"),
];

/// Bundled live ESP analog example keys and their Tools menu labels.
pub const ESP_ANALOG_EXAMPLES: &[(&str, &str)] = &[
    ("ESP32 Potentiometer", "ESP32 potentiometer divider"),
    ("ESP32 Photoresistor", "ESP32 photoresistor divider"),
];

macro_rules! fixtures {
    ($($example:literal => $file:literal),+ $(,)?) => {
        &[$((
            $example,
            include_str!(concat!("../../../fixtures/", $file, ".ino")),
            include_bytes!(concat!("../../../fixtures/", $file, ".json")),
        )),+]
    };
}

/// Examples with wiring: name, sketch and circuit.
const FIXTURES: &[(&str, &str, &[u8])] = fixtures! {
    "RGB" => "multi",
    "Light" => "avr-light",
    "Analog" => "analog",
    "Matrix" => "matrix",
    "OLED" => "oled",
    "LCD" => "lcd",
    "GPIO LED" => "gpio-led",
    "GPIO Pull-up" => "gpio-pullup",
    "GPIO Pull-down" => "gpio-pulldown",
    "ESP32 Pull-down" => "gpio-esp-pulldown",
    "GPIO Switch" => "gpio-switch",
    "GPIO Two Buttons" => "gpio-two-buttons",
};

pub const BLINK_TIMING: &str = "#pragma once\nconstexpr unsigned HALF_PERIOD_MS = 250;\n";
const BLINK: &str = r#"#include "timing.h"

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(9600);
  Serial.println("Blink ready");
}

void loop() {
  digitalWrite(LED_BUILTIN, HIGH);
  delay(HALF_PERIOD_MS);
  digitalWrite(LED_BUILTIN, LOW);
  delay(HALF_PERIOD_MS);
}
"#;
const EMPTY: &str = "void setup() {\n}\n\nvoid loop() {\n}\n";

/// Assistant instructions placed in every new project.
pub const AGENTS: &str = r#"# Project instructions

## Workflow
- Inspect the available code and wiring before editing.
- Keep firmware and wiring consistent. Preserve unrelated work.

## Verification
- Request a build after firmware changes. If it fails, diagnose the errors, fix them and request another build.
- Request simulation when it can check the intended behavior.
- Say what passed, what failed and what remains unverified.

## Code and communication
- Use descriptive names and simple code. Prefer non-blocking timing where practical.
- Avoid unnecessary dependencies.
- Explain changes briefly and describe errors in beginner-friendly language.
"#;

/// The sketch and optional circuit of an example. Unknown names give an empty sketch.
pub fn source(example: &str, board: Option<&str>) -> (String, Option<Value>) {
    if ESP_ANALOG_EXAMPLES.iter().any(|(name, _)| *name == example) {
        let target = board.filter(|b| desktop::family(b) == Some(desktop::Family::Esp32));
        let (graph, code) = esp_analog(example, target.unwrap_or("esp32"))
            .or_else(|| esp_analog(example, "esp32"))
            .expect("built-in ESP32 ADC mapping");
        return (code, Some(graph));
    }
    if let Some((_, code, circuit)) = FIXTURES.iter().find(|(name, ..)| *name == example) {
        let graph = desktop::describe(circuit).expect("tested example fixture")["graph"].take();
        return ((*code).into(), Some(graph));
    }
    match example {
        "Blink" => (BLINK.into(), None),
        "Circuit" => (
            EMPTY.into(),
            Some(json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[61,37]},"wires":[]})),
        ),
        _ => (EMPTY.into(), None),
    }
}

fn esp_analog(example: &str, board: &str) -> Option<(Value, String)> {
    let kind = desktop::wiring_kind(board).filter(|_| desktop::family(board) == Some(desktop::Family::Esp32))?;
    // Small boards do not have every channel.
    let pin = (0..10).find_map(|channel| desktop::esp_adc_pin(board, desktop::EspAdc { unit: 1, channel }))?;
    let label = format!("GPIO{pin}");
    let written = desktop::printed_name(&kind, &label).map_or_else(|| pin.to_string(), Into::into);
    let place = desktop::pin_name(&kind, &format!("uno.{label}"));
    let (parts, layout, properties, wires, description) = match example {
        "ESP32 Potentiometer" => (
            json!({"uno":kind,"RV1":"Potentiometer"}),
            json!({"uno":[321,37],"RV1":[167,78]}),
            json!({"RV1":{"ohms":10000}}),
            json!([["uno.3V3", "RV1.2"], ["RV1.1", "uno.GND"], ["RV1.W", format!("uno.GPIO{pin}")]]),
            "potentiometer wiper",
        ),
        "ESP32 Photoresistor" => (
            json!({"uno":kind,"LDR1":"Photoresistor","R1":"Resistor"}),
            json!({"uno":[325,32],"LDR1":[68,120],"R1":[68,280]}),
            json!({"LDR1":{"ohms":10000},"R1":{"ohms":10000}}),
            json!([
                ["uno.3V3", "R1.1"],
                ["R1.2", "LDR1.1"],
                ["LDR1.1", format!("uno.GPIO{pin}")],
                ["LDR1.2", "uno.GND"]
            ]),
            "photoresistor divider",
        ),
        _ => return None,
    };
    let raw =
        json!({"version":2,"parts":parts,"layout":layout,"properties":properties,"wires":wires,"esp_adc":[pin]});
    let graph = desktop::describe(&serde_json::to_vec(&raw).expect("ESP analog graph")).ok()?["graph"].take();
    let code = format!(
        "// Live {description} on {place}, ADC1.\nvoid setup() {{\n  Serial.begin(115200);\n}}\n\nvoid loop() {{\n  Serial.println(analogRead({written}));\n  delay(100);\n}}\n"
    );
    Some((graph, code))
}
