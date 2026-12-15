//! Desktop wiring plans and the supported active-low digital topology.
mod proposal;
pub use proposal::{project, propose};

use crate::live::sha;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const UNO: &str = "Uno Rev3";
const BOARD: &[&str] = &[
    "5V", "D2", "GND", "D13", "3V3", "D0", "D1", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10",
    "D11", "D12", "A0", "A1", "A2", "A3", "A4", "A5",
];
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
const SIGNALS: &[&str] = &[
    "D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10", "D11", "D12", "D13", "A0",
    "A1", "A2", "A3", "A4", "A5",
];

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
            (
                Self::Ohms(1..=1_000_000_000),
                "Resistor" | "Potentiometer" | "Photoresistor"
            ) | (Self::Picofarads(1..=1_000_000_000), "Capacitor")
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
    let mut joined = BTreeSet::from([a.clone(), b.clone()]);
    nets.retain(|net| {
        if net.contains(&a) || net.contains(&b) {
            joined.extend(net.iter().cloned());
            false
        } else {
            true
        }
    });
    nets.push(joined);
}

fn supply_conflict(nets: &Nets) -> Option<String> {
    nets.iter().find_map(|net| {
        let rails: Vec<_> = ["uno.GND", "uno.5V", "uno.3V3"]
            .into_iter()
            .filter(|p| net.contains(*p))
            .collect();
        (rails.len() > 1).then(|| format!("Supply conflict: {}", rails.join(", ")))
    })
}

fn connected(nets: &Nets, a: &str, b: &str) -> bool {
    nets.iter().any(|net| net.contains(a) && net.contains(b))
}

// Topology only. No pin direction, component rating or electrical model is assumed.
fn wiring_issue(nets: &Nets, parts: &BTreeMap<String, String>) -> Option<String> {
    for net in nets {
        let mut signals: Vec<&str> = net
            .iter()
            .filter_map(|pin| {
                let (id, label) = pin.split_once('.')?;
                (id == "uno" && SIGNALS.contains(&label)).then_some(label)
            })
            .collect();
        signals.sort_unstable();
        if signals.len() > 1 {
            return Some(format!("Possible MCU pin short: {}", signals.join(", ")));
        }
    }
    for (id, kind) in parts {
        let kind = component(kind).0;
        if id == "uno" || matches!(kind, "Pushbutton" | "Switch" | "Junction") {
            continue;
        }
        let labels = PARTS
            .iter()
            .find(|part| part.0 == kind)
            .map(|part| part.1)
            .unwrap_or(&[]);
        if labels.len() == 2
            && connected(
                nets,
                &format!("{id}.{}", labels[0]),
                &format!("{id}.{}", labels[1]),
            )
        {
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
    let mut components = BTreeMap::new();
    if let Some(parts) = response["graph"]["parts"].as_object() {
        for (id, part) in parts {
            let (kind, default) = component(part.as_str().unwrap_or_default());
            let property = &response["graph"]["properties"][id];
            let value = if property.is_null() {
                json!(default)
            } else {
                property.clone()
            };
            components.insert(id.clone(), json!({"kind":kind,"value":value}));
        }
    }
    response["components"] = json!(components);
    if design.version == 2 {
        response["library"] = json!(PARTS.iter().copied().collect::<BTreeMap<_, _>>());
    }
    Ok(response)
}

impl Design {
    // Compare complete nets, so a stray branch cannot silently disappear.
    fn interactive(&self, nets: &Nets) -> Result<Value, String> {
        let mut nodes = nets.clone();
        let mut resistors = BTreeSet::new();
        for (id, part) in &self.parts {
            match component(part).0 {
                UNO | "Pushbutton" | "Switch" | "LED" => (),
                "Junction" => {
                    for net in &mut nodes {
                        net.remove(&format!("{id}.J"));
                    }
                }
                "Resistor" => {
                    resistors.insert(id);
                }
                _ => return Err(format!("Unsupported part: {id} ({part})")),
            }
        }
        let same = |a: &str, b: &str| connected(&nodes, a, b);
        let mut expected = vec![];
        let mut used = BTreeMap::new();
        let mut gpio = |signal: &str, id: &str| -> Result<u8, String> {
            let pin = (2..=13)
                .find(|i| same(signal, &format!("uno.D{i}")))
                .ok_or_else(|| format!("Wire {signal} to D2–D13"))?;
            if let Some(other) = used.insert(pin, id.to_owned()) {
                return Err(format!(
                    "D{pin} shared by {other} and {id} · use separate pins"
                ));
            }
            Ok(pin)
        };
        let mut inputs = BTreeMap::new();
        let mut outputs = BTreeMap::new();
        let ground = "uno.GND";
        for (id, part) in &self.parts {
            let kind = component(part).0;
            let input = matches!(kind, "Pushbutton" | "Switch");
            if !input && kind != "LED" {
                continue;
            }
            let mut signal = format!("{id}.A");
            let mut common = format!("{id}.{}", if input { "B" } else { "K" });
            if input && same(&signal, ground) {
                std::mem::swap(&mut signal, &mut common)
            }
            if !same(&common, ground) {
                return Err(format!("Wire {common} to Uno GND"));
            }
            join(&mut expected, common, ground.into());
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
            let pull = resistor.is_some();
            if let Some((r, near, far)) = resistor {
                resistors.remove(r);
                join(&mut expected, near, signal.clone());
                if input {
                    if !same(&far, "uno.5V") {
                        return Err(format!("Wire {far} to 5V for the pull-up on {id}"));
                    }
                    join(&mut expected, far, "uno.5V".into());
                } else {
                    signal = far;
                }
            } else if !input {
                return Err(format!("Wire {signal} through a series resistor to D2–D13"));
            }
            let pin = gpio(&signal, id)?;
            join(&mut expected, signal, format!("uno.D{pin}"));
            if input {
                inputs.insert(id, json!({"pin":pin,"pull":pull,"toggle":kind=="Switch"}));
            } else {
                outputs.insert(id, pin);
            }
        }
        if inputs.is_empty() && outputs.is_empty() {
            return Err("Add a button, switch or LED".into());
        }
        if let Some(id) = resistors.first() {
            return Err(format!("Unused resistor {id} · use one per LED or pull-up"));
        }
        expected.sort();
        nodes.sort();
        if nodes != expected {
            return Err("Unexpected branch or short in digital circuit".into());
        }
        Ok(json!({"inputs":inputs,"outputs":outputs}))
    }

    fn validate(&mut self) -> crate::Result<Value> {
        if self.version != 2 || self.parts.get("uno").map(String::as_str) != Some(UNO) {
            return Err("Expected a version 2 Uno Rev3 design".into());
        }
        if self.parts.len() > 128 || self.wires.len() > 256 {
            return Err("Use at most 128 parts including Uno and 256 wires".into());
        }
        if self.layout.keys().ne(self.parts.keys())
            || self
                .layout
                .values()
                .flatten()
                .any(|x| !(-4096..=4096).contains(x))
        {
            return Err("Place each part within ±4096".into());
        }
        for (id, degrees) in &self.rotations {
            if !self.parts.contains_key(id) || !matches!(degrees, 0 | 90 | 180 | 270) {
                return Err(
                    format!("Expected an existing part and a quarter turn for {id}").into(),
                );
            }
        }
        for (id, value) in &self.properties {
            if !self
                .parts
                .get(id)
                .is_some_and(|part| value.valid_for(component(part).0))
            {
                return Err(
                    format!("Invalid property for {id} or value outside 1–1000000000").into(),
                );
            }
        }
        let mut pins = BTreeMap::new();
        let mut endpoints = BTreeSet::new();
        for (id, kind) in &self.parts {
            if id.is_empty() || id.len() > 16 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err("Invalid part ID".into());
            }
            let labels = if id == "uno" {
                BOARD
            } else {
                PARTS
                    .iter()
                    .find(|p| p.0 == component(kind).0)
                    .ok_or("Unknown component")?
                    .1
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
                    return Err("Unknown pin".into());
                }
                endpoints.remove(pin);
            }
            join(&mut nets, wire[0].clone(), wire[1].clone());
        }
        self.wires.sort();
        if self.wires.windows(2).any(|w| w[0] == w[1]) {
            return Err("Duplicate wire".into());
        }
        nets.sort();
        let mut closed = nets.clone();
        for (id, kind) in &self.parts {
            if matches!(component(kind).0, "Pushbutton" | "Switch") {
                join(&mut closed, format!("{id}.A"), format!("{id}.B"));
            }
        }
        let warning = supply_conflict(&nets)
            .or_else(|| wiring_issue(&nets, &self.parts))
            .or_else(|| supply_conflict(&closed).map(|s| format!("{s} with switches closed")))
            .or_else(|| {
                endpoints
                    .first()
                    .map(|pin| format!("{} unwired pins, starting with {pin}", endpoints.len()))
            });
        let plan = warning.map_or_else(|| self.interactive(&nets), Err);
        let issue = match &plan {
            Ok(_) => String::new(),
            Err(reason) => format!("{reason} · Design only"),
        };
        let identity = if self.properties.is_empty() {
            json!([self.version, self.parts, nets])
        } else {
            json!([self.version, self.parts, nets, self.properties])
        };
        Ok(
            json!({"graph":self,"pins":pins,"nets":nets,"ready":plan.is_ok(),"interactive":plan.ok(),"issue":issue,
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

    #[test]
    fn all_twelve_pins_can_be_inputs_or_outputs() {
        for input in [true, false] {
            let mut graph =
                json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[0,0]},"wires":[]});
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
        let mut graph: Value =
            serde_json::from_str(include_str!("../fixtures/multi.json")).unwrap();
        let plan = check(&graph).unwrap()["interactive"].clone();
        assert_eq!(plan["outputs"], json!({"red":13,"green":12,"blue":5}));
        assert_eq!(
            plan["inputs"]["b"],
            json!({"pin":3,"toggle":true,"pull":false})
        );
        assert_eq!(plan["inputs"]["a"]["pull"], true);
        graph["wires"].as_array_mut().unwrap().reverse();
        assert_eq!(check(&graph).unwrap()["interactive"], plan);
        for (from, to) in [
            ("uno.D3", "uno.D2"),
            ("uno.D8", "uno.D5"),
            ("uno.D12", "uno.D13"),
            ("uno.D5", "uno.D1"),
        ] {
            let bad: Value = serde_json::from_str(&graph.to_string().replace(from, to)).unwrap();
            assert_eq!(check(&bad).unwrap()["ready"], false);
        }
    }

    #[test]
    fn interactive_uses_exact_nets_and_custom_pins() {
        let mut graph: Value =
            serde_json::from_str(include_str!("../fixtures/button.json")).unwrap();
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
        assert_eq!(
            plan,
            json!({"inputs":{"sw":{"pin":9,"toggle":true,"pull":true}},"outputs":{"led":4}})
        );
        graph["wires"].as_array_mut().unwrap().reverse();
        assert_eq!(check(&graph).unwrap()["interactive"], plan);
        graph["wires"]
            .as_array_mut()
            .unwrap()
            .push(json!(["uno.3V3", "led.A"]));
        assert_eq!(check(&graph).unwrap()["ready"], false);
        graph["wires"].as_array_mut().unwrap().pop();
        graph["wires"].as_array_mut().unwrap().drain(3..5);
        for key in ["layout", "parts"] {
            graph[key].as_object_mut().unwrap().remove("r2");
        }
        assert_eq!(
            check(&graph).unwrap()["interactive"]["inputs"]["sw"]["pull"],
            false
        );
        graph["wires"]
            .as_array_mut()
            .unwrap()
            .push(json!(["uno.D4", "j.J"]));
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
        for bad in [
            json!({"missing":90}),
            json!({"a":45}),
            json!({"a":360}),
            json!({"red":-90}),
        ] {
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
        assert!(
            check(&plan).unwrap()["issue"]
                .as_str()
                .unwrap()
                .contains("5V, uno.3V3")
        );
        plan["wires"] = json!([]);
        assert!(
            check(&plan).unwrap()["issue"]
                .as_str()
                .unwrap()
                .contains("4 unwired")
        );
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
        assert!(
            report["issue"]
                .as_str()
                .unwrap()
                .contains("Supply conflict")
        );
    }

    #[test]
    fn invalid_designs_are_rejected() {
        for wires in [
            json!([["s.A", "s.A"]]),
            json!([["b.-", "uno.D14"]]),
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
        for bad in [
            json!({"s": {"ohms": 5}}),
            json!({"s": {"millivolts": 5}}),
            json!({"s": {"color": "red"}}),
        ] {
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
        assert!(
            check(&plan).unwrap()["issue"]
                .as_str()
                .unwrap()
                .contains("reverse-biased")
        );
        plan["wires"] = json!([["uno.D2", "uno.D3"]]);
        assert!(
            check(&plan).unwrap()["issue"]
                .as_str()
                .unwrap()
                .contains("MCU pin short")
        );
        plan["wires"] = json!([["b.A", "b.K"]]);
        assert!(
            check(&plan).unwrap()["issue"]
                .as_str()
                .unwrap()
                .contains("Shorted part: b (LED)")
        );
    }
}
