//! One reviewed delta against a local, normalized editor snapshot. No I/O.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    summary: String,
    sketch: String,
    parts: Vec<Part>,
    remove: Vec<String>,
    disconnect: Vec<Wire>,
    connect: Vec<Wire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    id: String,
    kind: String,
    x: i32,
    y: i32,
    rotation: u16,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    a: String,
    b: String,
}

impl Wire {
    fn pair(self) -> [String; 2] {
        let mut pair = [self.a, self.b];
        pair.sort();
        pair
    }
}

impl Part {
    fn apply(self, plan: &mut Design, free: bool) -> crate::Result<()> {
        let id = self.id;
        if id == "uno" || !PARTS.iter().any(|p| p.0 == self.kind) {
            return Err("Use a library part and leave the Uno unchanged".into());
        }
        let existing = plan.parts.get(&id);
        if existing.is_some_and(|old| component(old).0 != self.kind) {
            return Err("Use a new ID for a different part type".into());
        }
        if !self.value.is_empty() {
            let number = || self.value.parse::<u32>();
            let property = match self.kind.as_str() {
                "Resistor" | "Potentiometer" | "Photoresistor" => Property::Ohms(number()?),
                "Capacitor" => Property::Picofarads(number()?),
                "Inductor" => Property::Nanohenries(number()?),
                "Battery" => Property::Millivolts(number()?),
                "Fuse" => Property::Milliamps(number()?),
                "LED" => Property::Color(serde_json::from_value(json!(self.value))?),
                _ => return Err("This part has no editable value".into()),
            };
            plan.properties.insert(id.clone(), property);
        } else if existing.is_none() {
            let required = match self.kind.as_str() {
                "Potentiometer" => Some(("ohms", "10000")),
                "Capacitor" => Some(("picofarads", "100000")),
                "Inductor" => Some(("nanohenries", "10000")),
                _ => None,
            };
            if let Some((unit, example)) = required {
                return Err(format!(
                    "New {} requires a value in {unit}, for example \"{example}\".",
                    self.kind
                )
                .into());
            }
        }
        let mut position = [self.x, self.y];
        if !free && plan.layout.get(&id) != Some(&position) {
            // Match the rotation centers in desktop/circuit.cpp. Check bounds before rounding.
            if position.iter().any(|v| !(-4096..=4096).contains(v)) {
                return Err("Place each part within ±4096".into());
            }
            let offset = match self.kind.as_str() {
                "Junction" => [27, 33],
                "Ground" => [73, 48],
                "Potentiometer" => [73, 42],
                _ => [73, 56],
            };
            for (v, d) in position.iter_mut().zip(offset) {
                let center = *v + d;
                *v = (center + 10 * center.signum()) / 20 * 20 - d;
            }
        }
        // Keep legacy labels unless an explicit value replaces them.
        if existing.is_none() || !self.value.is_empty() {
            plan.parts.insert(id.clone(), self.kind);
        }
        plan.layout.insert(id.clone(), position);
        if self.rotation == 0 {
            plan.rotations.remove(&id);
        } else {
            plan.rotations.insert(id, self.rotation);
        }
        Ok(())
    }
}

fn part_lines(plan: &Design) -> BTreeMap<&str, String> {
    let mut lines = BTreeMap::new();
    for (id, kind) in &plan.parts {
        let [x, y] = plan.layout[id]; // Validated layouts have exactly the same keys as parts.
        let angle = plan.rotations.get(id).copied().unwrap_or(0);
        let (_, default) = component(kind);
        let property = plan
            .properties
            .get(id)
            .or(default.as_ref())
            .map(|p| format!(" {}", json!(p)))
            .unwrap_or_default();
        lines.insert(
            id.as_str(),
            format!("{id}  {kind}{property}  ({x}, {y})  {angle}°"),
        );
    }
    lines
}

fn diff(old: &Design, new: &Design) -> String {
    let before = part_lines(old);
    let after = part_lines(new);
    let mut result = String::new();
    for (sign, a, b) in [("-", &before, &after), ("+", &after, &before)] {
        for (id, line) in a {
            if b.get(id) != Some(line) {
                result.push_str(&format!("{sign} {line}\n"));
            }
        }
    }
    for (sign, a, b) in [("-", old, new), ("+", new, old)] {
        for pair in &a.wires {
            if b.wires.binary_search(pair).is_err() {
                result.push_str(&format!("{sign} {} ↔ {}\n", pair[0], pair[1]));
            }
        }
    }
    result
}

pub fn propose(input: &[u8]) -> crate::Result<Value> {
    let (free, graph, reply): (bool, Value, Proposal) = serde_json::from_slice(input)?;
    apply(free, graph, reply)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    free: bool,
    graph: Option<Value>,
    editable: BTreeSet<String>,
    actions: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectReply {
    summary: String,
    files: Vec<Edit>,
    parts: Vec<Part>,
    remove: Vec<String>,
    disconnect: Vec<Wire>,
    connect: Vec<Wire>,
    action: String,
    contact: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    name: String,
    text: String,
}

// Only the host supplies scope. The reply is parsed directly from client bytes
// so duplicate fields cannot silently override a denial or a reviewed change.
pub fn project(input: &[u8]) -> crate::Result<Value> {
    let (scope, reply): (Scope, ProjectReply) = serde_json::from_slice(input)?;
    if !matches!(reply.action.as_str(), "none" | "build" | "check" | "sample")
        || !scope.actions.contains(&reply.action)
        || (reply.contact != 0 && (reply.action != "sample" || !(2..=13).contains(&reply.contact)))
    {
        return Err("Operation outside this request's permissions".into());
    }
    let mut edits = BTreeMap::new();
    for edit in reply.files {
        if !scope.editable.contains(&edit.name)
            || edit.text.len() > 65536
            || edit.text.trim().is_empty()
            || edits.insert(edit.name, edit.text).is_some()
        {
            return Err("Invalid, repeated or unauthorized file edit".into());
        }
    }
    let mut result = apply(
        scope.free,
        scope.graph.unwrap_or(Value::Null),
        Proposal {
            summary: reply.summary,
            sketch: String::new(),
            parts: reply.parts,
            remove: reply.remove,
            disconnect: reply.disconnect,
            connect: reply.connect,
        },
    )?;
    result["files"] = json!(edits);
    result["action"] = json!(reply.action);
    result["contact"] = json!(reply.contact);
    Ok(result)
}

fn apply(free: bool, graph: Value, reply: Proposal) -> crate::Result<Value> {
    let Proposal {
        summary,
        sketch,
        parts,
        remove,
        disconnect,
        connect,
    } = reply;
    if summary.trim().is_empty()
        || parts.len() + remove.len() > 127
        || disconnect.len() > 256
        || connect.len() > 256
    {
        return Err("Missing summary or too many circuit edits".into());
    }
    let mut answer = json!({"summary":summary, "sketch":sketch});
    if parts.is_empty() && remove.is_empty() && disconnect.is_empty() && connect.is_empty() {
        return Ok(answer);
    }
    let base = describe(&serde_json::to_vec(&graph)?)?;
    let old: Design = serde_json::from_value(base["graph"].clone())?;
    if old.version == 1 && (!parts.is_empty() || !remove.is_empty()) {
        return Err("The button kit permits wire edits only".into());
    }
    let mut next = old.clone();
    let mut touched = BTreeSet::new();
    for wire in disconnect {
        let pair = wire.pair();
        let index = next
            .wires
            .binary_search(&pair)
            .map_err(|_| "Wire to disconnect is missing")?;
        next.wires.remove(index);
    }
    for id in remove {
        if id == "uno" || next.parts.remove(&id).is_none() {
            return Err("Cannot remove the Uno or a missing part".into());
        }
        next.layout.remove(&id);
        next.rotations.remove(&id);
        next.properties.remove(&id);
        let prefix = format!("{id}.");
        next.wires
            .retain(|pair| !pair.iter().any(|pin| pin.starts_with(&prefix)));
        touched.insert(id);
    }
    for part in parts {
        if !touched.insert(part.id.clone()) {
            return Err("Specify each changed part once".into());
        }
        part.apply(&mut next, free)?;
    }
    next.wires.extend(connect.into_iter().map(Wire::pair));
    let checked = describe(&serde_json::to_vec(&next)?)?;
    let normalized: Design = serde_json::from_value(checked["graph"].clone())?;
    let changes = diff(&old, &normalized);
    if changes.is_empty() {
        return Err("The proposed wiring is unchanged".into());
    }
    answer["changes"] = json!(changes);
    answer["design"] = checked;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_scope_cannot_be_expanded_by_the_reply() {
        let scope = json!({"free":false,"editable":["a.h"],"actions":["none","build"]});
        let edit = json!({"name":"a.h","text":"int a;"});
        let reply = json!({"summary":"edit","files":[edit],"action":"build","contact":0,
                          "parts":[],"remove":[],"disconnect":[],"connect":[]});
        let check = |r: &Value| project(&serde_json::to_vec(&(&scope, r)).unwrap());
        assert_eq!(check(&reply).unwrap()["files"]["a.h"], "int a;");
        for (key, value) in [
            ("files", json!([edit, edit])),
            ("files", json!([{"name":"../a.h","text":"x"}])),
            ("action", json!("sample")),
            ("action", json!("upload")),
            ("contact", json!(7)),
            ("remove", json!(["led"])),
            ("args", json!([])),
        ] {
            let mut invalid = reply.clone();
            invalid[key] = value;
            assert!(check(&invalid).is_err(), "{key}");
        }
    }

    fn change() -> Value {
        json!({"summary":"Fit a blue LED","sketch":"","remove":[],"disconnect":[],
            "parts":[
                {"id":"r","kind":"Resistor","value":"470","x":300,"y":60,"rotation":0},
                {"id":"lamp","kind":"LED","value":"blue","x":520,"y":60,"rotation":90}
            ],"connect":[{"a":"uno.D6","b":"r.1"},{"a":"lamp.A","b":"r.2"},
                         {"a":"lamp.K","b":"uno.GND"}]})
    }

    fn blank() -> Value {
        json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[60,30]},"wires":[]})
    }

    fn propose(graph: &Value, reply: &Value) -> crate::Result<Value> {
        super::propose(&serde_json::to_vec(&(false, graph, reply))?)
    }

    #[test]
    fn grid_only_changes_new_or_moved_positions() {
        let mut delta = change();
        delta["parts"][0]["x"] = json!(-103);
        let grid = propose(&blank(), &delta).unwrap();
        assert_eq!(grid["design"]["graph"]["layout"]["r"], json!([-113, 64]));
        let free = super::propose(&serde_json::to_vec(&(true, blank(), &delta)).unwrap()).unwrap();
        let graph = &free["design"]["graph"];
        assert_eq!(graph["layout"]["r"], json!([-103, 60]));
        delta["connect"] = json!([]);
        delta["parts"][0]["value"] = json!("330");
        delta["parts"][1]["y"] = json!(81);
        let edited = propose(graph, &delta).unwrap();
        let layout = &edited["design"]["graph"]["layout"];
        assert_eq!(layout["r"], graph["layout"]["r"]);
        assert_eq!(layout["lamp"], json!([527, 84]));
        delta["freePlacement"] = json!(true);
        assert!(propose(graph, &delta).is_err());
    }

    #[test]
    fn add_rewire_edit_and_remove() {
        let mut delta = change();
        let result = propose(&blank(), &delta).unwrap();
        let design = &result["design"];
        assert_eq!(design["interactive"]["outputs"]["lamp"], 6);
        let graph = &design["graph"];
        assert_eq!(graph["properties"]["lamp"]["color"], "blue");
        assert_eq!(graph["properties"]["r"]["ohms"], 470);
        assert_eq!(graph["rotations"]["lamp"], 90);
        delta["parts"].as_array_mut().unwrap().remove(1);
        delta["parts"][0]["value"] = json!("680");
        delta["disconnect"] = json!([{"a":"uno.D6","b":"r.1"}]);
        delta["connect"] = json!([{"a":"r.1","b":"uno.D9"}]);
        let changed = propose(graph, &delta).unwrap();
        assert_eq!(changed["design"]["interactive"]["outputs"]["lamp"], 9);
        let lines = changed["changes"].as_str().unwrap();
        assert!(lines.contains("- r.1 ↔ uno.D6") && lines.contains("+ r.1 ↔ uno.D9"));
        assert!(lines.contains("470") && lines.contains("680"));
        assert!(!lines.contains("lamp"));
        let deletion = json!({"summary":"Remove LED","sketch":"","parts":[],"remove":["lamp"],
                              "connect":[],"disconnect":[]});
        let deleted = propose(graph, &deletion).unwrap();
        assert_eq!(
            deleted["design"]["graph"]["wires"],
            json!([["r.1", "uno.D6"]])
        );
        assert!(deleted["design"]["graph"]["rotations"].is_null());
        assert!(
            deleted["changes"]
                .as_str()
                .unwrap()
                .contains("- lamp.K ↔ uno.GND")
        );
        assert_eq!(deleted["design"]["ready"], false);
    }

    #[test]
    fn reject_out_of_scope_or_invalid_batches() {
        let graph = blank();
        for (key, value) in [
            ("path", json!("sketch.ino")),
            ("remove", json!(["uno"])),
            ("remove", json!(["missing"])),
            ("disconnect", json!([{"a":"uno.D4","b":"r.2"}])),
            ("connect", json!([{"a":"uno.D14","b":"r.2"}])),
            ("connect", json!([{"a":"r.2","b":"r.2"}])),
            (
                "connect",
                json!([{"a":"r.1","b":"r.2"},{"a":"r.2","b":"r.1"}]),
            ),
            ("connect", json!(vec![json!({"a":"r.1","b":"r.2"}); 257])),
        ] {
            let mut delta = change();
            delta[key] = value;
            assert!(propose(&graph, &delta).is_err(), "{key}");
        }
        for (key, value) in [
            ("id", json!("uno")),
            ("id", json!("lamp")),
            ("id", json!("../evil")),
            ("value", json!("0")),
            ("value", json!("1000000001")),
            ("value", json!("blue")),
            ("x", json!(4097)),
            ("rotation", json!(45)),
            ("kind", json!("Unknown")),
            ("command", json!("run")),
        ] {
            let mut delta = change();
            delta["parts"][0][key] = value;
            assert!(propose(&graph, &delta).is_err(), "{key}");
        }
        let kit: Value = serde_json::from_str(crate::circuit::KIT).unwrap();
        assert!(propose(&kit, &change()).is_err());
        assert!(super::propose(br#"[false,{},{"summary":"x","summary":"x","sketch":"","parts":[],"remove":[],"connect":[],"disconnect":[]}]"#).is_err());
    }
}
