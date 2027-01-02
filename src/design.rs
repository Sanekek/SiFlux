//! Desktop wiring plans and the supported digital topology.
pub mod analog;
mod diagnostics;
mod grid;
pub mod load;
mod parts;
mod pins;
mod proposal;
pub use diagnostics::{Issue, IssueSeverity, issues, summarize_issues};
use diagnostics::{collect_static_issues, supply_conflicts, wired_subset, wiring_issues};
pub use grid::{Grid, Place, Rows, SIDE};
use parts::*;
pub use parts::{Handle, Start, handle, part_active, unit};
pub use pins::*;
pub use proposal::{MAX_EDITS, UNCHANGED, apply_patch, check_reply_syntax, project, propose, wiring_pin};

use crate::live::{can_simulate, sha};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn part_offset(kind: &str) -> [i32; 2] {
    match kind {
        // Compact boards grow from a fixed pivot as terminals reflow.
        kind if wiring_board(kind).is_some() => [100, 90],
        "Junction" => [27, 33],
        "Ground" => [73, 48],
        "Potentiometer" => [73, 42],
        "RGB LED" | "Relay" | "Servo" | "Distance sensor" | "LED matrix" | LCD => [73, 76],
        _ => [73, 56],
    }
}

/// The value of a new part, as it is saved in a circuit.
pub fn part_value(kind: &str) -> Option<Value> {
    component(kind).1.map(|value| json!(value))
}

/// The names of the terminals of a part, in the order of its symbol.
pub fn part_terminals(kind: &str) -> &'static [&'static str] {
    terminals(kind).unwrap_or_default()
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

impl Color {
    /// The voltage at which an LED of this color starts to shine.
    fn volts(&self) -> f64 {
        match self {
            Self::Red => 1.8,
            Self::Amber => 2.,
            Self::Green => 2.2,
            Self::Blue | Self::White => 3.,
        }
    }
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
    /// The modules of a display.
    Grid(Grid),
    /// Where a part answers on the I2C bus.
    Address(Address),
}

/// An I2C address of 7 bits, written like `0x3C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address(pub u8);

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "0x{:02X}", self.0)
    }
}

impl From<Address> for String {
    fn from(address: Address) -> Self {
        address.to_string()
    }
}

impl std::str::FromStr for Address {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, String> {
        let digits = text.trim().to_ascii_lowercase();
        let number = digits.strip_prefix("0x").and_then(|digits| u8::from_str_radix(digits, 16).ok());
        number.filter(|n| *n < 0x80).map(Self).ok_or_else(|| "Write an I2C address like 0x3C".into())
    }
}

impl TryFrom<String> for Address {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

/// The I2C address of a part, written like `0x3C`.
pub fn i2c_address(kind: &str, text: &str) -> Result<Address, String> {
    let address = text.parse()?;
    if Property::Address(address).valid_for(kind) {
        return Ok(address);
    }
    Err(if kind == LCD {
        "Use 0x27 or 0x3F. An adapter with solder bridges has another one from 0x20 to 0x27 or 0x38 to 0x3F."
    } else {
        "Use 0x3C or 0x3D. Boards that print 0x78 have 0x3C, and those with 0x7A have 0x3D."
    }
    .into())
}

impl Property {
    fn valid_for(&self, kind: &str) -> bool {
        matches!(
            (self, kind),
            (
                Self::Ohms(1..=1_000_000_000),
                "Resistor" | "Potentiometer" | "Photoresistor" | "Thermistor" | "DC motor"
            ) | (Self::Picofarads(1..=1_000_000_000), "Capacitor")
                | (Self::Nanohenries(1..=1_000_000_000), "Inductor")
                | (Self::Millivolts(1..=1_000_000_000), "Battery" | "Zener diode")
                | (Self::Milliamps(1..=1_000_000_000), "Fuse")
                | (Self::Color(_), "LED")
                | (Self::Grid(_), "LED matrix")
                | (Self::Address(Address(0x3c | 0x3d)), OLED)
                // The two kinds of adapters, with any jumpers.
                | (Self::Address(Address(0x20..=0x27 | 0x38..=0x3f)), LCD)
        )
    }
}

// Default property values for configurable parts.
fn component(kind: &str) -> (&str, Option<Property>) {
    match kind {
        "Resistor" => ("Resistor", Some(Property::Ohms(330))),
        "LED" => ("LED", Some(Property::Color(Color::Red))),
        "Potentiometer" => ("Potentiometer", Some(Property::Ohms(10000))),
        "Capacitor" => ("Capacitor", Some(Property::Picofarads(100000))),
        "Inductor" => ("Inductor", Some(Property::Nanohenries(10000))),
        "Battery" => ("Battery", Some(Property::Millivolts(5000))),
        "Fuse" => ("Fuse", Some(Property::Milliamps(500))),
        "Photoresistor" => ("Photoresistor", Some(Property::Ohms(10000))),
        "Thermistor" => ("Thermistor", Some(Property::Ohms(10000))),
        "DC motor" => ("DC motor", Some(Property::Ohms(30))),
        "Zener diode" => ("Zener diode", Some(Property::Millivolts(5100))),
        "LED matrix" => {
            let row = Rows { rows: 1, columns: 4, snake: false, top: false };
            ("LED matrix", Some(Property::Grid(row.into())))
        }
        OLED => (OLED, Some(Property::Address(Address(0x3c)))),
        LCD => (LCD, Some(Property::Address(Address(0x27)))),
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
    /// Parts that start in another state, or move less far, than usual.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    controls: BTreeMap<String, Start>,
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

/// One digital pin's job. The common side is a terminal, or both ends of a slide switch.
struct Channel<'a> {
    /// The part, or the terminal of a part with several channels.
    key: String,
    id: &'a String,
    kind: &'a str,
    signal: &'static str,
    common: &'static str,
    input: bool,
}
const BOTH: &str = "1 and 2";

fn join(nets: &mut Nets, a: String, b: String) {
    // Nets are disjoint. Move the matching sets instead of cloning every pin on each join.
    let mut joined = BTreeSet::new();
    for mut net in nets.extract_if(.., |net| net.contains(&a) || net.contains(&b)) {
        joined.append(&mut net);
    }
    joined.extend([a, b]);
    nets.push(joined);
}

/// Take the pins of a separate network out of `nets`. Supply rails belong to both sides. The first
/// net of the result holds GND, the voltage reference.
fn split_off(nets: &mut Nets, inside: impl Fn(&str) -> bool) -> Vec<Vec<String>> {
    let mut split = vec![];
    for net in nets.iter_mut() {
        let mut pins = vec![];
        net.retain(|pin| {
            let moved = inside(pin);
            if moved || is_rail(pin) {
                pins.push(pin.clone());
            }
            !moved
        });
        if pins.iter().any(|pin| !is_rail(pin)) {
            split.push(pins);
        }
    }
    nets.retain(|net| !net.is_empty());
    // Board GND is the reference even if only supplies are wired.
    if let Some(index) = split.iter().position(|net| net.iter().any(|pin| pin == "uno.GND")) {
        split.swap(0, index);
    } else {
        split.insert(0, vec!["uno.GND".into()]);
    }
    split
}

fn is_rail(pin: &str) -> bool {
    matches!(pin, "uno.GND" | "uno.5V" | "uno.3V3")
}

fn owner(pin: &str) -> &str {
    pin.split_once('.').map_or(pin, |(id, _)| id)
}

fn connected(nets: &Nets, a: &str, b: &str) -> bool {
    nets.iter().any(|net| net.contains(a) && net.contains(b))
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
    let mut response = design.validate()?;
    let mut components = serde_json::Map::new();
    for (id, part) in &design.parts {
        let (kind, default) = component(part);
        let value = design.properties.get(id).or(default.as_ref());
        let mut entry = json!({"kind":kind,"value":value});
        if let Some(control) = design.control(id) {
            entry["control"] = json!(control);
        }
        components.insert(id.clone(), entry);
    }
    response["components"] = Value::Object(components);
    response["library"] = json!(PARTS.iter().copied().collect::<BTreeMap<_, _>>());
    Ok(response)
}

impl Design {
    /// A design with only these parts, for solving them apart from the rest.
    fn only(&self, ids: &BTreeSet<&str>) -> Self {
        fn keep<T: Clone>(from: &BTreeMap<String, T>, ids: &BTreeSet<&str>) -> BTreeMap<String, T> {
            ids.iter().filter_map(|id| from.get_key_value(*id)).map(|(id, v)| (id.clone(), v.clone())).collect()
        }
        Self {
            version: self.version,
            parts: keep(&self.parts, ids),
            properties: keep(&self.properties, ids),
            controls: keep(&self.controls, ids),
            layout: BTreeMap::new(),
            board_slots: None,
            rotations: BTreeMap::new(),
            esp_adc: self.esp_adc.clone(),
            wires: vec![],
        }
    }

    /// The same design with another value of a part.
    fn with(&self, id: &str, value: Property) -> Self {
        let mut changed = self.clone();
        changed.properties.insert(id.into(), value);
        changed
    }

    // Project only the supported steady-state wiring onto digital nets. Keep
    // physical terminals and values in the saved design and connectivity hash.
    fn digital_nets(&self, nets: &Nets) -> Result<Nets, Issue> {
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
                            return Err(Issue::warning(
                                vec![terminal.clone()],
                                format!("{terminal} is not connected in series"),
                                format!("Wire {id} between the two points it should link."),
                            ));
                        }
                    }
                    if connected(&nodes, &a, &b) {
                        return Err(Issue::error(
                            vec![id.clone()],
                            format!("{kind} {id} is bypassed"),
                            format!("Remove the direct wire around {id} or delete {id}."),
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
            && let Some(issue) = supply_conflicts(&nodes)
                .into_iter()
                .map(|(_, issue)| issue)
                .next()
                .or_else(|| wiring_issues(&nodes, &self.parts, &self.parts["uno"]).into_iter().next())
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
                    return Err(Issue::warning(
                        vec![id.clone()],
                        format!("Capacitor {id} is not connected to GND"),
                        "Connect one terminal to GND and the other to a supply or digital pin.",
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
                    return Err(Issue::warning(
                        vec![high.clone()],
                        format!("{high} must connect to 5V, 3V3, or a digital pin"),
                        format!("Connect {high} to a board supply or digital pin."),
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
    fn interactive(&self, nets: &Nets) -> Result<Value, Vec<Issue>> {
        // Allow observing a standalone board without external components.
        if self.esp_adc.is_empty() && self.parts.len() == 1 && self.wires.is_empty() {
            return Ok(json!({"inputs":{}, "outputs":{}}));
        }
        let mut digital = self.clone();
        let mut wires = nets.clone();
        let loads = load::Plan::partition(&mut digital, &mut wires).map_err(|e| vec![e])?;
        // The usual I2C pins of many boards are analog inputs too.
        let aliases = adc_pins(wiring_board(&self.parts["uno"]).unwrap_or_default());
        for net in &mut wires {
            let Some(line) = net.iter().find(|pin| self.on_i2c(pin)).cloned() else { continue };
            for (n, alias) in aliases.iter().enumerate() {
                if let Some(digital) = alias
                    && net.remove(&format!("uno.A{n}"))
                {
                    let shares = |id: &&str| {
                        let kind = self.parts.get(*id).map_or("uno", |kind| component(kind).0);
                        *id != "uno" && !matches!(kind, OLED | LCD | "Resistor" | "Junction")
                    };
                    if let Some(id) = net.iter().map(|pin| owner(pin)).find(shares) {
                        return Err(vec![Issue::warning(
                            vec![format!("uno.A{n}"), id.to_owned()],
                            format!("A{n} is shared by {line} and {id}"),
                            format!("Connect {id} to another pin."),
                        )]);
                    }
                    net.insert(format!("uno.D{digital}"));
                }
            }
        }
        let adc = analog::adc::Plan::partition(&mut digital, &mut wires).map_err(|e| vec![e])?;
        let mut plan = digital.channels(&wires, adc)?;
        if let Some(loads) = loads {
            loads.check(self).map_err(|e| vec![e])?;
            plan["loads"] = json!(loads);
        }
        Ok(plan)
    }

    /// Whether this is SDA or SCL of a part.
    fn on_i2c(&self, pin: &str) -> bool {
        let line = pin.split_once('.').and_then(|(id, label)| bus_line(component(self.parts.get(id)?).0, label));
        line.is_some_and(|line| I2C.contains(&line))
    }

    fn channels(&self, nets: &Nets, adc: Option<analog::adc::Plan>) -> Result<Value, Vec<Issue>> {
        let board_kind = self.parts["uno"].as_str();
        let choices = pin_choices(board_kind);
        let outputs_choices = output_pin_choices(board_kind);
        let mut problems = vec![];
        // First, as no other change helps.
        for (id, part) in &self.parts {
            let kind = component(part).0;
            if matches!(kind, OLED | LCD) && wiring_board(board_kind).and_then(esp_gpio).is_some() {
                problems.push(Issue::warning(
                    vec![id.clone()],
                    format!("ESP32 simulator does not support I2C for {kind} {id}"),
                    "Choose an AVR board to simulate it, or test on hardware.",
                ));
                continue;
            }
            if timed(kind) && wiring_board(board_kind).and_then(esp_gpio).is_some() {
                let name = match kind {
                    "LED matrix" => "an LED matrix".into(),
                    _ => format!("a {}", kind.to_lowercase()),
                };
                problems.push(Issue::warning(
                    vec![id.clone()],
                    format!("ESP32 simulator cannot time {name} ({id})"),
                    "Choose an AVR board to simulate it, or test on hardware.",
                ));
                continue;
            }
            if matches!(kind, "LED matrix" | LCD) && low_voltage(board_kind) {
                problems.push(Issue::warning(
                    vec![id.clone()],
                    format!("{kind} {id} needs 5 V"),
                    "Switch to a 5 V board.",
                ));
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let mut nodes = self.digital_nets(nets).map_err(|e| vec![e])?;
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
                        return Err(vec![Issue::warning(
                            vec![id.clone()],
                            format!("Battery {id} must be {rating} for digital pull-ups"),
                            format!("Set {id} to {mv} mV or use the board supply."),
                        )]);
                    }
                    let minus = format!("{id}.-");
                    if !same(&minus, ground) {
                        return Err(vec![Issue::warning(
                            vec![minus.clone()],
                            format!("{minus} is not connected to GND"),
                            "Connect the battery negative terminal to board GND.",
                        )]);
                    }
                    join(&mut expected, minus, ground.into());
                    let plus = format!("{id}.+");
                    if same(&plus, "uno.3V3") || sources.iter().any(|rail| same(&plus, rail)) {
                        return Err(vec![Issue::error(
                            vec![plus.clone()],
                            format!("Supply short on {plus}"),
                            "Keep battery positive separate from other supplies.",
                        )]);
                    }
                    sources.push(plus);
                }
                _ => (),
            }
        }
        let supply = |pin: &str| {
            sources.iter().find(|s| same(pin, s)).cloned().ok_or_else(|| {
                Issue::warning(
                    vec![pin.to_owned()],
                    format!("{pin} needs power"),
                    format!("Connect {pin} to {rail_label} or a separate {rating} battery positive."),
                )
            })
        };
        // Some parts also work with the lower supply of a 5 V board.
        let any_supply = |pin: &str| {
            let rails = ["uno.5V", "uno.3V3"].into_iter().map(str::to_owned);
            rails.chain(sources.iter().cloned()).find(|rail| same(pin, rail))
        };
        let prefix = prefix(board_kind);
        let esp = wiring_board(board_kind).and_then(esp_gpio);
        let i2c = i2c_pins(board_kind);
        let mut used = BTreeMap::new();
        let mut gpio = |signal: &str, id: &str, line: Option<&'static str>| -> Result<u8, Issue> {
            let pin = find_gpio(&nodes, prefix, signal).ok_or_else(|| {
                Issue::warning(
                    vec![signal.to_owned()],
                    format!("{signal} is not connected to a digital pin"),
                    format!("Connect {signal} to a digital pin ({choices})."),
                )
            })?;
            if let Some((other, same)) = used.insert(pin, (id.to_owned(), line))
                && (line.is_none() || line != same)
            {
                // Next to a display, A4 is wired and not D18.
                let shared = i2c.into_iter().flatten().find(|(n, _)| *n == pin && line.or(same).is_some());
                let pin_id = shared
                    .map(|(_, label)| format!("uno.{label}"))
                    .filter(|p| self.wires.iter().flatten().any(|end| end == p))
                    .unwrap_or_else(|| format!("uno.{prefix}{pin}"));
                let name = shared.map_or_else(|| pin_name(board_kind, &pin_id), |(_, name)| name.into());
                return Err(Issue::warning(
                    vec![pin_id, owner(id).to_owned()],
                    format!("{name} is shared by {other} and {id}"),
                    format!("Assign {other} and {id} to separate digital pins."),
                ));
            }
            Ok(pin)
        };
        let mut inputs = BTreeMap::new();
        let mut outputs = BTreeMap::new();
        let mut devices: BTreeMap<&String, serde_json::Map<String, Value>> = BTreeMap::new();
        let mut addresses = BTreeMap::new();
        // Resistors between a pin and a line that several displays can share.
        let mut series: Vec<(String, String)> = vec![];
        let (channels, part_issues) = self.digital_parts(&nodes);
        problems.extend(part_issues);
        for Channel { key, id, kind, signal: signal_label, common: common_label, input } in channels {
            let check_channel = || -> Result<(), Issue> {
                let mut signal = format!("{id}.{signal_label}");
                let mut common = format!("{id}.{common_label}");
                // Parts that always drive the pin, between a supply terminal and the common one.
                let driven = match kind {
                    "Potentiometer" => Some("1"),
                    "Slide switch" if common_label == BOTH => Some("1"),
                    "Distance sensor" if input => Some("VCC"),
                    kind if powered_sensor(kind) => Some("VCC"),
                    _ => None,
                };
                if common_label == BOTH {
                    common = format!("{id}.2");
                }
                // Which way a part switches when it is turned on. A closed contact pulls the pin to its common side.
                let mut starts_closed = self.starts_on(id);
                let mut reversed = common_label == "1" && kind == "Slide switch";
                if let Some(end) = driven {
                    let mut end = format!("{id}.{end}");
                    if matches!(kind, "Potentiometer" | "Slide switch") && same(&end, ground) {
                        std::mem::swap(&mut common, &mut end);
                        reversed = kind == "Slide switch";
                        // Below the middle, a wiper that moves from 1 to 2 is closer to ground.
                        if kind == "Potentiometer" {
                            starts_closed = matches!(
                                (self.control(id), handle(kind)),
                                (Some(Start::Level { start, .. }), Some(Handle::Level { middle, .. })) if start < middle
                            );
                        }
                    }
                    join(&mut expected, end.clone(), supply(&end)?);
                } else if input && (same(&signal, ground) || supply(&signal).is_ok()) {
                    std::mem::swap(&mut signal, &mut common)
                }
                if matches!(kind, "Servo" | "LED matrix" | LCD) {
                    let vcc = format!("{id}.VCC");
                    join(&mut expected, vcc.clone(), supply(&vcc)?);
                }
                if matches!(kind, "Relay" | OLED) {
                    let vcc = format!("{id}.VCC");
                    let rail = any_supply(&vcc).ok_or_else(|| {
                        Issue::warning(
                            vec![vcc.clone()],
                            format!("{vcc} is not connected to a supply"),
                            format!("Connect {vcc} to {rail_label} and {id}.GND to GND."),
                        )
                    })?;
                    join(&mut expected, vcc, rail);
                }
                starts_closed ^= reversed;
                let input_pin = if input { find_gpio(&nodes, prefix, &signal) } else { None };
                let pin_target = input_pin.map(|pin| format!("uno.{prefix}{pin}"));
                let active_high = match driven {
                    Some(_) => matches!(kind, "Motion sensor" | "Touch sensor" | "Water sensor"),
                    None => (contact(kind) || kind == "Slide switch") && supply(&common).is_ok(),
                };
                if active_high && driven.is_none() {
                    join(&mut expected, common.clone(), supply(&common)?);
                } else {
                    if !same(&common, ground) {
                        let fix = if driven.is_some() || !input {
                            format!("Connect {common} to GND.")
                        } else {
                            format!(
                                "Connect {common} to GND for active-low wiring, or to {rail_label} for active-high wiring."
                            )
                        };
                        return Err(Issue::warning(
                            vec![common.clone()],
                            format!("{common} is not connected to GND"),
                            fix,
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
                if driven.is_some() && !attached.is_empty() {
                    return Err(Issue::warning(
                        vec![signal.clone()],
                        format!("{signal} should not use a pull resistor"),
                        format!(
                            "Connect {signal} directly to a digital pin and the other terminals across {rail_label} and GND."
                        ),
                    ));
                }
                if input && attached.len() > 1 {
                    let target = if active_high { "GND" } else { rail_label };
                    let list = attached.iter().map(|(r, _, _)| r.as_str()).collect::<Vec<_>>().join(", ");
                    let mut targets = vec![pin_target.unwrap_or_else(|| signal.clone())];
                    targets.extend(attached.iter().map(|(r, _, _)| (*r).to_owned()));
                    return Err(Issue::warning(
                        targets,
                        format!("Conflicting pull resistors ({list}) on {signal}"),
                        format!("Use INPUT and keep one resistor from {signal} to {target}."),
                    ));
                }
                let line = bus_line(kind, signal_label);
                if let Some(at) = I2C.iter().position(|i2c| Some(*i2c) == line)
                    && let Some(pins) = i2c
                    && !same(&signal, &format!("uno.{prefix}{}", pins[at].0))
                {
                    return Err(i2c_only(pins, at, &signal));
                }
                if matches!(kind, OLED | LCD | "LED matrix") {
                    for (r, near, far) in &attached {
                        // Sketches drive these lines, so more pull-ups do no harm.
                        if let Some(rail) = any_supply(far) {
                            resistors.remove(r);
                            join(&mut expected, near.clone(), signal.clone());
                            join(&mut expected, far.clone(), rail);
                        }
                    }
                }
                // A part that is on a pin already leaves the resistor there to an LED.
                let wired = timed(kind) && find_gpio(&nodes, prefix, &signal).is_some();
                let resistor = attached.into_iter().find(|(r, ..)| !wired && resistors.contains(r));
                let pull = resistor.is_some() || driven.is_some();
                if let Some((r, near, far)) = resistor {
                    resistors.remove(r);
                    join(&mut expected, near.clone(), signal.clone());
                    if input {
                        let targets = vec![pin_target.unwrap_or_else(|| signal.clone()), r.to_owned()];
                        if active_high {
                            if !same(&far, ground) {
                                return Err(Issue::warning(
                                    targets,
                                    format!("Conflicting pull resistor {r} on {signal}"),
                                    format!("Connect {far} to GND for a pull-down and use INPUT."),
                                ));
                            }
                            join(&mut expected, far, ground.into());
                        } else {
                            if same(&far, ground) {
                                return Err(Issue::warning(
                                    targets,
                                    format!("Conflicting pull resistor {r} on {signal} pulls to GND"),
                                    format!("Connect {far} to {rail_label} and use INPUT."),
                                ));
                            }
                            let far_supply = supply(&far).map_err(|_| {
                                Issue::warning(
                                    targets,
                                    format!("Pull resistor {r} on {signal} must connect {far} to {rail_label}"),
                                    format!("Connect {far} to {rail_label} and use INPUT for active-low wiring."),
                                )
                            })?;
                            join(&mut expected, far.clone(), far_supply);
                        }
                    } else {
                        if line.is_some() {
                            series.push((near, far.clone()));
                        }
                        signal = far;
                    }
                } else if let Some((near, far)) =
                    series.iter().find(|(near, _)| line.is_some() && same(near, &signal))
                {
                    join(&mut expected, near.clone(), signal);
                    signal = far.clone();
                } else if !input && !timed(kind) && !matches!(kind, "Buzzer" | "Relay") {
                    return Err(Issue::warning(
                        vec![signal.clone()],
                        format!("{id} needs a series resistor"),
                        format!(
                            "Connect {signal} through a resistor to an output-capable pin ({outputs_choices})."
                        ),
                    ));
                }
                let pin = gpio(&signal, &key, line)?;
                let pin_id = format!("uno.{prefix}{pin}");
                let pin_name = pin_name(board_kind, &pin_id);
                if let Some((_, outputs_mask)) = esp {
                    if !input && outputs_mask & (1 << pin) == 0 {
                        return Err(Issue::warning(
                            vec![pin_id],
                            format!("{pin_name} is input-only"),
                            format!(
                                "Choose an output-capable pin ({outputs_choices}), or move an input to {pin_name}."
                            ),
                        ));
                    }
                    if input && !pull && (34..=39).contains(&pin) && outputs_mask & (1 << pin) == 0 {
                        let pull_to = if active_high { "GND" } else { "3V3" };
                        return Err(Issue::warning(
                            vec![pin_id],
                            format!("{pin_name} needs an external pull resistor"),
                            format!(
                                "This input-only pin has no internal pull; wire a resistor from {pin_name} to {pull_to} and use INPUT."
                            ),
                        ));
                    }
                } else if active_high && !pull {
                    return Err(Issue::warning(
                        vec![pin_id],
                        format!("{pin_name} needs a pull-down resistor to GND"),
                        format!(
                            "AVR has no internal pull-down; wire a resistor from {pin_name} to GND and use INPUT."
                        ),
                    ));
                }
                join(&mut expected, signal, format!("uno.{prefix}{pin}"));
                if timed(kind) {
                    let device = devices.entry(id).or_default();
                    match self.properties.get(id).cloned().or_else(|| component(&self.parts[id]).1) {
                        Some(Property::Grid(grid)) => _ = device.insert("grid".into(), json!(grid)),
                        Some(Property::Address(address)) => {
                            // Displays of one kind show the same, but others would mix up their commands.
                            if let Some((other, _)) =
                                addresses.insert(address.0, (id, kind)).filter(|(_, k)| *k != kind)
                            {
                                return Err(Issue::warning(
                                    vec![other.to_owned(), id.clone()],
                                    format!("{other} and {id} share I2C address {address}"),
                                    "Give one of them a different I2C address.",
                                ));
                            }
                            device.insert(if kind == LCD { "lcd" } else { "oled" }.into(), json!(address));
                        }
                        _ => (),
                    }
                    device.insert(signal_label.into(), json!(pin));
                    if let Some(Start::Level { start, .. }) = self.control(id) {
                        device.insert("start".into(), json!(start));
                    }
                } else if input {
                    let momentary = handle(kind) == Some(Handle::Toggle { momentary: true });
                    let mut contact = json!({"pin":pin,"pull":pull,"toggle":!momentary});
                    for (flag, on) in [
                        ("active_high", active_high),
                        ("driven", driven.is_some()),
                        ("closed", starts_closed),
                        ("reversed", reversed),
                    ] {
                        if on {
                            contact[flag] = json!(true);
                        }
                    }
                    inputs.insert(key, contact);
                } else {
                    outputs.insert(key, pin);
                }
                Ok(())
            };
            if let Err(issue) = check_channel() {
                problems.push(issue);
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        if adc.is_none() && inputs.is_empty() && outputs.is_empty() && devices.is_empty() {
            return Err(vec![Issue::warning(
                vec![],
                "No digital input or output connected",
                format!("Wire a button, switch, sensor, LED, or buzzer to a valid pin ({choices})."),
            )]);
        }
        if !resistors.is_empty() {
            return Err(resistors
                .into_iter()
                .map(|id| {
                    Issue::warning(
                        vec![id.to_owned()],
                        format!("Unused resistor {id}"),
                        format!("Connect {id} in series with an LED or as an input pull resistor, or remove it."),
                    )
                })
                .collect());
        }
        expected.sort();
        nodes.sort();
        if nodes != expected {
            return Err(vec![Issue::warning(
                vec![],
                "Unexpected branch or short in digital circuit",
                "Use point-to-point nets so each digital pin reaches one component channel without extra branches.",
            )]);
        }
        let mut result = json!({"inputs":inputs,"outputs":outputs});
        if !devices.is_empty() {
            result["devices"] = json!(devices);
        }
        if let Some(adc) = adc {
            result["adc"] = json!(adc);
        }
        Ok(result)
    }

    /// The parts that a digital pin reads or drives, one entry per pin.
    fn digital_parts<'a>(&'a self, nodes: &Nets) -> (Vec<Channel<'a>>, Vec<Issue>) {
        let mut channels = vec![];
        let mut issues = vec![];
        for (id, part) in &self.parts {
            let kind = component(part).0;
            let wired = |terminal: &str| {
                let pin = format!("{id}.{terminal}");
                nodes.iter().any(|net| net.contains(&pin))
            };
            let mut add = |key: String, signal, common, input| {
                channels.push(Channel { key, id, kind, signal, common, input });
            };
            match kind {
                kind if contact(kind) => add(id.clone(), "A", "B", true),
                "Slide switch" => {
                    let common = match (wired("1"), wired("2")) {
                        (true, true) => BOTH,
                        (true, false) => "1",
                        (false, true) => "2",
                        (false, false) => {
                            issues.push(Issue::incomplete(
                                vec![format!("{id}.1"), format!("{id}.2")],
                                format!("Switch {id} has neither side wired"),
                                format!("Connect {id}.1 or {id}.2 to GND, or wire both across supply and GND."),
                            ));
                            continue;
                        }
                    };
                    add(id.clone(), "C", common, true);
                }
                "Photoresistor" | "Thermistor" => add(id.clone(), "1", "2", true),
                "Potentiometer" => add(id.clone(), "W", "2", true),
                kind if powered_sensor(kind) => add(id.clone(), "OUT", "GND", true),
                "LED" | "Diode" | "Schottky diode" => add(id.clone(), "A", "K", false),
                "RGB LED" => {
                    let colors: Vec<_> = ["R", "G", "B"].into_iter().filter(|color| wired(color)).collect();
                    if colors.is_empty() {
                        issues.push(Issue::incomplete(
                            vec![format!("{id}.R"), format!("{id}.G"), format!("{id}.B")],
                            format!("RGB LED {id} has no color pins wired"),
                            format!("Connect {id}.R, {id}.G, or {id}.B through a resistor to a digital pin."),
                        ));
                        continue;
                    }
                    for color in colors {
                        add(format!("{id}.{color}"), color, "K", false);
                    }
                }
                "Buzzer" => add(id.clone(), "+", "-", false),
                "Relay" => add(id.clone(), "IN", "GND", false),
                "Servo" => add(id.clone(), "SIG", "GND", false),
                "LED matrix" | OLED | LCD => {
                    for signal in listens(kind) {
                        add(format!("{id}.{signal}"), signal, "GND", false);
                    }
                }
                "Distance sensor" => {
                    add(format!("{id}.TRIG"), "TRIG", "GND", false);
                    add(format!("{id}.ECHO"), "ECHO", "GND", true);
                }
                "DC motor" => {
                    issues.push(Issue::warning(
                        vec![id.clone()],
                        format!("DC motor {id} cannot be powered by a digital pin"),
                        format!(
                            "Switch {id} with a relay's NO and COM contacts, or inspect it in the Circuit tab."
                        ),
                    ));
                }
                "Zener diode" => {
                    issues.push(Issue::warning(
                        vec![id.clone()],
                        format!("Zener diode {id} is not supported in live digital simulation"),
                        format!(
                            "Move {id} to an analog input or behind a relay, or inspect it in the Circuit tab."
                        ),
                    ));
                }
                _ => (),
            }
        }
        (channels, issues)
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
        for (id, control) in &self.controls {
            let kind = self.parts.get(id).ok_or_else(|| format!("No part {id} to set a state for"))?;
            control.check(id, component(kind).0)?;
        }
        self.controls.retain(|id, control| Start::default_for(component(&self.parts[id]).0) != Some(*control));
        let board = board_context(&self.parts["uno"]);
        let aliases = adc_pins(wiring_board(&self.parts["uno"]).unwrap_or_default());
        let mut choices = pin_choices(&self.parts["uno"]);
        match aliases.len() {
            0 => {}
            1 => choices += " or A0 for an analog input",
            n => choices += &format!(" or A0–A{} for analog inputs", n - 1),
        }
        if self.esp_adc.len() > 16 {
            return Err("Select at most 16 ESP ADC inputs".into());
        }
        for &gpio in &self.esp_adc {
            let cap = wiring_board(&self.parts["uno"])
                .and_then(|id| esp_adc_capability(id, gpio))
                .ok_or_else(|| format!("GPIO{gpio} has no ESP ADC channel"))?;
            if let Some(reason) = cap.warning() {
                return Err(
                    format!("{}: {reason}", pin_name(&self.parts["uno"], &format!("uno.GPIO{gpio}"))).into()
                );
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
                terminals(component(kind).0).ok_or("Unknown component")?
            };
            pins.insert(id.as_str(), labels);
            if id != "uno" {
                endpoints.extend(
                    labels.iter().filter(|label| !optional(kind, label)).map(|label| format!("{id}.{label}")),
                );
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
                let (id, label) = pin
                    .split_once('.')
                    .ok_or_else(|| format!("{pin} needs a pin. Fix: write it as {pin}.pin."))?;
                let Some(available) = pins.get(id) else {
                    return Err(format!(
                        "Unknown pin {pin} on {board} · part {id} is not in the design. Fix: add or reconnect the part before wiring {pin}."
                    ).into());
                };
                if !available.contains(&label) {
                    if id != "uno" {
                        return Err(format!(
                            "Unknown pin {pin} · {id} has the pins {}. Fix: use one of them.",
                            available.join(", ")
                        )
                        .into());
                    }
                    if flash_pin(&self.parts["uno"], label) {
                        return Err(format!(
                            "The flash memory of {board} needs {label}. Fix: use another pin ({choices})."
                        )
                        .into());
                    }
                    return Err(format!(
                        "Unknown pin {pin} on {board} · {label} is not available on this board. Fix: use a valid pin ({choices})."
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
        let kind = self.parts["uno"].as_str();
        let pin_names: BTreeMap<_, _> =
            board_pins.iter().filter_map(|pin| Some((pin, printed_name(kind, pin)?))).collect();
        let pin_notes: BTreeMap<_, _> =
            board_pins.iter().filter_map(|pin| Some((pin, pin_note(kind, pin)?))).collect();
        nets.sort();
        // All contacts closed, with every slide switch on either side.
        let closed = ["1", "2"].map(|side| {
            let mut closed = nets.clone();
            for (id, kind) in &self.parts {
                match component(kind).0 {
                    kind if contact(kind) => join(&mut closed, format!("{id}.A"), format!("{id}.B")),
                    "Slide switch" => join(&mut closed, format!("{id}.C"), format!("{id}.{side}")),
                    _ => (),
                }
            }
            closed
        });
        let mut issues = collect_static_issues(&nets, &closed, &self.parts, &endpoints);
        let plan = if wiring_board(&self.parts["uno"]).is_none_or(can_simulate) {
            if issues.is_empty() {
                match self.interactive(&nets) {
                    Ok(plan) => Some(plan),
                    Err(more) => {
                        issues.extend(more);
                        None
                    }
                }
            } else {
                // Still validate completely wired parts even when other parts on the canvas are unwired.
                let has_static_error = issues.iter().any(|issue| issue.severity == IssueSeverity::Error);
                if !has_static_error
                    && let Some((subset, subset_nets)) = wired_subset(self, &nets, &endpoints)
                    && let Err(more) = subset.interactive(&subset_nets)
                {
                    issues.extend(more.into_iter().filter(|i| i.title != "No digital input or output connected"));
                }
                None
            }
        } else {
            // The other rules are about what F5 can run.
            None
        };
        issues.sort_by_key(|issue| std::cmp::Reverse(issue.severity));
        let mut identity = json!([self.version, self.parts, nets]);
        let parts = identity.as_array_mut().expect("identity is a list");
        if !self.esp_adc.is_empty() || !self.properties.is_empty() {
            parts.push(json!(self.properties));
        }
        if !self.esp_adc.is_empty() {
            parts.push(json!(self.esp_adc));
        }
        if !self.controls.is_empty() {
            parts.push(json!({"controls":self.controls}));
        }
        Ok(
            json!({"graph":self,"pin_aliases":pin_aliases,"pin_names":pin_names,"pin_notes":pin_notes,"pins":pins,"nets":nets,"ready":plan.is_some(),"interactive":plan,"issues":issues,
            "connectivity_sha256":sha(identity.to_string().as_bytes())}),
        )
    }
}

#[cfg(test)]
pub(crate) mod tests;
