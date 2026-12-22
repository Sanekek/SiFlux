//! Desktop wiring plans and the supported digital topology.
pub mod analog;
mod pins;
mod proposal;
pub use pins::*;
pub use proposal::{project, propose};

use crate::live::sha;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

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
mod tests;
