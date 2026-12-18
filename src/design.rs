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

fn low_voltage(kind: &str) -> bool {
    kind.starts_with("ESP ") || matches!(wiring_board(kind), Some("pro328-8" | "pro168-8" | "fio"))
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
        UNO => [79, 183],
        kind if wiring_board(kind).is_some() => {
            let rows = labels(kind).len().div_ceil(2) as i32;
            [79, 183 + (rows - 12).max(0) * 14]
        }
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    rotations: BTreeMap<String, u16>,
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
fn wiring_issue(nets: &Nets, parts: &BTreeMap<String, String>) -> Option<String> {
    for net in nets {
        let signals: Vec<&str> = net
            .iter()
            .filter_map(|pin| {
                let (id, label) = pin.split_once('.')?;
                (id == "uno" && (label.starts_with(['D', 'A']) || label.starts_with("GPIO"))).then_some(label)
            })
            .collect();
        if signals.len() > 1 {
            return Some(format!("Possible MCU pin short: {}", signals.join(", ")));
        }
    }
    for (id, kind) in parts {
        let kind = component(kind).0;
        if id == "uno" || matches!(kind, "Pushbutton" | "Switch" | "Junction") {
            continue;
        }
        let labels = PARTS.iter().find(|part| part.0 == kind).map(|part| part.1).unwrap_or(&[]);
        if labels.len() == 2 && connected(nets, &format!("{id}.{}", labels[0]), &format!("{id}.{}", labels[1])) {
            return Some(format!("Shorted part: {id} ({kind})"));
        }
        if matches!(kind, "LED" | "Diode") {
            let anode = format!("{id}.A");
            let cathode = format!("{id}.K");
            if connected(nets, &anode, "uno.GND")
                && (connected(nets, &cathode, "uno.5V") || connected(nets, &cathode, "uno.3V3"))
            {
                return Some(format!("{kind} {id} is reverse-biased"));
            }
        }
    }
    None
}

pub fn describe(bytes: &[u8]) -> crate::Result<Value> {
    if bytes.len() > 65536 {
        return Err("Circuit exceeds 64 KiB".into());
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
                            return Err(format!("Connect {terminal} in series with a channel or supply"));
                        }
                    }
                    if connected(&nodes, &a, &b) {
                        return Err(format!("Bypassed {kind} {id}"));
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
        if links && let Some(issue) = supply_conflict(&nodes).or_else(|| wiring_issue(&nodes, &self.parts)) {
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
                    return Err(format!("Wire {id} between GND and a supply or digital channel"));
                };
                let battery = self
                    .parts
                    .iter()
                    .any(|(name, kind)| kind == "Battery" && connected(&nodes, high, &format!("{name}.+")));
                if !battery
                    && !["uno.5V", "uno.3V3"].iter().any(|p| connected(&nodes, high, p))
                    && !(0..70).any(|n| connected(&nodes, high, &format!("uno.{}{n}", prefix(&self.parts["uno"]))))
                {
                    return Err(format!("Wire {high} to 5V, 3V3 or a digital channel"));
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
        if self.parts.len() == 1 && self.wires.is_empty() {
            return Ok(json!({"inputs":{}, "outputs":{}}));
        }
        let mut digital = self.clone();
        let mut wires = nets.clone();
        let adc = analog::adc::Plan::partition(&mut digital, &mut wires)?;
        digital.channels(&wires, adc)
    }

    fn channels(&self, nets: &Nets, adc: Option<analog::adc::Plan>) -> Result<Value, String> {
        let mut nodes = self.digital_nets(nets)?;
        let same = |a: &str, b: &str| connected(&nodes, a, b);
        let ground = "uno.GND";
        let mut expected = vec![];
        let mut resistors = BTreeSet::new();
        let low = low_voltage(&self.parts["uno"]);
        let rail = if low { "uno.3V3" } else { "uno.5V" };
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
                        return Err(format!("Use a {rating} battery for digital pull-ups ({id})"));
                    }
                    let minus = format!("{id}.-");
                    if !same(&minus, ground) {
                        return Err(format!("Wire {minus} to GND"));
                    }
                    join(&mut expected, minus, ground.into());
                    let plus = format!("{id}.+");
                    if same(&plus, "uno.3V3") || sources.iter().any(|rail| same(&plus, rail)) {
                        return Err(format!("Supply conflict: keep {plus} separate from other sources"));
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
                .ok_or_else(|| format!("Wire {pin} to {rail} or a separate {rating} battery positive"))
        };
        let prefix = prefix(&self.parts["uno"]);
        let mut used = BTreeMap::new();
        let mut gpio = |signal: &str, id: &str| -> Result<u8, String> {
            let pin = (0..70)
                .find(|i| same(signal, &format!("uno.{prefix}{i}")))
                .ok_or_else(|| format!("Wire {signal} to a digital pin"))?;
            if let Some(other) = used.insert(pin, id.to_owned()) {
                return Err(format!("{prefix}{pin} shared by {other} and {id} · use separate pins"));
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
            let active_high = matches!(kind, "Pushbutton" | "Switch") && supply(&common).is_ok();
            if active_high {
                join(&mut expected, common.clone(), supply(&common)?);
            } else {
                if !same(&common, ground) {
                    return Err(format!("Wire {common} to board GND"));
                }
                join(&mut expected, common, ground.into());
            }
            let resistor = resistors.iter().find_map(|&r| {
                let x = format!("{r}.1");
                let y = format!("{r}.2");
                if same(&x, &signal) {
                    Some((r, x, y))
                } else if same(&y, &signal) {
                    Some((r, y, x))
                } else {
                    None
                }
            });
            let pull = resistor.is_some() || kind == "Potentiometer";
            if let Some((r, near, far)) = resistor {
                resistors.remove(r);
                join(&mut expected, near, signal.clone());
                if input {
                    if kind == "Potentiometer" {
                        return Err(format!("Wire {id}.W directly to a digital pin without a pull-up"));
                    }
                    if active_high {
                        if !same(&far, ground) {
                            return Err(format!("Wire {far} to GND for a pull-down"));
                        }
                        join(&mut expected, far, ground.into());
                    } else {
                        join(&mut expected, far.clone(), supply(&far)?);
                    }
                } else {
                    signal = far;
                }
            } else if !input && kind != "Buzzer" {
                return Err(format!("Wire {signal} through a series resistor to a digital pin"));
            }
            let pin = gpio(&signal, id)?;
            if let Some((_, outputs)) = wiring_board(&self.parts["uno"]).and_then(esp_gpio) {
                if !input && outputs & (1 << pin) == 0 {
                    return Err(format!("GPIO{pin} is input only"));
                }
                if input && !pull && (34..=39).contains(&pin) && outputs & (1 << pin) == 0 {
                    return Err(format!("GPIO{pin} needs an external pull resistor"));
                }
            } else if active_high && !pull {
                return Err(format!("D{pin} needs a pull-down resistor to GND. AVR has no internal pull-down"));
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
            return Err("Add a digital input or output on a digital pin".into());
        }
        if let Some(id) = resistors.first() {
            return Err(format!("Unused resistor {id} · use one per LED or pull resistor"));
        }
        expected.sort();
        nodes.sort();
        if nodes != expected {
            return Err("Unexpected branch or short in digital circuit".into());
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
        if self.parts.len() > 128 || self.wires.len() > 256 {
            return Err("Use at most 128 parts including the board and 256 wires".into());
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
        let board_pins = labels(&self.parts["uno"]);
        let board_labels = board_pins.iter().map(String::as_str).collect::<Vec<_>>();
        let mut pins = BTreeMap::new();
        let mut endpoints = BTreeSet::new();
        for (id, kind) in &self.parts {
            if id.is_empty() || id.len() > 16 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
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
                return Err("Choose different pins".into());
            }
            for pin in wire.iter() {
                let (id, label) = pin.split_once('.').ok_or("Missing pin")?;
                if !pins.get(id).is_some_and(|labels| labels.contains(&label)) {
                    return Err(format!("Unknown pin {pin}").into());
                }
                endpoints.remove(pin);
            }
            join(&mut nets, wire[0].clone(), wire[1].clone());
        }
        self.wires.sort();
        if self.wires.windows(2).any(|w| w[0] == w[1]) {
            return Err("Duplicate wire".into());
        }
        // A wired ground symbol names the common board return everywhere.
        for (id, kind) in &self.parts {
            if kind == "Ground" && !endpoints.contains(&format!("{id}.GND")) {
                join(&mut nets, format!("{id}.GND"), "uno.GND".into());
            }
        }
        if self.parts["uno"] == UNO {
            for n in 0..6 {
                if nets.iter().any(|net| net.contains(&format!("uno.A{n}")))
                    && nets.iter().any(|net| net.contains(&format!("uno.D{}", 14 + n)))
                {
                    return Err(format!("A{n} and D{} share one pin. Use only one name.", 14 + n).into());
                }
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
            .or_else(|| wiring_issue(&nets, &self.parts))
            .or_else(|| closed.as_ref().and_then(supply_conflict).map(|s| format!("{s} with switches closed")))
            .or_else(|| {
                endpoints.first().map(|pin| format!("{} unwired pins, starting with {pin}", endpoints.len()))
            });
        let plan = warning.map_or_else(|| self.interactive(&nets), Err);
        let issue = match &plan {
            Ok(_) => String::new(),
            Err(reason) => format!("F5 digital · {reason}"),
        };
        let identity = if self.properties.is_empty() {
            json!([self.version, self.parts, nets])
        } else {
            json!([self.version, self.parts, nets, self.properties])
        };
        Ok(json!({"graph":self,"pins":pins,"nets":nets,"ready":plan.is_ok(),"interactive":plan.ok(),"issue":issue,
            "connectivity_sha256":sha(identity.to_string().as_bytes())}))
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
}
