//! Desktop wiring plans and the supported digital topology.
pub mod analog;
mod proposal;
pub use proposal::{project, propose};

use crate::live::sha;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const UNO: &str = "Uno Rev3";
const BOARD: &[&str] = &[
    "5V", "D2", "GND", "D13", "3V3", "D0", "D1", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10", "D11", "D12",
    "A0", "A1", "A2", "A3", "A4", "A5",
];
// Keep the stable "uno" endpoint ID in existing nets. The board part
// carries the exact profile, including processor and clock variants.
pub fn wiring_kind(id: &str) -> Option<String> {
    if esp_gpio(id).is_some() {
        return Some(format!("ESP {id}"));
    }
    gpio_count(id).map(|_| if id == "uno" { UNO.into() } else { format!("AVR {id}") })
}

pub fn wiring_board(kind: &str) -> Option<&str> {
    if kind == UNO {
        return Some("uno");
    }
    if let Some(id) = kind.strip_prefix("ESP ") {
        return esp_gpio(id).map(|_| id);
    }
    let id = kind.strip_prefix("AVR ")?;
    (id != "uno" && gpio_count(id).is_some()).then_some(id)
}

pub(crate) fn gpio_count(id: &str) -> Option<u8> {
    use crate::boards::Pins;
    match crate::boards::BOARDS.iter().find(|b| b.id == id)?.pins {
        Pins::Mega => Some(70),
        Pins::Leonardo | Pins::Micro => Some(24),
        Pins::Standard | Pins::Eight => Some(20),
        Pins::Esp32(_) => None,
    }
}

// Arduino-ESP32 3.3.12 soc_caps.h valid GPIO and output masks.
// Numbers refer to the SoC, independently of header routing or peripherals.
pub(crate) fn esp_gpio(id: &str) -> Option<(u64, u64)> {
    let crate::boards::Pins::Esp32(chip) = crate::boards::BOARDS.iter().find(|b| b.id == id)?.pins else {
        return None;
    };
    let (count, holes, inputs) = match chip {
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

fn prefix(kind: &str) -> &'static str {
    if kind.starts_with("ESP ") { "GPIO" } else { "D" }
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
const ESP32_ADC: &[(u8, u8, u8)] = &[
    (36, 1, 0), (37, 1, 1), (38, 1, 2), (39, 1, 3),
    (32, 1, 4), (33, 1, 5), (34, 1, 6), (35, 1, 7),
    (4, 2, 0), (0, 2, 1), (2, 2, 2), (15, 2, 3), (13, 2, 4),
    (12, 2, 5), (14, 2, 6), (27, 2, 7), (25, 2, 8), (26, 2, 9),
];
#[rustfmt::skip]
const ESP32S2_ADC: &[(u8, u8, u8)] = &[
    (1, 1, 0), (2, 1, 1), (3, 1, 2), (4, 1, 3), (5, 1, 4),
    (6, 1, 5), (7, 1, 6), (8, 1, 7), (9, 1, 8), (10, 1, 9),
    (11, 2, 0), (12, 2, 1), (13, 2, 2), (14, 2, 3), (15, 2, 4),
    (16, 2, 5), (17, 2, 6), (18, 2, 7), (19, 2, 8), (20, 2, 9),
];
#[rustfmt::skip]
const ESP32S3_ADC: &[(u8, u8, u8)] = &[
    (1, 1, 0), (2, 1, 1), (3, 1, 2), (4, 1, 3), (5, 1, 4),
    (6, 1, 5), (7, 1, 6), (8, 1, 7), (9, 1, 8), (10, 1, 9),
    (11, 2, 0), (12, 2, 1), (13, 2, 2), (14, 2, 3), (15, 2, 4),
    (16, 2, 5), (17, 2, 6), (18, 2, 7), (19, 2, 8), (20, 2, 9),
];
#[rustfmt::skip]
const ESP32C3_ADC: &[(u8, u8, u8)] = &[
    (0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3), (4, 1, 4),
    (5, 2, 0),
];
#[rustfmt::skip]
const ESP32C6_ADC: &[(u8, u8, u8)] = &[
    (0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3),
    (4, 1, 4), (5, 1, 5), (6, 1, 6),
];

fn esp_chip(id: &str) -> Option<u8> {
    match crate::boards::BOARDS.iter().find(|b| b.id == id)?.pins {
        crate::boards::Pins::Esp32(chip) => u8::try_from(chip).ok(),
        _ => None,
    }
}

fn esp_adc_table(id: &str) -> Option<&'static [(u8, u8, u8)]> {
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
    kind.starts_with("ESP ") || matches!(wiring_board(kind), Some("pro328-8" | "pro168-8" | "fio"))
}

fn board_context(kind: &str) -> String {
    let Some(id) = wiring_board(kind) else { return kind.to_owned() };
    let name = crate::boards::BOARDS.iter().find(|b| b.id == id).map_or(kind, |b| b.name);
    format!("{name} ({id})")
}

fn bit_ranges(mask: u64) -> String {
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
fn adc_pins(id: &str) -> &'static [Option<u8>] {
    use crate::boards::Pins;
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
    match crate::boards::BOARDS.iter().find(|b| b.id == id).map(|b| b.pins) {
        Some(Pins::Standard) => &STANDARD[..6],
        Some(Pins::Eight) => &STANDARD,
        Some(Pins::Mega) => &MEGA,
        Some(Pins::Leonardo | Pins::Micro) => &USB,
        _ => &[],
    }
}

pub fn analog_only(kind: &str, endpoint: &str) -> bool {
    let Some(n) = endpoint.strip_prefix("uno.A").and_then(|n| n.parse::<usize>().ok()) else { return false };
    wiring_board(kind).is_some_and(|id| adc_pins(id).get(n) == Some(&None))
}

fn pin_choices(kind: &str) -> String {
    let Some(id) = wiring_board(kind) else { return "a supported board pin".into() };
    if let Some((valid, _)) = esp_gpio(id) {
        return format!("GPIO {}", bit_ranges(valid));
    }
    let count = gpio_count(id).unwrap_or_default();
    format!("D0–D{}", count.saturating_sub(1))
}

fn output_pin_choices(kind: &str) -> String {
    let Some(id) = wiring_board(kind) else { return "an output-capable pin".into() };
    if let Some((_, outputs)) = esp_gpio(id) {
        return format!("GPIO {}", bit_ranges(outputs));
    }
    pin_choices(kind)
}

fn find_gpio(nodes: &Nets, prefix: &str, signal: &str) -> Option<u8> {
    (0..70).find(|i| connected(nodes, signal, &format!("uno.{prefix}{i}")))
}

fn labels(kind: &str) -> Vec<String> {
    let Some(board) = wiring_board(kind) else { return vec![] };
    if let Some((valid, _)) = esp_gpio(board) {
        let mut pins = vec!["3V3".into(), "GND".into()];
        pins.extend((0..64).filter(|n| valid & (1u64 << n) != 0).map(|p| format!("GPIO{p}")));
        return pins;
    }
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

const PARTS: &[(&str, &[&str])] = &[
    ("Resistor", &["1", "2"]),
    ("LED", &["A", "K"]),
    ("Capacitor", &["1", "2"]),
    ("Potentiometer", &["1", "W", "2"]),
    ("Pushbutton", &["A", "B"]),
    ("Diode", &["A", "K"]),
    ("Inductor", &["1", "2"]),
    ("Buzzer", &["+", "-"]),
    ("Battery", &["+", "-"]),
    ("Switch", &["A", "B"]),
    ("Fuse", &["1", "2"]),
    ("Photoresistor", &["1", "2"]),
    ("Ground", &["GND"]),
    ("Junction", &["J"]),
];
pub fn part_offset(kind: &str) -> [i32; 2] {
    match kind {
        // Compact boards grow from a fixed pivot as terminals reflow.
        kind if wiring_board(kind).is_some() => [100, 90],
        "Junction" => [27, 33],
        "Ground" => [73, 48],
        "Potentiometer" => [73, 42],
        _ => [73, 56],
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Color {
    Red,
    Green,
    Blue,
    Amber,
    White,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Property {
    Ohms(u32),
    Picofarads(u32),
    Nanohenries(u32),
    Millivolts(u32),
    Milliamps(u32),
    Color(Color),
}

impl Property {
    fn valid_for(&self, kind: &str) -> bool {
        matches!(
            (self, kind),
            (Self::Ohms(1..=1_000_000_000), "Resistor" | "Potentiometer" | "Photoresistor")
                | (Self::Picofarads(1..=1_000_000_000), "Capacitor")
                | (Self::Nanohenries(1..=1_000_000_000), "Inductor")
                | (Self::Millivolts(1..=1_000_000_000), "Battery")
                | (Self::Milliamps(1..=1_000_000_000), "Fuse")
                | (Self::Color(_), "LED")
        )
    }
}

// Resolve legacy names for the panel without rewriting the saved graph or kit.
fn component(kind: &str) -> (&str, Option<Property>) {
    match kind {
        "330 Ω" | "Resistor" => ("Resistor", Some(Property::Ohms(330))),
        "1 kΩ" => ("Resistor", Some(Property::Ohms(1000))),
        "10 kΩ pull-up" => ("Resistor", Some(Property::Ohms(10000))),
        "Red LED" | "LED" => ("LED", Some(Property::Color(Color::Red))),
        "Green LED" => ("LED", Some(Property::Color(Color::Green))),
        "Blue LED" => ("LED", Some(Property::Color(Color::Blue))),
        "Potentiometer" => ("Potentiometer", Some(Property::Ohms(10000))),
        "Capacitor" => ("Capacitor", Some(Property::Picofarads(100000))),
        "Inductor" => ("Inductor", Some(Property::Nanohenries(10000))),
        "Battery" => ("Battery", Some(Property::Millivolts(5000))),
        "Fuse" => ("Fuse", Some(Property::Milliamps(500))),
        "Photoresistor" => ("Photoresistor", Some(Property::Ohms(10000))),
        _ => (kind, None),
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Design {
    version: u8,
    parts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    properties: BTreeMap<String, Property>,
    layout: BTreeMap<String, [i32; 2]>,
    // The keys preserve visibility. Signed row hints remain readable by older compact editors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    board_slots: Option<BTreeMap<String, i8>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    rotations: BTreeMap<String, u16>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    esp_adc: BTreeSet<u8>,
    wires: Vec<[String; 2]>,
}

type Nets = Vec<BTreeSet<String>>;

fn join(nets: &mut Nets, a: String, b: String) {
    // Nets are disjoint. Move the matching sets instead of cloning every pin on each join.
    let mut joined = BTreeSet::new();
    for mut net in nets.extract_if(.., |net| net.contains(&a) || net.contains(&b)) {
        joined.append(&mut net);
    }
    joined.extend([a, b]);
    nets.push(joined);
}

fn supply_conflict(nets: &Nets) -> Option<String> {
    nets.iter().find_map(|net| {
        let rails: Vec<_> = ["uno.GND", "uno.5V", "uno.3V3"].into_iter().filter(|p| net.contains(*p)).collect();
        (rails.len() > 1).then(|| format!("Supply conflict: {}", rails.join(", ")))
    })
}

fn connected(nets: &Nets, a: &str, b: &str) -> bool {
    nets.iter().any(|net| net.contains(a) && net.contains(b))
}

// Topology only. No pin direction, component rating or electrical model is assumed.
fn wiring_issue(nets: &Nets, parts: &BTreeMap<String, String>, kind: &str) -> Option<String> {
    let board = board_context(kind);
    for net in nets {
        let signals: Vec<&str> = net
            .iter()
            .filter_map(|pin| {
                let (id, label) = pin.split_once('.')?;
                (id == "uno" && (label.starts_with(['D', 'A']) || label.starts_with("GPIO"))).then_some(label)
            })
            .collect();
        if signals.len() > 1 {
            return Some(format!(
                "Possible MCU pin short: {} on {board}. Fix: connect each signal to its own digital pin.",
                signals.join(", ")
            ));
        }
    }
    for (id, kind) in parts {
        let kind = component(kind).0;
        if id == "uno" || matches!(kind, "Pushbutton" | "Switch" | "Junction") {
            continue;
        }
        let labels = PARTS.iter().find(|part| part.0 == kind).map(|part| part.1).unwrap_or(&[]);
        if labels.len() == 2 && connected(nets, &format!("{id}.{}", labels[0]), &format!("{id}.{}", labels[1])) {
            return Some(format!(
                "Shorted part: {id} ({kind}) on {board}. Fix: connect {id}'s two terminals in series, not on the same net."
            ));
        }
        if matches!(kind, "LED" | "Diode") {
            let anode = format!("{id}.A");
            let cathode = format!("{id}.K");
            if connected(nets, &anode, "uno.GND")
                && (connected(nets, &cathode, "uno.5V") || connected(nets, &cathode, "uno.3V3"))
            {
                return Some(format!(
                    "{kind} {id} is reverse-biased on {board}. Fix: connect A toward the output or supply and K toward GND."
                ));
            }
        }
    }
    None
}

/// Bound on circuit JSON read from disk or a request, about a million parts.
/// Real circuits stay far below it; it only stops a corrupt or hostile file.
pub const MAX_CIRCUIT: usize = 64 << 20;
/// Part IDs are shown on the canvas and in pin names such as `led1.A`.
pub const MAX_ID: usize = 64;

pub fn describe(bytes: &[u8]) -> crate::Result<Value> {
    if bytes.len() > MAX_CIRCUIT {
        return Err(format!("Circuit exceeds {} MiB", MAX_CIRCUIT >> 20).into());
    }
    let mut design: Design = serde_json::from_slice(bytes)?;
    let mut response = if design.version == 1 {
        let mut kit: crate::circuit::Graph = serde_json::from_slice(bytes)?;
        kit.normalize()?;
        kit.describe()
    } else {
        design.validate()?
    };
    response["palette"] = json!(PARTS.iter().map(|p| p.0).collect::<Vec<_>>());
    let mut components = serde_json::Map::new();
    for (id, part) in &design.parts {
        let (kind, default) = component(part);
        let value = design.properties.get(id).or(default.as_ref());
        components.insert(id.clone(), json!({"kind":kind,"value":value}));
    }
    response["components"] = Value::Object(components);
    if design.version == 2 {
        response["library"] = json!(PARTS.iter().copied().collect::<BTreeMap<_, _>>());
    }
    Ok(response)
}

impl Design {
    // Project only the supported steady-state wiring onto digital nets. Keep
    // physical terminals and values in the saved design and connectivity hash.
    fn digital_nets(&self, nets: &Nets) -> Result<Nets, String> {
        let board = board_context(&self.parts["uno"]);
        let mut nodes = nets.clone();
        let mut hidden = BTreeSet::new();
        let mut links = false;
        for (id, part) in &self.parts {
            let kind = component(part).0;
            match kind {
                "Ground" | "Junction" => {
                    hidden.insert(format!("{id}.{}", if kind == "Ground" { "GND" } else { "J" }));
                }
                "Fuse" | "Inductor" => {
                    let a = format!("{id}.1");
                    let b = format!("{id}.2");
                    links = true;
                    for terminal in [&a, &b] {
                        if !nets.iter().any(|net| {
                            net.contains(terminal)
                                && net.iter().any(|other| other != terminal && !other.ends_with(".J"))
                        }) {
                            return Err(format!(
                                "Connect {terminal} in series with a channel or supply on {board}. Fix: wire {id} between the two points it should link."
                            ));
                        }
                    }
                    if connected(&nodes, &a, &b) {
                        return Err(format!(
                            "Bypassed {kind} {id} on {board}. Fix: remove the direct wire around {id} or delete {id}."
                        ));
                    }
                    join(&mut nodes, a.clone(), b.clone());
                    hidden.extend([a, b]);
                }
                _ => (),
            }
        }
        for net in &mut nodes {
            net.retain(|pin| !hidden.contains(pin));
        }
        if links
            && let Some(issue) = supply_conflict(&nodes)
                .map(|s| format!("{s} on {board} · keep supplies and GND on separate nets"))
                .or_else(|| wiring_issue(&nodes, &self.parts, &self.parts["uno"]))
        {
            return Err(issue);
        }
        hidden.clear();
        for (id, part) in &self.parts {
            if part == "Capacitor" {
                let a = format!("{id}.1");
                let b = format!("{id}.2");
                let high = if connected(&nodes, &a, "uno.GND") {
                    &b
                } else if connected(&nodes, &b, "uno.GND") {
                    &a
                } else {
                    return Err(format!(
                        "Wire {id} between GND and a supply or digital channel on {board}. Fix: connect one terminal to GND and the other to a supply or live digital signal."
                    ));
                };
                let battery = self
                    .parts
                    .iter()
                    .any(|(name, kind)| kind == "Battery" && connected(&nodes, high, &format!("{name}.+")));
                if !battery
                    && !["uno.5V", "uno.3V3"].iter().any(|p| connected(&nodes, high, p))
                    && !(0..70).any(|n| connected(&nodes, high, &format!("uno.{}{n}", prefix(&self.parts["uno"]))))
                {
                    return Err(format!(
                        "Wire {high} to 5V, 3V3 or a digital channel on {board}. Fix: connect {high} to a board supply or digital pin."
                    ));
                }
                hidden.extend([a, b]);
            }
        }
        for net in &mut nodes {
            net.retain(|pin| !hidden.contains(pin));
        }
        // A rail may have only ground symbols or bypass capacitors on it.
        nodes.retain(|net| !(net.len() == 1 && ["uno.GND", "uno.5V", "uno.3V3"].iter().any(|p| net.contains(*p))));
        Ok(nodes)
    }

    // Compare complete nets, so a stray branch cannot silently disappear.
    fn interactive(&self, nets: &Nets) -> Result<Value, String> {
        // Allow observing a standalone board without external components.
        if self.esp_adc.is_empty() && self.parts.len() == 1 && self.wires.is_empty() {
            return Ok(json!({"inputs":{}, "outputs":{}}));
        }
        let mut digital = self.clone();
        let mut wires = nets.clone();
        let adc = analog::adc::Plan::partition(&mut digital, &mut wires)?;
        digital.channels(&wires, adc)
    }

    fn channels(&self, nets: &Nets, adc: Option<analog::adc::Plan>) -> Result<Value, String> {
        let board_kind = self.parts["uno"].as_str();
        let board = board_context(board_kind);
        let choices = pin_choices(board_kind);
        let outputs_choices = output_pin_choices(board_kind);
        let mut nodes = self.digital_nets(nets)?;
        let same = |a: &str, b: &str| connected(&nodes, a, b);
        let ground = "uno.GND";
        let mut expected = vec![];
        let mut resistors = BTreeSet::new();
        let low = low_voltage(board_kind);
        let rail = if low { "uno.3V3" } else { "uno.5V" };
        let rail_label = if low { "3V3" } else { "5V" };
        let mv = if low { 3300 } else { 5000 };
        let rating = if low { "3.3 V" } else { "5 V" };
        let mut sources = vec![rail.to_owned()];
        for (id, part) in &self.parts {
            match component(part).0 {
                "Resistor" => {
                    resistors.insert(id);
                }
                "Battery" => {
                    let supply = match self.properties.get(id) {
                        Some(Property::Millivolts(n)) => *n,
                        _ => 5000,
                    };
                    if supply != mv {
                        return Err(format!(
                            "Use a {rating} battery for digital pull-ups ({id}) on {board}. Fix: set {id} to {mv} mV or use the board supply."
                        ));
                    }
                    let minus = format!("{id}.-");
                    if !same(&minus, ground) {
                        return Err(format!(
                            "Board {board}, battery {id}: Wire {minus} to GND. Fix: connect the battery negative terminal to board GND."
                        ));
                    }
                    join(&mut expected, minus, ground.into());
                    let plus = format!("{id}.+");
                    if same(&plus, "uno.3V3") || sources.iter().any(|rail| same(&plus, rail)) {
                        return Err(format!(
                            "Supply conflict on {board}: keep {plus} separate from other sources. Fix: power pull resistors from one supply."
                        ));
                    }
                    sources.push(plus);
                }
                _ => (),
            }
        }
        let supply = |pin: &str| {
            sources
                .iter()
                .find(|s| same(pin, s))
                .cloned()
                .ok_or_else(|| format!(
                    "Board {board}: Wire {pin} to {rail_label} or a separate {rating} battery positive. Fix: connect {pin} to {rail_label} (or a matching battery)."
                ))
        };
        let prefix = prefix(board_kind);
        let esp = wiring_board(board_kind).and_then(esp_gpio);
        let mut used = BTreeMap::new();
        let mut gpio = |signal: &str, id: &str| -> Result<u8, String> {
            let pin = find_gpio(&nodes, prefix, signal).ok_or_else(|| format!(
                "Board {board}: Wire {signal} to a digital pin. Fix: connect {signal} to a valid digital pin for this board ({choices})."
            ))?;
            let name = format!("{prefix}{pin}");
            if let Some(other) = used.insert(pin, id.to_owned()) {
                return Err(format!(
                    "Board {board}, pin {name}: {name} shared by {other} and {id} · use separate pins. Fix: assign {other} and {id} different digital pins."
                ));
            }
            Ok(pin)
        };
        let mut inputs = BTreeMap::new();
        let mut outputs = BTreeMap::new();
        for (id, part) in &self.parts {
            let kind = component(part).0;
            let (signal_label, common_label, input) = match kind {
                "Pushbutton" | "Switch" => ("A", "B", true),
                "Photoresistor" => ("1", "2", true),
                "Potentiometer" => ("W", "2", true),
                "LED" | "Diode" => ("A", "K", false),
                "Buzzer" => ("+", "-", false),
                _ => continue,
            };
            let mut signal = format!("{id}.{signal_label}");
            let mut common = format!("{id}.{common_label}");
            if kind == "Potentiometer" {
                let mut end = format!("{id}.1");
                if same(&end, ground) {
                    std::mem::swap(&mut common, &mut end);
                }
                join(&mut expected, end.clone(), supply(&end)?);
            } else if input && (same(&signal, ground) || supply(&signal).is_ok()) {
                std::mem::swap(&mut signal, &mut common)
            }
            let input_pin = if input { find_gpio(&nodes, prefix, &signal) } else { None };
            let pin_text = input_pin.map_or_else(|| signal.clone(), |pin| format!("{prefix}{pin}"));
            let active_high = matches!(kind, "Pushbutton" | "Switch") && supply(&common).is_ok();
            if active_high {
                join(&mut expected, common.clone(), supply(&common)?);
            } else {
                if !same(&common, ground) {
                    return Err(format!(
                        "Board {board}, pin {pin_text}: Wire {common} to board GND. Fix: connect {common} to GND for active-low wiring, or to {rail_label} for active-high wiring."
                    ));
                }
                join(&mut expected, common, ground.into());
            }
            let attached = resistors
                .iter()
                .filter_map(|&r| {
                    let x = format!("{r}.1");
                    let y = format!("{r}.2");
                    if same(&x, &signal) {
                        Some((r, x, y))
                    } else if same(&y, &signal) {
                        Some((r, y, x))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            if input && kind == "Potentiometer" && !attached.is_empty() {
                return Err(format!(
                    "Board {board}, pin {pin_text}: Wire {id}.W directly to a digital pin without a pull-up. Fix: connect {id}.W to the digital pin and the ends across {rail_label} and GND."
                ));
            }
            if input && attached.len() > 1 {
                let target = if active_high { "GND" } else { rail_label };
                let list = attached.iter().map(|(r, _, _)| r.as_str()).collect::<Vec<_>>().join(", ");
                return Err(format!(
                    "Board {board}, pin {pin_text}: Conflicting pull resistors {list} on {signal} · use one resistor per input. Fix: use INPUT and keep just one resistor from {signal} to {target}."
                ));
            }
            let resistor = attached.into_iter().next();
            let pull = resistor.is_some() || kind == "Potentiometer";
            if let Some((r, near, far)) = resistor {
                resistors.remove(r);
                join(&mut expected, near, signal.clone());
                if input {
                    if active_high {
                        if !same(&far, ground) {
                            return Err(format!(
                                "Board {board}, pin {pin_text}: Conflicting pull resistor {r} on {signal}. Fix: Wire {far} to GND for a pull-down and use INPUT."
                            ));
                        }
                        join(&mut expected, far, ground.into());
                    } else {
                        if same(&far, ground) {
                            return Err(format!(
                                "Board {board}, pin {pin_text}: Conflicting pull resistor {r} on {signal} pulls to GND for an active-low contact. Fix: wire {far} to {rail_label} and use INPUT."
                            ));
                        }
                        let far_supply = supply(&far).map_err(|_| format!(
                            "Board {board}, pin {pin_text}: pull resistor {r} on {signal} must connect {far} to {rail_label}. Fix: wire {far} to {rail_label} and use INPUT for active-low wiring."
                        ))?;
                        join(&mut expected, far.clone(), far_supply);
                    }
                } else {
                    signal = far;
                }
            } else if !input && kind != "Buzzer" {
                return Err(format!(
                    "Board {board}, output {id}: Wire {signal} through a series resistor to a digital pin. Fix: connect {signal} through one resistor to an output-capable pin ({outputs_choices})."
                ));
            }
            let pin = gpio(&signal, id)?;
            let pin_name = format!("{prefix}{pin}");
            if let Some((_, outputs_mask)) = esp {
                if !input && outputs_mask & (1 << pin) == 0 {
                    return Err(format!(
                        "Board {board}, pin {pin_name}: {pin_name} is input only. Fix: choose an output-capable pin ({outputs_choices}) for this board, or move the input to {pin_name}."
                    ));
                }
                if input && !pull && (34..=39).contains(&pin) && outputs_mask & (1 << pin) == 0 {
                    let (pull_to, mode) = if active_high {
                        ("GND", "INPUT with an external pull-down to GND")
                    } else {
                        ("3V3", "INPUT with an external pull-up to 3V3")
                    };
                    return Err(format!(
                        "Board {board}, pin {pin_name}: {pin_name} needs an external pull resistor. This input-only pin has no internal pull, so the open input would be a floating input. Fix: wire a resistor from {pin_name} to {pull_to} and use {mode}."
                    ));
                }
            } else if active_high && !pull {
                return Err(format!(
                    "Board {board}, pin {pin_name}: {pin_name} needs a pull-down resistor to GND. AVR has no internal pull-down (INPUT_PULLDOWN is unavailable), so the open input would be a floating input. Fix: wire a resistor from {pin_name} to GND and use INPUT."
                ));
            }
            join(&mut expected, signal, format!("uno.{prefix}{pin}"));
            if input {
                let mut contact = json!({"pin":pin,"pull":pull,"toggle":kind!="Pushbutton"});
                if active_high {
                    contact["active_high"] = json!(true);
                }
                inputs.insert(id, contact);
            } else {
                outputs.insert(id, pin);
            }
        }
        if adc.is_none() && inputs.is_empty() && outputs.is_empty() {
            return Err(format!(
                "Add a digital input or output on a digital pin for {board}. Fix: wire a button, switch, sensor, LED or buzzer to a valid pin ({choices})."
            ));
        }
        if let Some(id) = resistors.first() {
            return Err(format!(
                "Board {board}: Unused resistor {id} · use one per LED or pull resistor. Fix: connect {id} in series with an LED or as an input pull resistor, or remove it."
            ));
        }
        expected.sort();
        nodes.sort();
        if nodes != expected {
            return Err(format!(
                "Board {board}: Unexpected branch or short in digital circuit. Fix: use point-to-point nets so each digital pin reaches one component channel without extra branches."
            ));
        }
        let mut result = json!({"inputs":inputs,"outputs":outputs});
        if let Some(adc) = adc {
            result["adc"] = json!(adc);
        }
        Ok(result)
    }

    fn validate(&mut self) -> crate::Result<Value> {
        if self.version != 2 || self.parts.get("uno").and_then(|k| wiring_board(k)).is_none() {
            return Err("Expected a version 2 board design".into());
        }
        if self.layout.keys().ne(self.parts.keys())
            || self.layout.values().flatten().any(|x| !(-4096..=4096).contains(x))
        {
            return Err("Place each part within ±4096".into());
        }
        for (id, degrees) in &self.rotations {
            if !self.parts.contains_key(id) || !matches!(degrees, 0 | 90 | 180 | 270) {
                return Err(format!("Expected an existing part and a quarter turn for {id}").into());
            }
        }
        for (id, value) in &self.properties {
            if !self.parts.get(id).is_some_and(|part| value.valid_for(component(part).0)) {
                return Err(format!("Invalid property for {id} or value outside 1–1000000000").into());
            }
        }
        let board = board_context(&self.parts["uno"]);
        let aliases = adc_pins(wiring_board(&self.parts["uno"]).unwrap_or_default());
        let mut choices = pin_choices(&self.parts["uno"]);
        if !aliases.is_empty() {
            choices += &format!(" or A0–A{} for analog inputs", aliases.len() - 1);
        }
        if self.esp_adc.len() > 16 {
            return Err("Select at most 16 ESP ADC inputs".into());
        }
        for &gpio in &self.esp_adc {
            let cap = wiring_board(&self.parts["uno"])
                .and_then(|id| esp_adc_capability(id, gpio))
                .ok_or_else(|| format!("GPIO{gpio} has no ESP ADC channel"))?;
            if let Some(reason) = cap.warning() {
                return Err(format!("GPIO{gpio}: {reason}").into());
            }
        }
        let board_pins = labels(&self.parts["uno"]);
        let mut pin_aliases = BTreeMap::new();
        for (n, d) in aliases.iter().enumerate() {
            if let Some(d) = d {
                pin_aliases.insert(format!("A{n}"), format!("D{d}"));
                pin_aliases.insert(format!("D{d}"), format!("A{n}"));
            }
        }
        if let Some(slots) = &self.board_slots {
            let mut rows = BTreeSet::new();
            for (name, &row) in slots {
                if !board_pins.contains(name)
                    || row == 0
                    || row.unsigned_abs() as usize > board_pins.len()
                    || !rows.insert(row)
                    || pin_aliases.get(name).is_some_and(|a| slots.contains_key(a))
                {
                    return Err(format!("Invalid or duplicate board pin placement for {name} on {board}").into());
                }
            }
        }
        let board_labels = board_pins.iter().map(String::as_str).collect::<Vec<_>>();
        let mut pins = BTreeMap::new();
        let mut endpoints = BTreeSet::new();
        for (id, kind) in &self.parts {
            if id.is_empty() || id.len() > MAX_ID || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err("Invalid part ID".into());
            }
            let labels = if id == "uno" {
                board_labels.as_slice()
            } else {
                PARTS.iter().find(|p| p.0 == component(kind).0).ok_or("Unknown component")?.1
            };
            pins.insert(id.as_str(), labels);
            if id != "uno" {
                endpoints.extend(labels.iter().map(|label| format!("{id}.{label}")));
            }
        }
        let mut nets = vec![];
        for wire in &mut self.wires {
            wire.sort();
            if wire[0] == wire[1] {
                return Err(
                    format!("Choose different pins on {board}. Fix: select two distinct terminals.").into()
                );
            }
            for pin in wire.iter() {
                let (id, label) = pin.split_once('.').ok_or("Missing pin")?;
                let Some(available) = pins.get(id) else {
                    return Err(format!(
                        "Unknown pin {pin} on {board} · part {id} is not in the design. Fix: add or reconnect the part before wiring {pin}."
                    ).into());
                };
                if !available.contains(&label) {
                    let hint = if id == "uno" { choices.as_str() } else { "a valid terminal label for that part" };
                    return Err(format!(
                        "Unknown pin {pin} on {board} · {label} is not available on this board. Fix: use a valid pin ({hint})."
                    ).into());
                }
                endpoints.remove(pin);
            }
            join(&mut nets, wire[0].clone(), wire[1].clone());
        }
        self.wires.sort();
        if self.wires.windows(2).any(|w| w[0] == w[1]) {
            return Err(format!("Duplicate wire on {board}. Fix: keep one wire for each connection.").into());
        }
        // A wired ground symbol names the common board return everywhere.
        for (id, kind) in &self.parts {
            if kind == "Ground" && !endpoints.contains(&format!("{id}.GND")) {
                join(&mut nets, format!("{id}.GND"), "uno.GND".into());
            }
        }
        for (n, alias) in aliases.iter().enumerate() {
            if let Some(d) = alias
                && nets.iter().any(|net| net.contains(&format!("uno.A{n}")))
                && nets.iter().any(|net| net.contains(&format!("uno.D{d}")))
            {
                return Err(format!("A{n} and D{d} share one pin on {board}. Use only one name.").into());
            }
        }
        nets.sort();
        let mut closed = None;
        for (id, kind) in &self.parts {
            if matches!(component(kind).0, "Pushbutton" | "Switch") {
                join(closed.get_or_insert_with(|| nets.clone()), format!("{id}.A"), format!("{id}.B"));
            }
        }
        let warning = supply_conflict(&nets)
            .map(|s| format!("{s} on {board} · keep supplies and GND on separate nets"))
            .or_else(|| wiring_issue(&nets, &self.parts, &self.parts["uno"]))
            .or_else(|| {
                closed
                    .as_ref()
                    .and_then(supply_conflict)
                    .map(|s| format!("{s} on {board} with switches closed · check contact returns"))
            })
            .or_else(|| {
                endpoints.first().map(|pin| {
                    format!(
                        "{} unwired pins on {board}, starting with {pin} · connect each terminal or remove the unused part",
                        endpoints.len()
                    )
                })
            });
        let plan = warning.map_or_else(|| self.interactive(&nets), Err);
        let issue = match &plan {
            Ok(_) => String::new(),
            Err(reason) => format!("F5 digital · {reason}"),
        };
        let identity = if !self.esp_adc.is_empty() {
            json!([self.version, self.parts, nets, self.properties, self.esp_adc])
        } else if self.properties.is_empty() {
            json!([self.version, self.parts, nets])
        } else {
            json!([self.version, self.parts, nets, self.properties])
        };
        Ok(
            json!({"graph":self,"pin_aliases":pin_aliases,"pins":pins,"nets":nets,"ready":plan.is_ok(),"interactive":plan.ok(),"issue":issue,
            "connectivity_sha256":sha(identity.to_string().as_bytes())}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn design() -> Value {
        json!({"version":2,"parts":{"uno":UNO,"s":"Pushbutton","b":"Buzzer"},
               "layout":{"uno":[0,0],"s":[20,40],"b":[100,100]},
               "wires":[["uno.5V","s.A"],["s.B","b.-"],["b.-","uno.GND"]]})
    }

    fn check(value: &Value) -> crate::Result<Value> {
        describe(value.to_string().as_bytes())
    }

    fn digital_parts() -> Value {
        let mut graph = json!({"version":2, "parts":{
            "uno":UNO, "Common":"Ground", "g":"Ground", "c":"Capacitor", "l":"Inductor",
            "f":"Fuse", "b":"Battery", "pot":"Potentiometer", "sensor":"Photoresistor",
            "buzz":"Buzzer", "d":"Diode", "r":"Resistor", "pull":"Resistor"
        }, "layout":{}, "wires":[
            ["Common.GND","b.-"], ["b.+","f.2"], ["f.1","pot.2"], ["pot.1","g.GND"],
            ["pot.W","uno.D2"], ["sensor.2","uno.D3"], ["sensor.1","Common.GND"],
            ["pull.1","sensor.2"], ["pull.2","uno.5V"], ["c.1","uno.5V"], ["c.2","g.GND"],
            ["uno.D4","l.1"], ["l.2","buzz.+"], ["buzz.-","g.GND"],
            ["uno.D5","r.2"], ["r.1","d.A"], ["d.K","Common.GND"]
        ]});
        for id in graph["parts"].clone().as_object().unwrap().keys() {
            graph["layout"][id] = json!([0, 0]);
        }
        graph
    }

    #[test]
    fn digital_library_models_share_ground_and_preserve_physical_nets() {
        let mut graph = digital_parts();
        let before = check(&graph).unwrap();
        assert_eq!(before["ready"], true, "{}", before["issue"]);
        assert_eq!(
            before["interactive"],
            json!({"inputs":{
            "pot":{"pin":2,"toggle":true,"pull":true},
            "sensor":{"pin":3,"toggle":true,"pull":true}
        },"outputs":{"buzz":4,"d":5}})
        );
        let nets: Nets = serde_json::from_value(before["nets"].clone()).unwrap();
        assert!(connected(&nets, "Common.GND", "uno.GND") && connected(&nets, "g.GND", "Common.GND"));
        assert!(!connected(&nets, "l.1", "l.2"));
        graph["wires"].as_array_mut().unwrap().reverse();
        for pair in graph["wires"].as_array_mut().unwrap() {
            pair.as_array_mut().unwrap().reverse();
        }
        assert_eq!(check(&graph).unwrap(), before);
        graph["wires"].as_array_mut().unwrap().push(json!(["Common.GND", "uno.GND"]));
        assert_eq!(check(&graph).unwrap()["interactive"], before["interactive"]);
    }

    #[test]
    fn digital_models_fail_closed_on_invalid_branches_and_sources() {
        for (a, b) in [
            ("g.GND", "uno.5V"),
            ("f.1", "uno.5V"),
            ("l.2", "uno.D6"),
            ("f.1", "b.+"),
            ("pot.W", "uno.5V"),
            ("sensor.2", "uno.GND"),
            ("d.K", "d.A"),
            ("buzz.+", "uno.3V3"),
        ] {
            let mut graph = digital_parts();
            graph["wires"].as_array_mut().unwrap().push(json!([a, b]));
            let result = check(&graph).unwrap();
            assert_eq!(result["ready"], false, "{a} {b}");
            assert!(result["interactive"].is_null());
        }
        let mut graph = digital_parts();
        graph["properties"] = json!({"b":{"millivolts":9000}});
        assert!(check(&graph).unwrap()["issue"].as_str().unwrap().contains("5 V"));
        for (i, pair) in [(9, json!(["c.1", "pot.W"])), (9, json!(["c.1", "b.+"])), (10, json!(["c.2", "uno.D3"]))]
        {
            let mut graph = digital_parts();
            graph["wires"][i] = pair;
            assert_eq!(check(&graph).unwrap()["ready"], i == 9);
        }
    }

    #[test]
    fn series_links_cannot_hide_dead_ends_or_supply_shorts() {
        let mut graph = digital_parts();
        graph["parts"]["j"] = json!("Junction");
        graph["layout"]["j"] = json!([0, 0]);
        graph["wires"][11] = json!(["j.J", "l.1"]);
        graph["wires"].as_array_mut().unwrap().push(json!(["uno.D4", "buzz.+"]));
        assert!(check(&graph).unwrap()["issue"].as_str().unwrap().contains("l.1"));
        let mut graph = digital_parts();
        graph["wires"][11] = json!(["uno.5V", "l.1"]);
        graph["wires"][12] = json!(["Common.GND", "l.2"]);
        graph["wires"].as_array_mut().unwrap().push(json!(["uno.D4", "buzz.+"]));
        assert!(check(&graph).unwrap()["issue"].as_str().unwrap().contains("Supply conflict"));
    }

    #[test]
    fn avr_profiles_validate_gpio_bounds_and_aliases() {
        for board in crate::boards::BOARDS {
            let Some(count) = gpio_count(board.id) else {
                assert!(esp_gpio(board.id).is_some());
                continue;
            };
            let mut g = design();
            g["parts"]["uno"] = json!(wiring_kind(board.id));
            g["wires"] = json!([
                ["uno.D0", "s.A"],
                ["s.B", "uno.GND"],
                [format!("uno.D{}", count - 1), "b.+"],
                ["b.-", "uno.GND"]
            ]);
            let info = check(&g).unwrap();
            assert_eq!(info["ready"], true, "{info}");
            assert_eq!(info["interactive"]["outputs"]["b"], count - 1);
            assert_eq!(info["interactive"]["inputs"]["s"]["pin"], 0);
            g["wires"][2][0] = json!(format!("uno.D{count}"));
            assert!(check(&g).is_err());
        }
        let mut g = design();
        g["wires"] = json!([["uno.A0", "s.A"], ["uno.D14", "b.+"]]);
        assert!(check(&g).is_err());
        g["parts"]["uno"] = json!("AVR pro328-8");
        g["parts"]["r"] = json!("Resistor");
        g["layout"]["r"] = json!([30, 30]);
        g["wires"] = json!([
            ["uno.D1", "s.A"],
            ["s.B", "uno.GND"],
            ["uno.D19", "b.+"],
            ["b.-", "uno.GND"],
            ["r.1", "s.A"],
            ["r.2", "uno.3V3"]
        ]);
        assert_eq!(check(&g).unwrap()["ready"], true);
        g["wires"][5][1] = json!("uno.5V");
        assert!(check(&g).is_err());
    }

    #[test]
    fn all_twelve_pins_can_be_inputs_or_outputs() {
        for input in [true, false] {
            let mut graph = json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[0,0]},"wires":[]});
            for n in 2..=13 {
                let id = format!("p{n}");
                let r = format!("r{n}");
                graph["parts"][&id] = json!(if input { "Switch" } else { "LED" });
                graph["layout"][&id] = json!([n * 10, 20]);
                graph["parts"][&r] = json!("Resistor");
                graph["layout"][&r] = json!([n * 10, 40]);
                let wires = graph["wires"].as_array_mut().unwrap();
                let pin = format!("uno.D{n}");
                wires.push(json!([format!("{id}.A"), format!("{r}.1")]));
                if input {
                    wires.push(json!([pin, format!("{id}.A")]));
                    wires.push(json!([format!("{id}.B"), "uno.GND"]));
                    wires.push(json!([format!("{r}.2"), "uno.5V"]));
                } else {
                    wires.push(json!([pin, format!("{r}.2")]));
                    wires.push(json!([format!("{id}.K"), "uno.GND"]));
                }
            }
            let result = check(&graph).unwrap();
            assert_eq!(result["ready"], true, "{}", result["issue"]);
            let group = if input { "inputs" } else { "outputs" };
            assert_eq!(result["interactive"][group].as_object().unwrap().len(), 12);
        }
    }

    #[test]
    fn multiple_channels_are_independent_and_order_invariant() {
        let mut graph: Value = serde_json::from_str(include_str!("../fixtures/multi.json")).unwrap();
        let plan = check(&graph).unwrap()["interactive"].clone();
        assert_eq!(plan["outputs"], json!({"red":13,"green":12,"blue":5}));
        assert_eq!(plan["inputs"]["b"], json!({"pin":3,"toggle":true,"pull":false}));
        assert_eq!(plan["inputs"]["a"]["pull"], true);
        graph["wires"].as_array_mut().unwrap().reverse();
        assert_eq!(check(&graph).unwrap()["interactive"], plan);
        for (from, to) in
            [("uno.D3", "uno.D2"), ("uno.D8", "uno.D5"), ("uno.D12", "uno.D13"), ("uno.D5", "uno.D2")]
        {
            let bad: Value = serde_json::from_str(&graph.to_string().replace(from, to)).unwrap();
            assert_eq!(check(&bad).unwrap()["ready"], false);
        }
    }

    #[test]
    fn interactive_uses_exact_nets_and_custom_pins() {
        let mut graph: Value = serde_json::from_str(include_str!("../fixtures/button.json")).unwrap();
        graph["version"] = json!(2);
        graph["parts"]["sw"] = json!("Switch");
        graph["parts"]["j"] = json!("Junction");
        graph["layout"]["j"] = json!([0, 0]);
        graph["wires"] = json!([
            ["uno.D9", "j.J"],
            ["j.J", "sw.B"],
            ["sw.A", "uno.GND"],
            ["uno.5V", "r2.2"],
            ["sw.B", "r2.1"],
            ["uno.D4", "r1.2"],
            ["r1.1", "led.A"],
            ["led.K", "uno.GND"]
        ]);
        let plan = check(&graph).unwrap()["interactive"].clone();
        assert_eq!(plan, json!({"inputs":{"sw":{"pin":9,"toggle":true,"pull":true}},"outputs":{"led":4}}));
        graph["wires"].as_array_mut().unwrap().reverse();
        assert_eq!(check(&graph).unwrap()["interactive"], plan);
        graph["wires"].as_array_mut().unwrap().push(json!(["uno.3V3", "led.A"]));
        assert_eq!(check(&graph).unwrap()["ready"], false);
        graph["wires"].as_array_mut().unwrap().pop();
        graph["wires"].as_array_mut().unwrap().drain(3..5);
        for key in ["layout", "parts"] {
            graph[key].as_object_mut().unwrap().remove("r2");
        }
        assert_eq!(check(&graph).unwrap()["interactive"]["inputs"]["sw"]["pull"], false);
        graph["wires"].as_array_mut().unwrap().push(json!(["uno.D4", "j.J"]));
        assert_eq!(check(&graph).unwrap()["ready"], false);
    }

    #[test]
    fn board_slots_are_bounded_layout_and_share_aliases() {
        let mut plan: Value = serde_json::from_str(include_str!("../fixtures/avr-light.json")).unwrap();
        let before = check(&plan).unwrap();
        plan["board_slots"] = json!({"5V":-1,"A15":2,"D53":1});
        let after = check(&plan).unwrap();
        assert_eq!(after["graph"]["board_slots"], plan["board_slots"]);
        assert_eq!(after["pin_aliases"]["A15"], "D69");
        assert_eq!(after["pin_aliases"]["D69"], "A15");
        for key in ["pins", "nets", "interactive", "connectivity_sha256"] {
            assert_eq!(after[key], before[key]);
        }
        for bad in [
            json!({"D70":1}),
            json!({"D5":0}),
            json!({"D5":-128}),
            json!({"GND":90}),
            json!({"A15":1,"D69":2}),
            json!({"5V":1,"GND":1}),
        ] {
            plan["board_slots"] = bad;
            assert!(check(&plan).is_err());
        }
    }

    #[test]
    fn rotations_are_layout_only() {
        let mut plan: Value = serde_json::from_str(include_str!("../fixtures/multi.json")).unwrap();
        let before = check(&plan).unwrap();
        plan["rotations"] = json!({"uno":90,"a":180,"red":270});
        let after = check(&plan).unwrap();
        assert_eq!(after["graph"]["rotations"], plan["rotations"]);
        for key in ["nets", "interactive", "connectivity_sha256"] {
            assert_eq!(before[key], after[key]);
        }
        for bad in [json!({"missing":90}), json!({"a":45}), json!({"a":360}), json!({"red":-90})] {
            plan["rotations"] = bad;
            assert!(check(&plan).is_err());
        }
    }

    #[test]
    fn stable_nets_and_conditional_conflicts() {
        let mut plan = design();
        let a = check(&plan).unwrap();
        assert_eq!(a["ready"], false);
        assert!(a["issue"].as_str().unwrap().contains("switches closed"));
        plan["layout"]["s"] = json!([-5, 0]);
        plan["wires"] = json!([["uno.GND", "s.B"], ["s.A", "uno.5V"], ["s.B", "b.-"]]);
        let b = check(&plan).unwrap();
        assert_eq!(a["connectivity_sha256"], b["connectivity_sha256"]);
        plan["wires"] = json!([["uno.5V", "b.+"], ["b.+", "uno.3V3"]]);
        assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("5V, uno.3V3"));
        plan["wires"] = json!([]);
        assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("4 unwired"));
    }

    #[test]
    fn properties_are_typed_bounded_and_part_of_the_design() {
        let mut plan = design();
        plan["parts"]["s"] = json!("Resistor");
        plan["parts"]["b"] = json!("LED");
        plan["wires"] = json!([["b.A", "s.2"]]);
        plan["properties"] = json!({"s":{"ohms":4700},"b":{"color":"amber"}});
        let a = check(&plan).unwrap();
        assert_eq!(a["graph"], plan);
        assert_eq!(a["components"]["s"]["value"]["ohms"], 4700);
        plan["properties"]["s"]["ohms"] = json!(220);
        let b = check(&plan).unwrap();
        assert_eq!(a["nets"], b["nets"]);
        assert_ne!(a["connectivity_sha256"], b["connectivity_sha256"]);
        for bad in [
            json!({"s":{"ohms":0}}),
            json!({"s":{"ohms":1000000001}}),
            json!({"b":{"ohms":1}}),
            json!({"s":{"ohms":1.5}}),
            json!({"b":{"color":"purple"}}),
            json!({"gone":{"ohms":47}}),
            json!({"b":{"color":"red","ohms":47}}),
        ] {
            plan["properties"] = bad;
            assert!(check(&plan).is_err());
        }
        let kit = describe(include_bytes!("../fixtures/button.json")).unwrap();
        assert_eq!(kit["components"]["r2"]["value"]["ohms"], 10000);
        assert_eq!(kit["components"]["led"]["value"]["color"], "red");
        assert_eq!(check(&kit["graph"]).unwrap()["graph"], kit["graph"]);
    }

    #[test]
    fn junctions_join_only_explicit_endpoints() {
        let mut plan = design();
        plan["parts"]["s"] = json!("Junction");
        plan["wires"] = json!([["uno.5V", "s.J"], ["s.J", "b.-"], ["s.J", "uno.GND"]]);
        let report = check(&plan).unwrap();
        assert_eq!(report["nets"].as_array().unwrap().len(), 1);
        assert!(report["issue"].as_str().unwrap().contains("Supply conflict"));
    }

    #[test]
    fn invalid_designs_are_rejected() {
        for wires in [
            json!([["s.A", "s.A"]]),
            json!([["b.-", "uno.D20"]]),
            json!([["missing.A", "s.B"]]),
            json!([["s.A", "b.+"], ["b.+", "s.A"]]),
            json!(vec![["uno.D0", "uno.D1"]; 65]),
        ] {
            let mut plan = design();
            plan["wires"] = wires;
            assert!(check(&plan).is_err());
        }
        for (path, value) in [
            ("/parts/b", json!("Unknown")),
            ("/parts/uno", json!("Buzzer")),
            ("/version", json!(3)),
            ("/layout/s", json!([4097, 0])),
        ] {
            let mut plan = design();
            *plan.pointer_mut(path).unwrap() = value;
            assert!(check(&plan).is_err());
        }
        let mut plan = design();
        for i in 0..150 {
            let id = format!("p{i}");
            plan["parts"][&id] = json!("Green LED");
            plan["layout"][&id] = json!([0, 0]);
        }
        assert!(check(&plan).is_ok(), "circuits have no part count limit");
        plan["parts"]["a".repeat(MAX_ID + 1)] = json!("Green LED");
        plan["layout"]["a".repeat(MAX_ID + 1)] = json!([0, 0]);
        assert!(check(&plan).is_err());
        assert!(describe(&[b' '; 65537]).is_err());
    }

    #[test]
    fn new_parts_have_typed_values_and_one_or_two_terminals() {
        for (kind, property, key, value) in [
            ("Battery", json!({"millivolts": 9000}), "millivolts", 9000),
            ("Fuse", json!({"milliamps": 1000}), "milliamps", 1000),
            ("Photoresistor", json!({"ohms": 4700}), "ohms", 4700),
        ] {
            let mut plan = design();
            plan["parts"]["s"] = json!(kind);
            plan["properties"] = json!({"s": property});
            plan["wires"] = json!([]);
            let report = check(&plan).unwrap();
            assert_eq!(report["components"]["s"]["kind"], kind);
            assert_eq!(report["components"]["s"]["value"][key], value);
        }
        for kind in ["Ground", "Switch"] {
            let mut plan = design();
            plan["parts"]["s"] = json!(kind);
            plan["wires"] = json!([]);
            check(&plan).unwrap();
        }
        for bad in [json!({"s": {"ohms": 5}}), json!({"s": {"millivolts": 5}}), json!({"s": {"color": "red"}})] {
            let mut plan = design();
            plan["parts"]["s"] = json!("Battery");
            plan["properties"] = bad;
            assert!(check(&plan).is_err());
        }
    }

    #[test]
    fn raised_limits_accept_a_real_sized_plan() {
        let mut plan = json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[0,0]},"wires":[]});
        for i in 0..99 {
            let id = format!("r{i}");
            plan["parts"][&id] = json!("Resistor");
            plan["layout"][&id] = json!([0, 0]);
        }
        let mut seen = BTreeSet::new();
        let mut wires = vec![];
        'outer: for i in 0..99 {
            for j in 0..99 {
                if i == j {
                    continue;
                }
                let mut wire = [format!("r{i}.1"), format!("r{j}.2")];
                wire.sort();
                if seen.insert(wire.clone()) {
                    wires.push(wire);
                }
                if wires.len() == 200 {
                    break 'outer;
                }
            }
        }
        plan["wires"] = json!(wires);
        let report = check(&plan).unwrap();
        assert_eq!(report["graph"]["parts"].as_object().unwrap().len(), 100);
        assert_eq!(report["graph"]["wires"].as_array().unwrap().len(), 200);
    }

    #[test]
    fn static_checks_flag_shorts_and_polarity() {
        let mut plan = design();
        plan["parts"]["b"] = json!("LED");
        plan["wires"] = json!([["b.A", "uno.GND"], ["b.K", "uno.5V"]]);
        assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("reverse-biased"));
        plan["wires"] = json!([["uno.D2", "uno.D3"]]);
        assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("MCU pin short"));
        plan["wires"] = json!([["b.A", "b.K"]]);
        assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("Shorted part: b (LED)"));
    }

    fn graph(kind: &str, parts: &[(&str, &str)], wires: Value) -> Value {
        let mut part_map = json!({"uno": kind});
        let mut layout = json!({"uno": [0, 0]});
        for (i, (id, part)) in parts.iter().enumerate() {
            part_map[*id] = json!(part);
            layout[*id] = json!([20 + i as i32 * 40, 100]);
        }
        json!({"version":2,"parts":part_map,"layout":layout,"wires":wires})
    }

    fn led_graph(kind: &str, pin: u8) -> Value {
        let pin_net = format!("uno.{}{pin}", prefix(kind));
        let mut g = graph(
            kind,
            &[("r", "Resistor"), ("led", "LED")],
            json!([[pin_net, "r.1"], ["r.2", "led.A"], ["led.K", "uno.GND"]]),
        );
        g["properties"] = json!({"r":{"ohms":330},"led":{"color":"red"}});
        g
    }

    fn contact_graph(kind: &str, component: &str, pin: u8, active_high: bool, resistor: Option<&str>) -> Value {
        let signal = format!("uno.{}{pin}", prefix(kind));
        let rail = if low_voltage(kind) { "uno.3V3" } else { "uno.5V" };
        let mut parts = vec![("sw", component)];
        let mut wires = vec![json!([signal, "sw.A"])];
        if active_high {
            wires.push(json!(["sw.B", rail]));
        } else {
            wires.push(json!(["sw.B", "uno.GND"]));
        }
        if let Some(direction) = resistor {
            parts.push(("r", "Resistor"));
            let target = match direction {
                "pullup" => rail,
                "pulldown" => "uno.GND",
                "opposing" => {
                    if active_high {
                        rail
                    } else {
                        "uno.GND"
                    }
                }
                other => other,
            };
            wires.push(json!(["sw.A", "r.1"]));
            wires.push(json!(["r.2", target]));
        }
        let mut g = graph(kind, &parts, json!(wires));
        if resistor.is_some() {
            g["properties"] = json!({"r":{"ohms":10000}});
        }
        g
    }

    fn two_pull_graph(kind: &str, pin: u8) -> Value {
        let signal = format!("uno.{}{pin}", prefix(kind));
        let rail = if low_voltage(kind) { "uno.3V3" } else { "uno.5V" };
        let mut g = graph(
            kind,
            &[("sw", "Pushbutton"), ("r1", "Resistor"), ("r2", "Resistor")],
            json!([
                [signal, "sw.A"],
                ["sw.B", "uno.GND"],
                ["sw.A", "r1.1"],
                ["r1.2", rail],
                ["sw.A", "r2.1"],
                ["r2.2", rail]
            ]),
        );
        g["properties"] = json!({"r1":{"ohms":10000},"r2":{"ohms":10000}});
        g
    }

    #[test]
    fn all_profiles_validate_gpio_modes_conflicts_and_invalid_pins() {
        for board in crate::boards::BOARDS {
            let kind = wiring_kind(board.id).unwrap();
            let pfx = prefix(&kind);
            let label = |pin: u8| format!("{pfx}{pin}");

            let g = led_graph(&kind, 13);
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], true, "{}", result["issue"]);
            assert_eq!(result["interactive"]["outputs"]["led"], 13);
            let round: Value = serde_json::from_slice(&serde_json::to_vec(&result["graph"]).unwrap()).unwrap();
            let again = check(&round).unwrap();
            assert_eq!(again["interactive"], result["interactive"]);
            assert_eq!(again["graph"], result["graph"]);

            for (component, pin, toggle) in [("Pushbutton", 2, false), ("Switch", 3, true)] {
                let g = contact_graph(&kind, component, pin, false, None);
                let result = check(&g).unwrap();
                assert_eq!(result["ready"], true, "{}", result["issue"]);
                let contact = &result["interactive"]["inputs"]["sw"];
                assert_eq!(contact["pin"], pin);
                assert_eq!(contact["pull"], false);
                assert_eq!(contact["toggle"], toggle);
                assert!(contact.get("active_high").is_none());
                assert_eq!(result["interactive"]["inputs"]["sw"]["pin"], pin);
            }

            let g = contact_graph(&kind, "Pushbutton", 4, false, Some("pullup"));
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], true, "{}", result["issue"]);
            assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);
            assert!(result["interactive"]["inputs"]["sw"].get("active_high").is_none());

            let esp = esp_gpio(board.id).is_some();
            let g = contact_graph(&kind, "Pushbutton", 5, true, None);
            let result = check(&g).unwrap();
            if esp {
                assert_eq!(result["ready"], true, "{}", result["issue"]);
                let contact = &result["interactive"]["inputs"]["sw"];
                assert_eq!(contact["pull"], false);
                assert_eq!(contact["active_high"], true);
            } else {
                assert_eq!(result["ready"], false);
                assert!(result["interactive"].is_null());
                let issue = result["issue"].as_str().unwrap();
                for expected in [
                    board.id,
                    board.name,
                    &label(5),
                    "needs a pull-down resistor to GND",
                    "AVR has no internal pull-down",
                    "floating",
                    "INPUT",
                    "Fix",
                ] {
                    assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
                }
            }
            let g = contact_graph(&kind, "Pushbutton", 5, true, Some("pulldown"));
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], true, "{}", result["issue"]);
            assert_eq!(result["interactive"]["inputs"]["sw"]["active_high"], true);
            assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);

            for (active_high, direction) in [(true, "opposing"), (false, "opposing")] {
                let g = contact_graph(&kind, "Pushbutton", 5, active_high, Some(direction));
                let result = check(&g).unwrap();
                assert_eq!(result["ready"], false, "{kind} active_high={active_high}");
                let issue = result["issue"].as_str().unwrap();
                for expected in [board.id, board.name, &label(5), "Conflicting pull resistor", "GND", "Fix"] {
                    assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
                }
            }

            let rail = if low_voltage(&kind) { "3V3" } else { "5V" };
            for (common, target) in [("GND", rail), (rail, "GND")] {
                let mut g = two_pull_graph(&kind, 4);
                g["wires"][1][1] = json!(format!("uno.{common}"));
                g["wires"][3][1] = json!(format!("uno.{target}"));
                let result = check(&g).unwrap();
                assert_eq!(result["ready"], false, "{kind}");
                let issue = result["issue"].as_str().unwrap();
                for expected in [board.id, board.name, &label(4), "Conflicting pull resistors", "r1", "r2", "Fix"]
                {
                    assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
                }
                assert!(issue.contains(&format!("from sw.A to {target}")), "{issue}");
                assert!(!issue.contains("internal pull"), "{issue}");
            }

            let mut g = led_graph(&kind, 13);
            let bad = if esp { "GPIO63".to_owned() } else { format!("D{}", gpio_count(board.id).unwrap()) };
            g["wires"] = json!([[format!("uno.{bad}"), "r.1"], ["r.2", "led.A"], ["led.K", "uno.GND"]]);
            let error = check(&g).unwrap_err().to_string();
            for expected in ["Unknown pin", board.id, board.name, &bad, "Fix"] {
                assert!(error.contains(expected), "{kind}: missing {expected:?} in {error}");
            }

            let pin13 = format!("uno.{pfx}13");
            let mut no_resistor = graph(&kind, &[("led", "LED")], json!([[pin13, "led.A"], ["led.K", "uno.GND"]]));
            no_resistor["properties"] = json!({"led":{"color":"red"}});
            let result = check(&no_resistor).unwrap();
            assert_eq!(result["ready"], false, "{kind}");
            let issue = result["issue"].as_str().unwrap();
            for expected in [board.id, "led.A", "series resistor", "Fix"] {
                assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
            }

            let pin2 = format!("uno.{pfx}2");
            let shared = graph(
                &kind,
                &[("a", "Pushbutton"), ("b", "Pushbutton")],
                json!([[pin2.clone(), "a.A"], ["a.B", "uno.GND"], [pin2, "b.A"], ["b.B", "uno.GND"]]),
            );
            let result = check(&shared).unwrap();
            assert_eq!(result["ready"], false, "{kind}");
            let issue = result["issue"].as_str().unwrap();
            for expected in [board.id, &label(2), "shared by", "use separate pins", "Fix"] {
                assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
            }
        }
    }

    #[test]
    fn all_profiles_enforce_esp_input_only_and_external_pulls() {
        let mut checked = 0;
        for board in crate::boards::BOARDS {
            let Some((valid, outputs)) = esp_gpio(board.id) else { continue };
            let kind = wiring_kind(board.id).unwrap();
            let pfx = prefix(&kind);
            let input_only = valid & !outputs;
            for pin in (0..64).filter(|pin| input_only & (1u64 << pin) != 0) {
                checked += 1;
                let label = format!("{pfx}{pin}");
                let g = led_graph(&kind, pin as u8);
                let result = check(&g).unwrap();
                assert_eq!(result["ready"], false, "{kind} {label}");
                let issue = result["issue"].as_str().unwrap();
                for expected in [board.id, board.name, &label, "input only", "output-capable", "Fix"] {
                    assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
                }
                for active_high in [false, true] {
                    let g = contact_graph(&kind, "Pushbutton", pin as u8, active_high, None);
                    let result = check(&g).unwrap();
                    if board.id == "esp32s2" {
                        assert_eq!(pin, 46);
                        assert_eq!(result["ready"], true, "{}", result["issue"]);
                        let contact = &result["interactive"]["inputs"]["sw"];
                        assert_eq!(contact["pull"], false);
                        assert_eq!(contact["active_high"] == true, active_high);
                    } else {
                        assert_eq!(result["ready"], false, "{kind} {label}");
                        let issue = result["issue"].as_str().unwrap();
                        for expected in [
                            board.id,
                            board.name,
                            &label,
                            "needs an external pull resistor",
                            "floating input",
                            "Fix",
                        ] {
                            assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
                        }
                    }
                    let wrong = contact_graph(&kind, "Pushbutton", pin as u8, active_high, Some("opposing"));
                    let wrong = check(&wrong).unwrap();
                    let issue = wrong["issue"].as_str().unwrap();
                    assert!(
                        issue.contains(if active_high {
                            "to GND for a pull-down"
                        } else {
                            "to 3V3 and use INPUT"
                        }),
                        "{issue}"
                    );
                    assert!(!issue.contains("INPUT_PULL"), "{issue}");
                    let direction = if active_high { "pulldown" } else { "pullup" };
                    let g = contact_graph(&kind, "Pushbutton", pin as u8, active_high, Some(direction));
                    let result = check(&g).unwrap();
                    assert_eq!(result["ready"], true, "{}", result["issue"]);
                    assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);
                    assert_eq!(
                        result["interactive"]["inputs"]["sw"]["active_high"] == true,
                        active_high,
                        "{kind} {label}"
                    );
                }
            }
        }
        assert_eq!(checked, 5 * 6 + 1, "five classic profiles and S2 GPIO46");
    }

    const CLASSIC_ADC: &[(u8, u8, u8)] = &[
        (0, 2, 1),
        (2, 2, 2),
        (4, 2, 0),
        (12, 2, 5),
        (13, 2, 4),
        (14, 2, 6),
        (15, 2, 3),
        (25, 2, 8),
        (26, 2, 9),
        (27, 2, 7),
        (32, 1, 4),
        (33, 1, 5),
        (34, 1, 6),
        (35, 1, 7),
        (36, 1, 0),
        (37, 1, 1),
        (38, 1, 2),
        (39, 1, 3),
    ];
    const S2_ADC: &[(u8, u8, u8)] = &[
        (1, 1, 0),
        (2, 1, 1),
        (3, 1, 2),
        (4, 1, 3),
        (5, 1, 4),
        (6, 1, 5),
        (7, 1, 6),
        (8, 1, 7),
        (9, 1, 8),
        (10, 1, 9),
        (11, 2, 0),
        (12, 2, 1),
        (13, 2, 2),
        (14, 2, 3),
        (15, 2, 4),
        (16, 2, 5),
        (17, 2, 6),
        (18, 2, 7),
        (19, 2, 8),
        (20, 2, 9),
    ];
    const S3_ADC: &[(u8, u8, u8)] = &[
        (1, 1, 0),
        (2, 1, 1),
        (3, 1, 2),
        (4, 1, 3),
        (5, 1, 4),
        (6, 1, 5),
        (7, 1, 6),
        (8, 1, 7),
        (9, 1, 8),
        (10, 1, 9),
        (11, 2, 0),
        (12, 2, 1),
        (13, 2, 2),
        (14, 2, 3),
        (15, 2, 4),
        (16, 2, 5),
        (17, 2, 6),
        (18, 2, 7),
        (19, 2, 8),
        (20, 2, 9),
    ];
    const C3_ADC: &[(u8, u8, u8)] = &[(0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3), (4, 1, 4), (5, 2, 0)];
    const C6_ADC: &[(u8, u8, u8)] = &[(0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3), (4, 1, 4), (5, 1, 5), (6, 1, 6)];

    fn mapped(board: &str) -> Vec<(u8, u8, u8)> {
        let mut pins: Vec<_> =
            (0..=u8::MAX).filter_map(|pin| esp_adc(board, pin).map(|adc| (pin, adc.unit, adc.channel))).collect();
        pins.sort_unstable();
        pins
    }

    #[test]
    fn esp_adc_mapping_matches_headers_for_each_chip_family_and_profile() {
        for board in ["esp32", "esp32cam", "nodemcu-32s", "esp32doit-devkit-v1", "lolin32"] {
            assert_eq!(mapped(board), CLASSIC_ADC, "{board}");
        }
        assert_eq!(mapped("esp32s2"), S2_ADC);
        assert_eq!(mapped("esp32s3"), S3_ADC);
        assert_eq!(mapped("esp32c3"), C3_ADC);
        assert_eq!(mapped("esp32c6"), C6_ADC);
        let profiles: Vec<_> =
            crate::boards::BOARDS.iter().filter(|b| esp_gpio(b.id).is_some()).map(|b| b.id).collect();
        assert_eq!(profiles.len(), 9);
        for id in ["uno", "nano", "mega2560", "unknown", ""] {
            assert_eq!(mapped(id), Vec::new(), "{id}");
            assert_eq!(esp_adc_pin(id, EspAdc { unit: 1, channel: 0 }), None);
        }
    }

    #[test]
    fn esp_adc_pins_and_channels_are_unique_valid_and_bidirectional() {
        for board in crate::boards::BOARDS {
            let Some((valid, outputs)) = esp_gpio(board.id) else { continue };
            let table = mapped(board.id);
            let mut pins = BTreeSet::new();
            let mut channels = BTreeSet::new();
            for &(pin, unit, channel) in &table {
                assert!(pin < 64);
                assert_ne!(valid & (1u64 << pin), 0, "{} GPIO{pin}", board.id);
                assert!(pins.insert(pin), "{} duplicate GPIO{pin}", board.id);
                assert!(channels.insert((unit, channel)), "{} duplicate ADC{unit} ch{channel}", board.id);
                assert!(matches!(unit, 1 | 2));
                assert!(channel < 10);
                assert_eq!(esp_adc(board.id, pin), Some(EspAdc { unit, channel }));
                assert_eq!(esp_adc_pin(board.id, EspAdc { unit, channel }), Some(pin));
            }
            for unit in 0..=3u8 {
                for channel in 0..=15u8 {
                    let expected =
                        table.iter().find(|&&(_, u, c)| u == unit && c == channel).map(|&(pin, _, _)| pin);
                    assert_eq!(esp_adc_pin(board.id, EspAdc { unit, channel }), expected);
                }
            }
            for pin in 0..=63u8 {
                let expected =
                    table.iter().find(|&&(p, _, _)| p == pin).map(|&(_, unit, channel)| EspAdc { unit, channel });
                assert_eq!(esp_adc(board.id, pin), expected, "{} GPIO{pin}", board.id);
            }
            assert_eq!(esp_adc(board.id, 64), None);
            assert_eq!(esp_adc(board.id, u8::MAX), None);
            let kind = wiring_kind(board.id).unwrap();
            for pin in (0..=63u8).filter(|p| outputs & (1u64 << p) == 0 && valid & (1u64 << p) != 0) {
                assert!(!analog_only(&kind, &format!("uno.GPIO{pin}")));
            }
            if let Some(&(pin, _, _)) = table.iter().find(|&&(p, _, _)| outputs & (1u64 << p) != 0) {
                let g = led_graph(&kind, pin);
                let result = check(&g).unwrap();
                assert_eq!(result["ready"], true, "{} GPIO{pin}: {}", board.id, result["issue"]);
                assert_eq!(result["interactive"]["outputs"]["led"], pin);
            }
        }
        for pin in 34..=39 {
            assert!(esp_adc("esp32", pin).is_some());
            assert_eq!(esp_gpio("esp32").unwrap().1 & (1u64 << pin), 0);
        }
        let classic = mapped("esp32");
        assert!(!classic.contains(&(1, 1, 0)));
        assert_eq!(esp_adc_pin("esp32", EspAdc { unit: 1, channel: 8 }), None);
        assert_eq!(esp_adc_pin("esp32c3", EspAdc { unit: 2, channel: 1 }), None);
        assert_eq!(esp_adc_pin("esp32c6", EspAdc { unit: 2, channel: 0 }), None);
        assert_eq!(esp_adc_pin("esp32s2", EspAdc { unit: 1, channel: 10 }), None);
        assert_eq!(esp_adc_pin("esp32s3", EspAdc { unit: 0, channel: 0 }), None);
        assert!(analog_only(&wiring_kind("nano").unwrap(), "uno.A6"));
        assert!(analog_only(&wiring_kind("nano").unwrap(), "uno.A7"));
    }

    #[test]
    fn esp_adc_mapping_rejects_invalid_endpoints_and_pin_shorts() {
        for (board, bad) in [
            ("esp32", "uno.GPIO40"),
            ("esp32", "uno.GPIO46"),
            ("esp32", "uno.GPIO"),
            ("esp32", "uno.GPIO36x"),
            ("esp32s2", "uno.GPIO22"),
            ("esp32s2", "uno.GPIO47"),
            ("esp32c3", "uno.GPIO22"),
            ("esp32c6", "uno.GPIO31"),
            ("esp32", "uno.A0"),
        ] {
            let kind = wiring_kind(board).unwrap();
            let g = graph(&kind, &[("b", "Pushbutton")], json!([[bad, "b.A"], ["b.B", "uno.GND"]]));
            let error = check(&g).unwrap_err().to_string();
            for expected in ["Unknown pin", bad, "Fix"] {
                assert!(error.contains(expected), "{board} {bad}: missing {expected} in {error}");
            }
        }
        for (board, a, b) in [("esp32", "uno.GPIO36", "uno.GPIO4"), ("esp32s2", "uno.GPIO10", "uno.GPIO11")] {
            let kind = wiring_kind(board).unwrap();
            let g = graph(&kind, &[("sw", "Pushbutton")], json!([[a, "sw.A"], [b, "sw.A"], ["sw.B", "uno.GND"]]));
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], false, "{board}");
            let issue = result["issue"].as_str().unwrap();
            for expected in
                ["Possible MCU pin short", a.strip_prefix("uno.").unwrap(), b.strip_prefix("uno.").unwrap()]
            {
                assert!(issue.contains(expected), "{board}: missing {expected} in {issue}");
            }
        }
    }

    #[test]
    fn esp_adc_pins_remain_digital_and_input_only_rules_still_apply() {
        for board in crate::boards::BOARDS {
            let Some((_, outputs)) = esp_gpio(board.id) else { continue };
            let kind = wiring_kind(board.id).unwrap();
            for (pin, mapping) in (0..=63u8).filter_map(|pin| esp_adc(board.id, pin).map(|adc| (pin, adc))) {
                assert!(!analog_only(&kind, &format!("uno.GPIO{pin}")));
                let input = contact_graph(&kind, "Pushbutton", pin, false, Some("pullup"));
                let result = check(&input).unwrap();
                assert_eq!(result["ready"], true, "{} GPIO{pin}: {}", board.id, result["issue"]);
                assert_eq!(result["interactive"]["inputs"]["sw"]["pin"], pin);
                let high = contact_graph(&kind, "Pushbutton", pin, true, Some("pulldown"));
                let result = check(&high).unwrap();
                assert_eq!(result["ready"], true, "{} GPIO{pin} active-high: {}", board.id, result["issue"]);
                let result = check(&led_graph(&kind, pin)).unwrap();
                if outputs & (1u64 << pin) != 0 {
                    assert_eq!(result["ready"], true, "{} GPIO{pin} output: {}", board.id, result["issue"]);
                    assert_eq!(result["interactive"]["outputs"]["led"], pin);
                } else {
                    assert_eq!(result["ready"], false, "{} GPIO{pin}", board.id);
                    assert!(result["issue"].as_str().unwrap().contains("input only"));
                }
                assert_eq!(esp_adc(board.id, pin), Some(mapping));
            }
        }
    }

    #[test]
    fn esp_adc_capabilities_separate_physical_mapping_from_driver_availability() {
        assert_eq!(
            esp_adc_capability("esp32c3", 5),
            Some(EspAdcCapability { adc: EspAdc { unit: 2, channel: 0 }, firmware: EspAdcFirmware::Restricted })
        );
        assert_eq!(esp_adc_capability("esp32c3", 5).unwrap().warning(), Some(ESP_ADC2_FIRMWARE_RESTRICTED));
        assert_eq!(
            esp_adc_capability("esp32c3", 0),
            Some(EspAdcCapability {
                adc: EspAdc { unit: 1, channel: 0 },
                firmware: EspAdcFirmware::NoKnownRestriction
            })
        );
        assert_eq!(esp_adc_capability("esp32c3", 0).unwrap().warning(), None);
        assert_eq!(
            esp_adc_capability("esp32", 36),
            Some(EspAdcCapability {
                adc: EspAdc { unit: 1, channel: 0 },
                firmware: EspAdcFirmware::NoKnownRestriction
            })
        );
        assert_eq!(
            esp_adc_capability("esp32", 4),
            Some(EspAdcCapability {
                adc: EspAdc { unit: 2, channel: 0 },
                firmware: EspAdcFirmware::NoKnownRestriction
            })
        );
        assert_eq!(esp_adc_capability("esp32", 23), None);
        assert_eq!(esp_adc_capability("esp32c3", 6), None);
        assert_eq!(esp_adc_capability("esp32c3", 64), None);
        assert_eq!(esp_adc_capability("nano", 0), None);
        assert_eq!(esp_adc_capability("unknown", 0), None);
        for board in crate::boards::BOARDS {
            let Some((valid, _)) = esp_gpio(board.id) else { continue };
            for pin in 0..=63u8 {
                let mapped = esp_adc(board.id, pin);
                let capability = esp_adc_capability(board.id, pin);
                assert_eq!(capability.map(|c| c.adc), mapped, "{} GPIO{pin}", board.id);
                if let Some(cap) = capability {
                    let restricted = board.id == "esp32c3" && cap.adc.unit == 2;
                    assert_eq!(cap.firmware == EspAdcFirmware::Restricted, restricted, "{} GPIO{pin}", board.id);
                    assert_eq!(cap.warning().is_some(), restricted, "{} GPIO{pin}", board.id);
                } else {
                    assert!(mapped.is_none(), "{} GPIO{pin}", board.id);
                }
                if valid & (1u64 << pin) == 0 {
                    assert!(esp_adc_capability(board.id, pin).is_none());
                    assert!(esp_gpio_direction(board.id, pin).is_none());
                }
            }
        }
    }

    #[test]
    fn esp_gpio_direction_reports_input_only_and_bidirectional_pins() {
        assert_eq!(esp_gpio_direction("esp32", 36), Some(EspGpioDirection::InputOnly));
        assert_eq!(esp_gpio_direction("esp32", 34), Some(EspGpioDirection::InputOnly));
        assert_eq!(esp_gpio_direction("esp32", 23), Some(EspGpioDirection::InputOutput));
        assert_eq!(esp_gpio_direction("esp32s2", 46), Some(EspGpioDirection::InputOnly));
        assert_eq!(esp_gpio_direction("esp32c3", 5), Some(EspGpioDirection::InputOutput));
        assert_eq!(esp_gpio_direction("esp32c6", 6), Some(EspGpioDirection::InputOutput));
        assert_eq!(esp_gpio_direction("esp32", 40), None);
        assert_eq!(esp_gpio_direction("esp32c3", 22), None);
        assert_eq!(esp_gpio_direction("esp32", 64), None);
        assert_eq!(esp_gpio_direction("uno", 2), None);
        assert_eq!(esp_gpio_direction("unknown", 2), None);
        for board in crate::boards::BOARDS {
            let Some((valid, outputs)) = esp_gpio(board.id) else { continue };
            for pin in 0..=63u8 {
                let expected = (valid & (1u64 << pin) != 0).then_some(if outputs & (1u64 << pin) == 0 {
                    EspGpioDirection::InputOnly
                } else {
                    EspGpioDirection::InputOutput
                });
                assert_eq!(esp_gpio_direction(board.id, pin), expected, "{} GPIO{pin}", board.id);
            }
        }
    }
}
