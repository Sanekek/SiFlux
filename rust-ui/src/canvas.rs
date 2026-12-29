//! Schematic canvas: parts, wires, gestures, selection, clipboard and undo.
//!
//! Sections: submodules and state types (`Command`, `Gesture`, `Placement`, `Clipboard`,
//! `Canvas`); pin and graph helpers (`gpio_details`, `wire`, `remove`, `rotate`); editing,
//! clipboard and undo (`apply`, `commit`, `paste`, `execute`, `edit`); viewport, signals, menus
//! and draw loop (`hint`, `view`, `signal`, `context_menu`, `click`, `drag`, `placing`,
//! `shortcuts`, `draw`).
use crate::{Result, run::Contacts, shortcuts::Shortcut, theme::*};
use eframe::egui::*;
use embedded_lab::desktop::{Family, Grid, Rows, Sample, Start};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod apart;
mod arrange;
mod board;
mod buzzer;
mod circuit;
mod control;
mod effect;
pub(crate) use buzzer::Buzzer;
pub use circuit::Place;
use control::Level;
pub(crate) use control::start_position;
mod geometry;
mod library;
pub(crate) mod live;
mod marks;
mod neat;
use live::Live;
mod paint;
mod properties;
mod review;
pub mod route;
mod supply;
pub mod symbol;
mod tidy;
mod tools;
mod trace;
pub use review::Review;
pub use tidy::tidy;
mod value;
use geometry::Diagram;
use route::Routes;
use value::property;

const GOLD: Color32 = rgb(0xf2cc93);
type Selection = BTreeSet<String>;
#[derive(Clone, Copy)]
pub enum Command {
    Undo,
    Redo,
    Rotate,
    Copy,
    Cut,
    Paste,
    Delete,
    SelectAll,
    /// Places all parts anew.
    Tidy,
    Duplicate,
    /// Removes the wires of the selected parts.
    Unwire,
}
enum CanvasMenu {
    Edit(Pos2),
    Pin(String),
}
enum Gesture {
    Pan,
    Box { start: Pos2, base: Selection },
    Move { start: Pos2, anchor: Pos2, turns: u64 },
}
struct Inline {
    id: String,
    value: bool,
    text: String,
    focus: bool,
}
/// A part that follows the pointer until it is placed.
struct Placement {
    kind: String,
    value: Option<Value>,
    angle: u64,
    /// Dragged from the library, so it ends with the button. Otherwise every click places another one.
    drag: bool,
    /// Where Enter places it while the pointer is elsewhere.
    slot: Option<Vec2>,
    /// Where the last one is, so a double click places only one.
    last: Option<Vec2>,
    /// The part at zero, for this name and rotation.
    part: Option<(String, u64, geometry::Part)>,
    /// Where it is held, and where it lands from there if there is room.
    aim: Option<(Vec2, Option<Vec2>)>,
}
#[derive(Clone)]
struct Clipboard {
    parts: BTreeMap<String, CopiedPart>,
    wires: Vec<[String; 2]>,
    supplies: Vec<(String, &'static str)>,
}
#[derive(Clone)]
struct CopiedPart {
    kind: String,
    origin: Vec2,
    mid: Vec2,
    label: Value,
    property: Value,
    control: Value,
    rotation: Value,
}
/// A circuit to go back to, and how it was without the changes of assistants that were open then.
struct Step {
    graph: Value,
    open: Option<marks::Open>,
}
#[derive(Default)]
pub struct Canvas {
    info: Value,
    circuit: circuit::Circuit,
    live: live::State,
    inspector: live::Inspector,
    pub inspector_visible: bool,
    /// Changes of assistants that the user did not keep or undo yet.
    marks: Option<Box<marks::Marks>>,
    /// The problems that these changes cause. `unchecked` if it is not about them yet.
    effect: effect::Effect,
    unchecked: bool,
    /// What changed outside of the wiring, for the bar above it. The user asks to see that with `next_change`.
    pub elsewhere: String,
    pub next_change: bool,
    /// The user keeps (true) or undoes all changes, here and in the code.
    pub decided: Option<bool>,
    pub diff_available: bool,
    pub show_diff: bool,
    /// Room for the view switch at the start of the toolbar.
    pub bar_inset: f32,
    colors: paint::WireColors,
    trace: trace::Trace,
    menu: Option<CanvasMenu>,
    picker: Option<board::Picker>,
    arranger: Option<arrange::Arranger>,
    diagram: Diagram,
    routes: Routes,
    preview: Option<apart::Preview>,
    pub free: bool,
    /// Pointing at something shows only what it is connected to.
    pub highlight: bool,
    pub changed: bool,
    zoom: f32,
    pan: Vec2,
    selected: Selection,
    pending: Option<String>,
    undo: VecDeque<Step>,
    /// What Undo took back, until the next change.
    redo: Vec<Step>,
    gesture: Option<Gesture>,
    inline: Option<Inline>,
    field: Option<String>,
    /// A level that is still being typed or dragged.
    level: Option<(control::Bound, i16)>,
    error: String,
    shelf: library::Shelf,
    placement: Option<Placement>,
    copy: Option<Clipboard>,
    tidying: Option<neat::Tidying>,
    /// Board pins that the code points at, by their names in the wiring.
    pub called: Vec<String>,
    /// Where the pointer was over the wiring in the last frame.
    over: Option<(Pos2, f32)>,
    /// The part under the pointer that a click selects.
    pointed: Option<String>,
    glide: apart::Glide,
    reveal: bool,
    /// Whether all parts were in sight in the last frame.
    whole: bool,
    /// Then they should be after this change too.
    keep_whole: bool,
    reveal_pin: Option<(String, Rect)>,
    pin_accent: Option<(String, f64)>,
    pub command: Option<Command>,
    pasted: bool,
    /// Puts the keys in the search of the library, which opens for that.
    pub find_part: bool,
    pub standalone_only: bool,
    #[cfg(test)]
    pub(crate) test_pins: BTreeMap<String, Pos2>,
}
fn view_fit(bounds: Rect) -> f32 {
    (bounds.width() / 800.).min(bounds.height() / 410.).clamp(0.01, 2.5)
}
fn family(info: &Value) -> Option<Family> {
    embedded_lab::desktop::wiring_family(info["graph"]["parts"]["uno"].as_str()?)
}
fn digital_prefix(info: &Value) -> &'static str {
    family(info).map_or("D", Family::pin_prefix)
}

/// What the board prints beside a pin: `D1` for `GPIO5` on a D1 mini.
fn printed<'a>(info: &'a Value, label: &'a str) -> &'a str {
    info["pin_names"][label].as_str().unwrap_or(label)
}
/// The same for the number of a digital pin. It is A4 instead of D18 if that is where the wire is.
fn digital_name(info: &Value, pin: u64) -> String {
    let label = format!("{}{pin}", digital_prefix(info));
    let wired = |label: &str| {
        let pin = format!("uno.{label}");
        info["nets"].as_array().into_iter().flatten().filter_map(Value::as_array).flatten().any(|end| *end == *pin)
    };
    let alias = info["pin_aliases"][&label].as_str().filter(|alias| wired(alias) && !wired(&label));
    alias.unwrap_or_else(|| printed(info, &label)).to_owned()
}
/// A terminal in a message, such as `led.A` or `uno.D1 (GPIO5)`.
fn called(info: &Value, pin: &str) -> String {
    let name = pin.strip_prefix("uno.").and_then(|label| Some((label, info["pin_names"][label].as_str()?)));
    name.map_or_else(|| pin.to_owned(), |(label, name)| format!("uno.{name} ({label})"))
}

fn gpio_details(info: &Value, pin: &str, standalone_only: bool) -> Option<Vec<String>> {
    let board = embedded_lab::desktop::wiring_board(info["graph"]["parts"]["uno"].as_str()?)?;
    let label = pin.strip_prefix("uno.")?;
    let note = info["pin_notes"][label].as_str().map(str::to_owned);
    if label.starts_with('A') && note.is_some() {
        return Some([label.to_owned(), "Analog input only".into()].into_iter().chain(note).collect());
    }
    let n = label.strip_prefix("GPIO")?.parse::<u8>().ok()?;
    let direction = embedded_lab::desktop::esp_gpio_direction(board, n)?;
    let name = printed(info, label);
    let mut lines = vec![
        if name == label { label.to_owned() } else { format!("{name} · {label}") },
        match direction {
            embedded_lab::desktop::EspGpioDirection::InputOnly => "Digital input only".into(),
            embedded_lab::desktop::EspGpioDirection::InputOutput => "Digital input/output".into(),
        },
    ];
    if let Some(cap) = embedded_lab::desktop::esp_adc_capability(board, n) {
        lines.push(format!("ADC{} · Channel {}", cap.adc.unit, cap.adc.channel));
        if let Some(warning) = cap.warning() {
            lines.push(warning.into());
        } else if !standalone_only {
            lines.push("Click the pin to choose ADC or digital mode".into());
        }
        lines.push("Its voltage is in the Circuit tab".into());
    } else if family(info) == Some(Family::Esp32) {
        lines.push("No ADC channel".into());
    }
    lines.extend(note);
    Some(lines)
}
fn input_mode(v: &Value) -> (&'static str, &'static str) {
    let external = v["pull"] == true;
    let active_high = v["active_high"] == true;
    if v["driven"] == true {
        return ("INPUT", "driven by the part");
    }
    match (external, active_high) {
        (true, true) => ("INPUT", "external pull-down, active-high"),
        (true, false) => ("INPUT", "external pull-up, active-low"),
        (false, true) => ("INPUT_PULLDOWN", "internal pull-down, active-high"),
        (false, false) => ("INPUT_PULLUP", "internal pull-up, active-low"),
    }
}
fn driven_high(sample: Sample, pin: u64) -> bool {
    sample.levels & sample.outputs & (1 << pin) != 0
}
/// Between the points of the grid.
const GRID: f32 = 20.;
fn snap(p: Vec2, free: bool) -> Vec2 {
    if free { p.round() } else { (p / GRID).round() * GRID }
}
fn origin(g: &Value, id: &str) -> Vec2 {
    let l = &g["layout"][id];
    vec2(l[0].as_f64().unwrap_or_default() as f32, l[1].as_f64().unwrap_or_default() as f32)
}
fn position(p: Vec2) -> Value {
    json!([p.x.round() as i32, p.y.round() as i32])
}
fn wire(g: &mut Value, a: &str, b: &str) {
    let Some(wires) = g["wires"].as_array_mut() else {
        return;
    };
    if let Some(i) = wires.iter().position(|w| (w[0] == a && w[1] == b) || (w[0] == b && w[1] == a)) {
        wires.remove(i);
    } else if a != b {
        wires.push(json!([a, b]))
    }
}
fn remove(g: &mut Value, id: &str, new: Option<&str>) {
    for field in ["parts", "layout", "properties", "controls", "rotations"] {
        if let Some(map) = g.get_mut(field).and_then(Value::as_object_mut)
            && let Some(old) = map.remove(id)
            && let Some(name) = new
        {
            map.insert(name.into(), old);
        }
    }
    let prefix = format!("{id}.");
    if let Some(wires) = g["wires"].as_array_mut() {
        wires.retain_mut(|pair| {
            for i in 0..2 {
                if let Some(pin) = pair[i].as_str().and_then(|s| s.strip_prefix(&prefix)) {
                    let Some(name) = new else { return false };
                    pair[i] = json!(format!("{name}.{pin}"));
                }
            }
            true
        });
    }
}
/// What the names of new parts of this kind start with.
fn prefix(kind: &str) -> &'static str {
    match kind {
        "Resistor" => "R",
        "Potentiometer" => "RV",
        "LED" | "Diode" | "Schottky diode" | "Zener diode" => "D",
        "RGB LED" => "RGB",
        "Capacitor" => "C",
        "Inductor" => "L",
        "Pushbutton" | "Switch" | "Slide switch" | "Limit switch" | "Reed switch" | "Tilt switch" => "SW",
        "Thermistor" => "TH",
        "Moisture sensor" => "MS",
        "Water sensor" => "WS",
        "Motion sensor" => "PIR",
        "Obstacle sensor" => "IR",
        "Touch sensor" => "TS",
        "Distance sensor" => "SONAR",
        "Servo" => "SERVO",
        symbol::MATRIX => "MATRIX",
        symbol::OLED => "OLED",
        symbol::LCD => "LCD",
        "Relay" => "K",
        "DC motor" => "M",
        "Battery" => "BT",
        "Photoresistor" => "PR",
        "Fuse" => "F",
        "Buzzer" => "BZ",
        "Ground" => "GND",
        _ => "J",
    }
}
pub fn rotate(v: Vec2, deg: u64) -> Vec2 {
    match deg {
        90 => vec2(-v.y, v.x),
        180 => -v,
        270 => vec2(v.y, -v.x),
        _ => v,
    }
}

impl Canvas {
    #[cfg(test)]
    pub fn whole(&self) -> bool {
        self.whole
    }
    #[cfg(test)]
    pub fn settle_tidy(&mut self, g: &mut Value) {
        while self.tidying.is_some() {
            self.tidied(g);
        }
    }
    /// Finishes time-sliced routing so tests do not depend on frame timing under load.
    #[cfg(test)]
    pub fn settle_routes(&mut self) {
        while self.routes.advance(&self.diagram) {}
    }
    #[cfg(test)]
    pub fn pin_at(&self, pin: &str) -> Pos2 {
        self.diagram.pins[pin].0
    }
    #[cfg(test)]
    pub fn board_size(&self) -> Vec2 {
        self.diagram.parts["uno"].bounds.size()
    }
    #[cfg(test)]
    pub fn routed(&self) -> bool {
        self.routes.done()
    }
    pub fn load(graph: &Value) -> Result<Self> {
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(graph)?)?;
        Ok(Self::from_description(info))
    }
    pub fn from_description(info: Value) -> Self {
        let diagram = Diagram::new(&info["graph"], &info);
        let routes = Routes::new(&diagram);
        let colors = paint::WireColors::default().updated(&info);
        Self { inspector: live::Inspector::new(&info), info, colors, diagram, routes, ..Default::default() }
    }
    /// The color of the wires on a pin of the board, such as D2, as printed there.
    pub fn wire_color(&self, pin: &str) -> Option<Color32> {
        let names = self.info["pin_names"].as_object();
        let label = names.and_then(|names| names.iter().find(|(_, name)| *name == pin)).map(|(label, _)| label);
        self.colors.of(&format!("uno.{}", label.map_or(pin, String::as_str)))
    }
    pub fn buzzer_active(&mut self, sample: Sample) -> bool {
        if !sample.ready {
            return false;
        }
        self.live.switch_loads(&self.info, sample);
        let buzzer = |id: &str| self.info["components"][id]["kind"] == "Buzzer";
        self.live.loads.active.iter().any(|id| buzzer(id))
            || self.panel()["outputs"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(id, pin)| buzzer(id) && pin.as_u64().is_some_and(|n| driven_high(sample, n)))
    }
    pub fn panel(&self) -> &Value {
        &self.info["interactive"]
    }
    fn apply(&mut self, g: &mut Value, next: &Value, record: bool) -> Result<()> {
        let mut info = embedded_lab::desktop::describe(&serde_json::to_vec(next)?)?;
        // Keep an implicit terminal visible when its last wire is removed.
        if record && next["version"] == 2 && next["board_slots"] == g["board_slots"] {
            let existing = board::visible(g, &self.info);
            let new = board::visible(next, &info);
            if !existing.is_subset(&new) {
                let mut fixed = next.clone();
                fixed["board_slots"] = json!(self.arrange_pins(&existing, next));
                info = embedded_lab::desktop::describe(&serde_json::to_vec(&fixed)?)?;
            }
        }
        let previous = std::mem::replace(g, info["graph"].clone());
        let changed = *g != previous;
        self.changed |= changed;
        if !circuit::same_circuit(g, &previous) {
            self.circuit.changed();
        }
        let diagram = Diagram::new(g, &info);
        if let Some(apart::Preview { diagram: d, routes: r, .. }) = self.preview.take() {
            if !r.is_preview() && d.parts == diagram.parts && d.wires == diagram.wires {
                self.routes = r;
            } else if !self.routes.unchanged(&self.diagram, &diagram) {
                self.routes = r.next(&d, &diagram, false);
            }
        } else if !self.routes.unchanged(&self.diagram, &diagram) {
            self.routes = self.routes.next(&self.diagram, &diagram, false);
        }
        self.trace.changed();
        self.pin_accent = None;
        self.reveal_pin = None;
        self.menu = None;
        self.diagram = diagram;
        self.colors = self.colors.updated(&info);
        self.inspector.refresh(&info);
        self.info = info;
        self.selected.retain(|id| g["parts"].get(id).is_some());
        // Undo can empty the place of the last part.
        if let Some(mut held) = self.placement.take() {
            held.last = None;
            held.aim = None;
            held.slot = held.slot.map(|_| self.slot(&held.kind, held.value.as_ref()));
            self.placement = Some(held);
        }
        self.field = None;
        self.level = None;
        self.inline = None;
        self.tidying = None;
        self.pending = None;
        self.gesture = None;
        self.error.clear();
        if record {
            let open = self.open();
            self.follow(&previous);
            self.remember(Step { graph: previous, open }, g);
        }
        Ok(())
    }
    /// Makes a change one step for Undo.
    fn remember(&mut self, previous: Step, now: &Value) {
        if previous.graph != *now {
            if self.undo.len() >= 64 {
                self.undo.pop_front();
            }
            self.undo.push_back(previous);
            self.redo.clear();
        }
    }
    fn commit(&mut self, g: &mut Value, mut next: Value) {
        if *g != next
            && let Err(e) = self.keep_apart(g, &mut next).and_then(|()| self.apply(g, &next, true))
        {
            self.error = e.to_string();
            self.selected.retain(|id| g["parts"].get(id).is_some());
            self.field = None;
            self.preview = None;
        }
    }
    fn select(&mut self, ids: Selection) {
        if self.selected != ids {
            self.selected = ids;
            self.field = None;
            self.level = None;
        }
        self.circuit.select();
        self.error.clear();
        self.pending = None;
    }
    /// A name for a new part. A part that an assistant removed can come back, so its name is not free yet.
    fn next_id(&self, g: &Value, kind: &str) -> String {
        let prefix = prefix(kind);
        let free =
            |id: &String| g["parts"][id].is_null() && self.base().is_none_or(|base| base["parts"][id].is_null());
        (1..=512).map(|i| format!("{prefix}{i}")).find(free).unwrap_or_default()
    }
    fn add(&mut self, g: &mut Value, kind: &str, value: Option<Value>, at: Vec2, angle: u64) {
        let id = self.next_id(g, kind);
        g["version"] = json!(2);
        g["parts"][&id] = json!(kind);
        g["layout"][&id] = position(at - symbol::offset(kind));
        if let Some(value) = value {
            g["properties"][&id] = value;
        }
        if angle != 0 && kind != "Junction" {
            g["rotations"][&id] = json!(angle);
        }
        self.select(Selection::from([id]));
    }
    /// A free place for a new part.
    fn slot(&self, kind: &str, value: Option<&Value>) -> Vec2 {
        let mut center = Vec2::ZERO;
        let offset = symbol::offset(kind);
        for i in 0..144 {
            center = snap(
                vec2((300 + i % 2 * 240 + i / 6 % 4 * 480) as f32, (24 + i % 6 / 2 * 112 + i / 24 * 336) as f32)
                    + offset,
                self.free,
            );
            let corner = (center - offset).to_pos2();
            let mut slot = Rect::from_min_size(corner, vec2(146., 78.)).expand2(vec2(32., 28.));
            if let Some(bounds) = symbol::display_bounds(kind, value) {
                slot = slot.union(bounds.translate(center).expand(28.));
            }
            if self.diagram.parts.values().all(|p| !p.body().intersects(slot))
                && self.diagram.marks.values().all(|mark| !mark.area.intersects(slot))
            {
                break;
            }
        }
        center
    }
    /// The selected parts without the board, with the wires between them.
    fn copied(&self, g: &Value) -> Clipboard {
        let mut parts = BTreeMap::new();
        for id in self.selected.iter().filter(|id| *id != "uno") {
            let part = &self.diagram.parts[id];
            parts.insert(
                id.clone(),
                CopiedPart {
                    kind: self.info["components"][id]["kind"].as_str().unwrap_or_default().into(),
                    origin: origin(g, id),
                    mid: part.mid.to_vec2(),
                    label: g["parts"][id].clone(),
                    property: g["properties"][id].clone(),
                    control: g["controls"][id].clone(),
                    rotation: g["rotations"][id].clone(),
                },
            );
        }
        let internal = |pin: &String| pin.split_once('.').is_some_and(|(id, _)| parts.contains_key(id));
        let wires = self.diagram.wires.iter().filter(|w| w.iter().all(internal)).cloned().collect();
        let supplies = self.diagram.supplied.iter().filter(|(pin, _)| internal(pin));
        let supplies = supplies.map(|(pin, rail)| (pin.clone(), *rail)).collect();
        Clipboard { parts, wires, supplies }
    }
    fn paste_at(&mut self, g: &mut Value, at: Option<Pos2>) {
        if let Some(copy) = self.copy.clone() {
            self.edit(g, |canvas, next| canvas.paste(next, &copy, at));
        }
    }
    /// Whether a pin belongs to a selected part. The board does not count.
    fn on_selected(&self, pin: &str) -> bool {
        pin.split_once('.').is_some_and(|(id, _)| id != "uno" && self.selected.contains(id))
    }
    fn paste(&mut self, g: &mut Value, copy: &Clipboard, at: Option<Pos2>) {
        let Some(first) = copy.parts.values().next() else { return };
        let anchor = first.mid;
        let shift = snap(at.map_or(anchor, |p| p.to_vec2()), self.free) - anchor;
        let shift = apart::inside(copy.parts.values().map(|part| part.origin), shift);
        let mut names = BTreeMap::new();
        g["version"] = json!(2);
        for (id, part) in &copy.parts {
            let name = self.next_id(g, &part.kind);
            g["parts"][&name] = part.label.clone();
            for (key, value) in
                [("properties", &part.property), ("controls", &part.control), ("rotations", &part.rotation)]
            {
                if !value.is_null() {
                    g[key][&name] = value.clone();
                }
            }
            g["layout"][&name] = position(part.origin + shift);
            names.insert(id.as_str(), name);
        }
        let map = |s: &str| {
            let (id, pin) = s.split_once('.')?;
            Some(format!("{}.{pin}", names.get(id)?))
        };
        for pair in &copy.wires {
            if let (Some(a), Some(b)) = (map(&pair[0]), map(&pair[1])) {
                wire(g, &a, &b)
            }
        }
        let supplies: Vec<_> = copy.supplies.iter().filter_map(|(pin, rail)| Some((map(pin)?, *rail))).collect();
        self.paste_supplies(g, &supplies);
        self.select(names.into_values().collect());
        self.reveal = true;
    }
    fn turn(&self, g: &mut Value, quarters: u64) {
        for id in &self.selected {
            if g["parts"][id] == "Junction" {
                continue;
            }
            g["version"] = json!(2);
            let deg = (g["rotations"][id].as_u64().unwrap_or_default() + 90 * quarters) % 360;
            if deg != 0 {
                g["rotations"][id] = json!(deg)
            } else if let Some(map) = g.get_mut("rotations").and_then(Value::as_object_mut) {
                map.remove(id);
            }
        }
    }
    pub fn enabled(&self, c: Command) -> bool {
        match c {
            Command::Undo => !self.undo.is_empty(),
            Command::Redo => !self.redo.is_empty(),
            Command::Copy | Command::Cut | Command::Delete | Command::Duplicate => {
                self.selected.iter().any(|id| id != "uno")
            }
            Command::Rotate => self.selected.iter().any(|id| self.info["components"][id]["kind"] != "Junction"),
            Command::Paste => self.copy.is_some(),
            Command::SelectAll => true,
            Command::Unwire => self
                .diagram
                .wires
                .iter()
                .flatten()
                .chain(self.diagram.supplied.keys())
                .any(|pin| self.on_selected(pin)),
            Command::Tidy => self.diagram.parts.len() > 1 && self.tidying.is_none(),
        }
    }
    fn execute(&mut self, g: &mut Value, c: Command) {
        if !self.enabled(c) {
            return;
        }
        if matches!(c, Command::Copy | Command::Cut) {
            self.copy = Some(self.copied(g));
        }
        match c {
            Command::Copy => (),
            Command::SelectAll => self.select(self.diagram.parts.keys().cloned().collect()),
            Command::Undo => {
                if let Some(old) = self.undo.pop_back() {
                    let current = Step { graph: g.clone(), open: self.open() };
                    match self.apply(g, &old.graph, false) {
                        Ok(()) => {
                            self.set_open(old.open);
                            self.redo.push(current);
                            self.keep_whole = self.whole;
                        }
                        Err(e) => {
                            self.undo.push_back(old);
                            self.error = e.to_string();
                        }
                    }
                }
            }
            Command::Redo => {
                if let Some(next) = self.redo.pop() {
                    let current = Step { graph: g.clone(), open: self.open() };
                    match self.apply(g, &next.graph, false) {
                        Ok(()) => {
                            self.set_open(next.open);
                            self.undo.push_back(current);
                            self.keep_whole = self.whole;
                        }
                        Err(e) => {
                            self.redo.push(next);
                            self.error = e.to_string();
                        }
                    }
                }
            }
            Command::Tidy => match neat::Tidying::start(g) {
                Ok(tidying) => {
                    self.error.clear();
                    self.pending = None;
                    self.tidying = Some(tidying);
                }
                Err(e) => self.error = e.to_string(),
            },
            Command::Rotate => self.edit(g, |canvas, next| canvas.turn(next, 1)),
            Command::Paste => self.paste_at(g, None),
            Command::Duplicate => {
                let copy = self.copied(g);
                self.edit(g, |canvas, next| canvas.paste(next, &copy, None));
            }
            Command::Unwire => self.edit(g, |canvas, next| {
                if let Some(wires) = next["wires"].as_array_mut() {
                    let cut = |end: &Value| end.as_str().is_some_and(|pin| canvas.on_selected(pin));
                    wires.retain(|pair| !cut(&pair[0]) && !cut(&pair[1]));
                }
                canvas.keep_supplies(next, |pin| canvas.on_selected(pin));
            }),
            Command::Cut | Command::Delete => self.edit(g, |canvas, next| {
                next["version"] = json!(2);
                for id in canvas.selected.iter().filter(|id| *id != "uno") {
                    remove(next, id, None)
                }
                canvas.keep_supplies(next, |_| false);
            }),
        }
    }
    /// Shows the tidy circuit when it is ready.
    fn tidied(&mut self, g: &mut Value) {
        if self.gesture.is_some() || self.inline.is_some() || self.asks() {
            return;
        }
        let Some(result) = self.tidying.as_ref().and_then(neat::Tidying::take) else { return };
        let same = self.tidying.take().is_some_and(|tidying| tidying.graph == *g);
        match result {
            Ok(Some(next)) if same => {
                self.commit(g, next);
                // The parts can be anywhere, so the view shows all of them.
                self.zoom = 0.;
            }
            Ok(None) if same => self.error = "This circuit is tidy already.".into(),
            Err(e) => self.error = e.into(),
            _ => {}
        }
    }
    fn edit(&mut self, g: &mut Value, change: impl FnOnce(&mut Self, &mut Value)) {
        let mut next = g.clone();
        change(self, &mut next);
        self.commit(g, next);
    }
    /// Another size of the selected LED matrices, or another order of their modules.
    fn change_grids(&mut self, g: &mut Value, change: impl Fn(&Grid) -> Grid) {
        let mut last = None;
        self.edit(g, |canvas, next| {
            for id in &canvas.selected {
                if let Some(old) = value::grid(Some(&canvas.info["components"][id]["value"])) {
                    let new = json!({"grid":change(&old)});
                    next["version"] = json!(2);
                    next["properties"][id] = new.clone();
                    last = Some(new);
                }
            }
        });
        if let Some(last) = last.filter(|_| self.error.is_empty()) {
            self.shelf.remember(symbol::MATRIX, last);
        }
    }
    /// What was chosen or typed for the selected parts. Another size of an LED matrix keeps the order of
    /// regular rows.
    fn change_field(&mut self, g: &mut Value, kind: &str, s: &str) {
        // A map has no x in it. It is what it says, also if its rows are regular.
        let size = s.contains(['x', 'X', '×']).then(|| s.parse::<Grid>().ok()?.rows()).flatten();
        match size {
            Some(new) if kind == symbol::MATRIX && !(new.snake || new.top) => self.change_grids(g, |old| {
                old.rows().map_or(new, |old| Rows { rows: new.rows, columns: new.columns, ..old }).into()
            }),
            _ => self.change_value(g, kind, s),
        }
    }
    fn change_value(&mut self, g: &mut Value, kind: &str, s: &str) {
        let Some(prop) = property(kind) else { return };
        let v = match prop.read(s) {
            Ok(v) => v,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        self.edit(g, |canvas, next| {
            for id in &canvas.selected {
                next["version"] = json!(2);
                next["parts"][id] = json!(kind);
                next["properties"][id] = v.clone();
            }
        });
        if self.error.is_empty() {
            self.shelf.remember(kind, v);
        }
    }
    fn change_start(&mut self, g: &mut Value, change: impl Fn(Start) -> Start) {
        self.edit(g, |canvas, next| {
            for id in &canvas.selected {
                if let Some(start) = control::start(&canvas.info["components"][id]) {
                    next["version"] = json!(2);
                    next["controls"][id] = json!(change(start));
                }
            }
        });
    }
    fn rename(&mut self, g: &mut Value, id: &str, name: &str) {
        if name == id {
            return;
        }
        if name.is_empty()
            || name.len() > embedded_lab::desktop::MAX_PART_ID
            || !name.bytes().all(|b| b.is_ascii_alphanumeric())
            || g["parts"].get(name).is_some()
            || self.base().is_some_and(|base| base["parts"].get(name).is_some())
            || id == "uno"
        {
            self.error = format!(
                "Use a unique name with 1–{} ASCII letters or digits.",
                embedded_lab::desktop::MAX_PART_ID
            );
            return;
        }
        let base = self.base().cloned();
        self.edit(g, |_, next| {
            next["version"] = json!(2);
            remove(next, id, Some(name));
        });
        if g["parts"].get(name).is_some() {
            self.follow_name(base, id, name);
            self.select(Selection::from([name.into()]));
        }
    }
}

impl Canvas {
    fn hint(&self, ctx: &Context) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        if self.inline.is_some() {
            return "Enter to apply · Esc to cancel".into();
        }
        if let Some(placement) = self.placement.as_ref().filter(|placement| !placement.drag) {
            let value = property(&placement.kind).zip(placement.value.as_ref());
            let value = value.map(|(q, value)| format!(" {}", q.display(&json!({"value":value}))));
            let rotate = match Shortcut::Rotate.label(ctx) {
                key if key.is_empty() => key,
                key => format!("{key} to rotate · "),
            };
            return format!("{}{}   ·   {rotate}Esc to stop", placement.kind, value.unwrap_or_default());
        }
        if let Some(pin) = &self.pending {
            let mut message = format!("From {}   ·   Choose another pin", called(&self.info, pin));
            let neighbors: Vec<_> = self
                .diagram
                .wires
                .iter()
                .filter(|w| w.contains(pin))
                .take(5)
                .map(|w| called(&self.info, &w[usize::from(&w[0] == pin)]))
                .collect();
            if !neighbors.is_empty() {
                message += &format!("   ·   Wired to {}", neighbors[..neighbors.len().min(4)].join(", "));
                if neighbors.len() > 4 {
                    message += " …"
                }
            }
            return message;
        }
        if self.info["graph"]["version"] == 2 && self.diagram.parts.len() == 1 && self.diagram.wires.is_empty() {
            return "Right-click the board to add pins · Click two terminals to wire them".into();
        }
        if self.standalone_only && self.panel().is_object() {
            return crate::project::ESP_ADC_SIMULATION_LIMIT.into();
        }
        self.info["issue"].as_str().unwrap_or_default().into()
    }
    fn model_notes(&self) -> Vec<&'static str> {
        let kinds: BTreeSet<_> = self.info["components"]
            .as_object()
            .into_iter()
            .flat_map(|parts| parts.iter())
            .filter(|(id, _)| {
                !self.panel()["adc"]["ids"].as_array().is_some_and(|ids| ids.iter().any(|v| v == *id))
            })
            .filter_map(|(_, p)| p["kind"].as_str())
            .collect();
        let mut notes = vec![];
        if family(&self.info) == Some(Family::Esp32) {
            notes.push("ESP registers only · no pin routing");
        }
        for (kind, note) in [
            ("Potentiometer", "Click the potentiometer to switch HIGH or LOW."),
            ("Photoresistor", "Click the light sensor to switch between dark and light."),
            ("Thermistor", "Click the thermistor to switch between cold and hot."),
            (
                "Moisture sensor",
                "Click the moisture sensor to switch between dry and wet. Its pin is LOW when wet.",
            ),
            ("Water sensor", "Click the water sensor to switch between dry and wet. Its pin is HIGH when wet."),
            ("Obstacle sensor", "The obstacle sensor is LOW while it sees something."),
            ("Distance sensor", "Drag the distance sensor to move what stands in front of it."),
            ("Servo", "Servos turn from 0 to 180° for pulses of 544 to 2400 µs."),
            (symbol::MATRIX, "LED matrix colors, brightness and current are estimates."),
            (symbol::OLED, "OLED colors and brightness are estimates."),
            (symbol::LCD, "LCD colors are estimates. The contrast is set right."),
            ("RGB LED", "RGB LED colors light up separately. PWM brightness is not shown."),
            ("Relay", "Relays switch at once. Loads show their steady state."),
            ("Capacitor", "Capacitors act as open circuits."),
            ("Inductor", "Inductors act as short circuits."),
            ("Fuse", "Fuses stay intact."),
            ("Battery", "Batteries act as ideal supplies."),
            ("Buzzer", "Buzzer sounds when HIGH."),
            ("Diode", "Diodes indicate drive only."),
            ("Schottky diode", "Schottky diodes indicate drive only."),
        ] {
            if kinds.contains(kind) {
                notes.push(note);
            }
        }
        notes
    }
    fn pin_plan(&self) -> String {
        self.format_pin_plan(false)
    }
    fn format_pin_plan(&self, detailed: bool) -> String {
        if self.info["graph"]["version"] == 1 {
            let detail = if detailed { " (external pull-up, active-low)" } else { "" };
            return format!("sw D2 INPUT{detail} · led D13 OUTPUT");
        }
        let name = |pin| digital_name(&self.info, pin);
        let board_kind = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
        let board = embedded_lab::desktop::wiring_board(board_kind);
        let adc_note = |pin: u64| {
            board
                .and_then(|board| {
                    u8::try_from(pin).ok().and_then(|pin| embedded_lab::desktop::esp_adc_capability(board, pin))
                })
                .map(|cap| {
                    let mut note = format!(" · ADC{} ch{}", cap.adc.unit, cap.adc.channel);
                    if let Some(warning) = cap.warning() {
                        note.push_str(&format!(" · {warning}"));
                    }
                    note
                })
                .unwrap_or_default()
        };
        let mut labels = vec![];
        if let Some(mask) = self.panel()["adc"]["mask"].as_u64() {
            for n in 0..16 {
                if mask & (1 << n) != 0 {
                    if let Some(pin) = self.panel()["adc"]["gpios"][n].as_u64() {
                        labels.push(format!("{} analogRead{}", name(pin), adc_note(pin)));
                    } else {
                        labels.push(format!("A{n} analogRead"));
                    }
                }
            }
        }
        for (id, v) in self.panel()["inputs"].as_object().into_iter().flatten() {
            let pin = v["pin"].as_u64().unwrap_or_default();
            let (mode, wiring) = input_mode(v);
            let mut label = format!("{id} {} {mode}", name(pin));
            if detailed {
                let suffix = if pin < 64
                    && board.is_some_and(|board| embedded_lab::desktop::input_only_gpio(board, pin as u8))
                {
                    ", input-only pin"
                } else {
                    ""
                };
                label.push_str(&format!(" ({wiring}{suffix})"));
            }
            label.push_str(&adc_note(pin));
            labels.push(label);
        }
        for (id, pin) in self.panel()["outputs"].as_object().into_iter().flatten() {
            let pin = pin.as_u64().unwrap_or_default();
            labels.push(format!("{id} {} OUTPUT{}", name(pin), adc_note(pin)));
        }
        for (id, pins) in self.panel()["devices"].as_object().into_iter().flatten() {
            for terminal in ["SIG", "TRIG", "ECHO", "CLK", "CS", "DIN", "SDA", "SCL"] {
                let mode = match terminal {
                    "ECHO" => "INPUT",
                    "SDA" | "SCL" => "I2C",
                    _ => "OUTPUT",
                };
                if let Some(pin) = pins[terminal].as_u64() {
                    labels.push(format!("{id} {terminal} {} {mode}", name(pin)));
                }
            }
        }
        let notes = self.model_notes();
        if !notes.is_empty() {
            labels.push(format!("Digital model · {}", notes.join(" · ")));
        }
        labels.join(" · ")
    }
    pub fn end_live(&mut self) {
        if let Some(camera) = self.live.editor {
            (self.zoom, self.pan) = camera;
            self.live = live::State::default();
        }
    }
    // Keep wire targets stationary. Move the note away from the pointer instead of resizing the board.
    fn context_note(&self, ui: &Ui, p: &Painter, bounds: Rect) {
        let hint = self.hint(ui.ctx());
        if hint.is_empty() {
            return;
        }
        let label = p.layout(hint, FontId::monospace(13.), INK, (bounds.width() - 24.).max(40.));
        let size = vec2(bounds.width(), label.size().y + 16.);
        let mut area = Rect::from_min_size(bounds.left_bottom() - vec2(0., size.y), size);
        if ui.input(|i| i.pointer.hover_pos().is_some_and(|pt| area.contains(pt))) {
            area = Rect::from_min_size(bounds.min, size);
        }
        p.rect_filled(area, 0., PANEL);
        p.galley(area.min + vec2(12., 8.), label, INK);
    }
    fn fit_scene(&mut self, bounds: Rect, limit: f32) {
        let scene = self.diagram.area(&self.routes);
        if scene.is_positive() {
            let margin = (bounds.height() * 0.1).clamp(10., 44.);
            let z = ((bounds.width() - margin).max(40.) / scene.width())
                .min((bounds.height() - margin).max(40.) / scene.height())
                .min(limit);
            self.zoom = z / view_fit(bounds);
            self.pan = (pos2(400., 205.) - scene.center()) * z;
        }
    }
    /// Whether all parts and wires are in sight.
    fn shows_whole(&self, bounds: Rect) -> bool {
        let z = (self.zoom * view_fit(bounds)).min(2.5);
        let view = paint::View { bounds, z, zero: bounds.center() + self.pan - vec2(400., 205.) * z };
        self.diagram.parts.is_empty() || bounds.contains_rect(view.rect(self.diagram.area(&self.routes)))
    }
    fn view(&mut self, ui: &Ui, bounds: Rect, res: &Response) -> paint::View {
        let fit = view_fit(bounds);
        if std::mem::take(&mut self.keep_whole) && self.live.editor.is_none() && !self.shows_whole(bounds) {
            self.zoom = 0.;
        }
        if self.zoom == 0. {
            self.fit_scene(bounds, 1.1);
        }
        let mut z = (self.zoom * fit).min(2.5);
        let center = pos2(400., 205.);
        if self.gesture.is_none()
            && self.live.drag.is_none()
            && (!res.ctx.is_using_pointer() || self.live.editor.is_none())
            && let Some(pos) = res.hover_pos()
        {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll != 0. {
                self.live.auto_fit = false;
                self.zoom = (self.zoom * 1.12_f32.powf(scroll.signum())).clamp(0.02, 2.5 / fit);
                let next = self.zoom * fit;
                self.pan += (pos - bounds.center() - self.pan) * (1. - next / z);
                z = next;
            }
        }
        if self.live.editor.is_none() && std::mem::take(&mut self.reveal) {
            let area = self
                .selected
                .iter()
                .filter_map(|id| self.diagram.parts.get(id))
                .fold(Rect::NOTHING, |r, p| r.union(p.body()));
            if area.is_positive()
                && !bounds.contains_rect(Rect::from_center_size(
                    bounds.center() + self.pan + (area.center() - center) * z,
                    area.size() * z,
                ))
            {
                self.pan = (center - area.center()) * z;
            }
        }
        if self.pin_accent.as_ref().is_some_and(|(_, until)| ui.input(|i| i.time >= *until)) {
            self.pin_accent = None;
        }
        if self.picker.is_none()
            && let Some((pin, previous)) = self.reveal_pin.take()
            && let Some((point, _)) = self.diagram.pins.get(&pin)
        {
            let projected = |r: Rect| {
                Rect::from_center_size(bounds.center() + self.pan + (r.center() - center) * z, r.size() * z)
            };
            let board = self.diagram.parts["uno"].bounds;
            // If the whole board was in view, keep it in view as it grows.
            // Preserve the surrounding drawing and leave room for the bottom hint.
            let mut area = bounds.shrink(8.);
            area.max.y -= 36.;
            if area.is_positive() && bounds.contains_rect(projected(previous)) {
                let scene = area.union(projected(board));
                let scale = (area.size() / scene.size()).min_elem();
                self.pan = area.center() - bounds.center() + (bounds.center() + self.pan - scene.center()) * scale;
                z *= scale;
                self.zoom = z / fit;
            } else {
                let screen = bounds.center() + self.pan + (*point - center) * z;
                let safe = bounds.shrink(50_f32.min(bounds.size().min_elem() / 4.));
                self.pan += safe.clamp(screen) - screen;
            }
            self.pin_accent = Some((pin, ui.input(|i| i.time) + 1.5));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(1500));
        }
        if let Some(at) = self.inspector.locate.take() {
            self.live.auto_fit = false;
            self.pan = (center - at) * z;
        }
        self.whole = self.shows_whole(bounds);
        paint::View { bounds, z, zero: bounds.center() + self.pan - center.to_vec2() * z }
    }
    /// How big the circuit is, without the board and the dots that join wires.
    pub fn extent(&self) -> String {
        let count = |n: usize, what| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        let parts = self.diagram.parts.iter().filter(|(id, part)| *id != "uno" && part.kind != "Junction");
        format!("{}   ·   {}", count(parts.count(), "part"), count(self.diagram.wires.len(), "wire"))
    }
    /// The pins that one signal reaches from some others. It passes resistors and fuses, but no supply.
    fn signal(&self, from: Vec<String>) -> BTreeSet<String> {
        let supply = |pin: &str| matches!(pin, "uno.GND" | "uno.5V" | "uno.3V3");
        let mut found = BTreeSet::new();
        let mut left = from;
        if !self.diagram.nets.is_empty() {
            while let Some(pin) = left.pop() {
                if found.contains(&pin) {
                    continue;
                }
                let Some(&idx) = self.diagram.pin_net.get(&pin) else {
                    found.insert(pin);
                    continue;
                };
                let net = &self.diagram.nets[idx];
                if net.iter().any(|p| supply(p)) {
                    continue;
                }
                for pin in net {
                    found.insert(pin.clone());
                    left.extend(self.passed(pin));
                }
            }
            return found;
        }
        let nets: Vec<Vec<&str>> = self.info["nets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|net| net.as_array().into_iter().flatten().filter_map(Value::as_str).collect())
            .collect();
        while let Some(pin) = left.pop() {
            let net = nets.iter().find(|net| net.contains(&pin.as_str()));
            if found.contains(&pin) || net.is_some_and(|net| net.iter().any(|pin| supply(pin))) {
                continue;
            }
            let Some(net) = net else {
                found.insert(pin);
                continue;
            };
            for pin in net {
                found.insert((*pin).to_owned());
                left.extend(self.passed(pin));
            }
        }
        found
    }

    /// The other end of the resistor or fuse with this pin.
    fn passed(&self, pin: &str) -> Option<String> {
        let (id, end) = pin.split_once('.')?;
        let kind = self
            .diagram
            .parts
            .get(id)
            .map(|part| part.kind.as_str())
            .filter(|k| !k.is_empty())
            .or_else(|| self.info["components"][id]["kind"].as_str());
        matches!(kind, Some("Resistor" | "Fuse")).then(|| format!("{id}.{}", if end == "1" { "2" } else { "1" }))
    }

    /// Shows another circuit in the same way.
    pub fn replace(&mut self, next: Self) {
        let last = std::mem::replace(self, Self { highlight: self.highlight, ..next });
        if last.marked() {
            self.marks = last.marks;
            self.follow(&last.info["graph"]);
        }
    }

    /// Whether the pointer holds a part, so that the circuit should not change below it.
    pub fn holds(&self, ctx: &Context) -> bool {
        let part =
            matches!(self.gesture, Some(Gesture::Move { .. })) || self.placement.as_ref().is_some_and(|p| p.drag);
        part && ctx.input(|i| i.pointer.any_down())
    }

    /// What the code points at, and everything it is wired to.
    fn called_signal(&self) -> BTreeSet<String> {
        if self.called.is_empty() {
            return BTreeSet::new();
        }
        let names = self.called.iter().map(|name| format!("uno.{name}"));
        self.signal(names.filter(|pin| self.diagram.pins.contains_key(pin)).collect())
    }

    #[cfg(test)]
    pub(crate) fn lit_parts(&self) -> Vec<&str> {
        self.diagram.parts.keys().map(String::as_str).filter(|id| self.trace.calls(id)).collect()
    }

    /// A board pin can have two names, such as A0 and D14.
    pub fn other_name(&self, pin: &str) -> Option<&str> {
        self.info["pin_aliases"][pin].as_str()
    }

    /// The board pins behind what is pointed at in the wiring, or else behind the selected parts.
    pub fn pointed(&self, selected: bool) -> BTreeSet<String> {
        let part =
            |id: &String| self.diagram.parts[id].pins.iter().map(|(pin, _)| pin.clone()).collect::<Vec<_>>();
        let over = self.over.map(|(at, zoom)| {
            let pin = self.diagram.hit(at).map(|pin| vec![pin]);
            let body = || self.diagram.body(at).map(|id| if id == "uno" { Vec::new() } else { part(&id) });
            let wire = || trace::wire_at(self, at, zoom).map(|pin| vec![pin.to_owned()]);
            pin.or_else(body).or_else(wire).unwrap_or_default()
        });
        let mut from = over.unwrap_or_default();
        if from.is_empty() && selected {
            from = self.selected.iter().filter(|id| *id != "uno").flat_map(part).collect();
        }
        self.signal(from).iter().filter_map(|pin| pin.strip_prefix("uno.").map(str::to_owned)).collect()
    }

    pub(crate) fn cancel(&mut self) {
        self.gesture = None;
        self.preview = None;
        self.placement = None;
        self.tidying = None;
        self.picker = None;
        self.arranger = None;
        self.pending = None;
        self.error.clear();
    }
    fn context_menu(&mut self, response: &Response, g: &mut Value) {
        crate::theme::context_menu(response, |ui| match &self.menu {
            Some(CanvasMenu::Pin(pin)) => {
                let pin = pin.clone();
                self.pin_menu(ui, g, &pin);
            }
            Some(CanvasMenu::Edit(at)) => {
                let at = *at;
                if self.diagram.body(at).is_some() {
                    self.part_menu(ui, g, at);
                } else {
                    self.empty_menu(ui, g, at);
                }
            }
            None => {}
        });
        if !response.context_menu_opened() {
            self.menu = None;
        }
    }
    fn pin_menu(&mut self, ui: &mut Ui, g: &mut Value, pin: &str) {
        use crate::shell::{item, separator};
        let supply = self.diagram.supplied.get(pin);
        let wired = self.diagram.wires.iter().flatten().any(|end| end == pin);
        let on_board = pin.strip_prefix("uno.");
        let label = match supply {
            Some(rail) if on_board == Some(rail) => format!("Disconnect all from {rail}"),
            Some(rail) => format!("Disconnect from {rail}"),
            None => "Remove wires".into(),
        };
        if item(ui, &label, "", wired || supply.is_some()) {
            self.disconnect(g, pin);
        }
        if let Some(name) = on_board.filter(|_| g["version"] == 2)
            && item(ui, "Hide pin", "", !wired)
        {
            self.set_pin_visible(g, name, false);
        }
        separator(ui);
        if item(ui, "Copy pin name", "", true) {
            ui.ctx().copy_text(on_board.map_or(pin, |label| printed(&self.info, label)).into());
        }
    }
    fn part_menu(&mut self, ui: &mut Ui, g: &mut Value, at: Pos2) {
        use crate::shell::{item, separator};
        if g["version"] == 2 && self.diagram.parts["uno"].body().contains(at) {
            if item(ui, "Add pin…", "", true) {
                self.picker = Some(board::Picker::new());
            }
            separator(ui);
        }
        let rotate = Shortcut::Rotate.label(ui.ctx());
        self.commands(
            ui,
            g,
            at,
            &[
                &[
                    ("Rotate", &rotate, Command::Rotate),
                    ("Duplicate", "", Command::Duplicate),
                    ("Remove wires", "", Command::Unwire),
                ],
                &[
                    ("Cut", "Ctrl+X", Command::Cut),
                    ("Copy", "Ctrl+C", Command::Copy),
                    ("Paste", "Ctrl+V", Command::Paste),
                ],
                &[("Delete", "Delete", Command::Delete)],
            ],
        );
    }
    fn empty_menu(&mut self, ui: &mut Ui, g: &mut Value, at: Pos2) {
        use crate::shell::item;
        if item(ui, "Add part…", "A", true) {
            self.find_part = true;
        }
        self.commands(
            ui,
            g,
            at,
            &[
                &[("Paste", "Ctrl+V", Command::Paste)],
                &[("Undo", "Ctrl+Z", Command::Undo), ("Redo", "Ctrl+Shift+Z", Command::Redo)],
                &[("Select all", "Ctrl+A", Command::SelectAll), ("Tidy up circuit", "", Command::Tidy)],
            ],
        );
        if item(ui, "Show whole circuit", "", true) {
            self.zoom = 0.;
        }
    }
    fn commands(&mut self, ui: &mut Ui, g: &mut Value, at: Pos2, groups: &[&[(&str, &str, Command)]]) {
        for (i, group) in groups.iter().enumerate() {
            if i > 0 {
                crate::shell::separator(ui);
            }
            for &(label, key, command) in *group {
                if crate::shell::item(ui, label, key, self.enabled(command)) {
                    match command {
                        Command::Paste => self.paste_at(g, Some(at)),
                        _ => self.execute(g, command),
                    }
                }
            }
        }
    }
    fn click(&mut self, g: &mut Value, pt: Pos2, double: bool, toggle: bool) {
        if !toggle && let Some(pin) = self.diagram.hit(pt) {
            self.error.clear();
            self.circuit.show_pin(&pin);
            if let Some(other) = self.pending.take() {
                self.connect(g, &other, &pin);
            } else {
                self.pending = Some(pin)
            }
            return;
        }
        let mut selection = if toggle { self.selected.clone() } else { Selection::new() };
        if let Some(id) = self.diagram.body(pt) {
            let part = &self.diagram.parts[&id];
            let value = part.value.contains(pt);
            let comp = &self.info["components"][&id];
            let prop = property(comp["kind"].as_str().unwrap_or_default());
            let grid = value::grid(Some(&comp["value"])).filter(|grid| double && value && grid.rows().is_none());
            if let Some(grid) = grid {
                self.arranger = Some(arrange::Arranger::new(&grid, self.free));
            } else if double && id != "uno" && (part.name.contains(pt) || value && prop.is_some()) {
                let text = if value { prop.map(|q| q.display(comp)).unwrap_or_default() } else { id.clone() };
                self.inline = Some(Inline { id: id.clone(), text, value, focus: true });
                selection.clear();
            }
            if !selection.insert(id.clone()) {
                selection.remove(&id);
            }
        }
        self.select(selection);
    }
    fn drag(&mut self, g: &mut Value, pt: Pos2, stop: bool) {
        match &self.gesture {
            Some(Gesture::Move { start, anchor, turns }) => {
                let offset = pt - *start;
                let delta = if offset.round() == Vec2::ZERO {
                    Vec2::ZERO
                } else {
                    snap(anchor.to_vec2() + offset, self.free) - anchor.to_vec2()
                };
                let motion = (delta, *turns);
                if self.preview.as_ref().is_none_or(|preview| preview.motion != motion) {
                    self.preview_drag(g, motion);
                }
                if stop {
                    self.drop_dragged(g);
                }
            }
            Some(Gesture::Box { start, base }) => {
                let area = Rect::from_two_pos(*start, pt);
                let mut ids = base.clone();
                ids.extend(
                    self.diagram.parts.iter().filter(|(_, p)| area.intersects(p.bounds)).map(|(id, _)| id.clone()),
                );
                self.select(ids)
            }
            _ => {}
        }
        if stop {
            self.gesture = None;
        }
    }
    /// Moves on with a part that follows the pointer, which is `over` this place in the drawing.
    fn placing(&mut self, ui: &Ui, g: &mut Value, response: &Response, over: Option<Vec2>, space: bool) {
        let Some(mut held) = self.placement.take() else { return };
        let over = over.map(|at| snap(at, self.free));
        let at = over.or(held.slot);
        self.aim(g, &mut held, at);
        if held.drag {
            if !ui.input(|i| i.pointer.primary_released()) {
                self.placement = Some(held);
            } else if let Some(at) = over {
                response.request_focus();
                self.place(g, &mut held, at);
            }
            return;
        }
        if response.secondary_clicked() {
            return;
        }
        if over.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        // Holding Enter down places only one.
        let mut enter = false;
        ui.input_mut(|i| {
            i.events.retain(|event| match event {
                Event::Key { key: Key::Enter, pressed: true, repeat, modifiers, .. } if modifiers.is_none() => {
                    enter |= !repeat;
                    false
                }
                _ => true,
            })
        });
        let at = if enter {
            over.filter(|at| held.last != Some(*at)).or(held.slot)
        } else {
            // The divider beside the code reaches over the wiring.
            let on = response.is_pointer_button_down_on();
            let pressed = !space && on && ui.input(|i| i.pointer.primary_pressed());
            over.filter(|at| pressed && held.last != Some(*at))
        };
        if let Some(at) = at {
            self.place(g, &mut held, at);
            if !self.error.is_empty() {
                // Another place may have room.
                self.placement = Some(held).filter(|held| matches!(held.aim, Some((_, None))));
                return;
            }
            // Where Enter placed a part may be out of sight.
            self.reveal = over != Some(at);
            held.last = Some(at);
            held.slot = Some(self.slot(&held.kind, held.value.as_ref()));
            let at = over.or(held.slot);
            self.aim(g, &mut held, at);
        }
        self.placement = Some(held);
    }
    /// Finds where a part that is held here lands.
    fn aim(&self, g: &Value, held: &mut Placement, at: Option<Vec2>) {
        let name = self.next_id(g, &held.kind);
        if held.part.as_ref().is_none_or(|(id, angle, _)| *id != name || *angle != held.angle) {
            held.aim = None;
            held.part = self.sample(&held.kind, held.value.as_ref(), held.angle, &name);
        }
        // Where the last one was placed, nothing happens.
        let Some(at) = at.filter(|at| held.last != Some(*at)) else {
            held.aim = None;
            return;
        };
        if held.aim.is_none_or(|(old, _)| old != at) {
            let last = held.aim.and_then(|(_, landing)| landing);
            let part = held.part.as_ref().map(|(_, _, part)| part);
            // Under the pointer, a place out of sight would be a surprise.
            let far = held.slot == Some(at);
            held.aim = Some((at, part.map_or(Some(at), |part| self.landing(part, at, last, far))));
        }
    }
    fn place(&mut self, g: &mut Value, held: &mut Placement, at: Vec2) {
        self.aim(g, held, Some(at));
        let Some((_, Some(at))) = held.aim else {
            self.error = apart::NO_ROOM.into();
            return;
        };
        self.edit(g, |canvas, next| canvas.add(next, &held.kind, held.value.clone(), at, held.angle));
        if let Some(value) = held.value.clone().filter(|_| self.error.is_empty()) {
            self.shelf.remember(&held.kind, value);
        }
    }
    fn shortcuts(&mut self, ui: &Ui, g: &mut Value) {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::R)) {
            if let Some(placement) = &mut self.placement {
                placement.angle = (placement.angle + 90) % 360;
            } else if let Some(Gesture::Move { turns, .. }) = &mut self.gesture {
                *turns = (*turns + 1) % 4;
            } else if self.gesture.is_none() {
                self.command = Some(Command::Rotate);
            }
        }
        if self.gesture.is_none() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::A)) {
            self.placement = None;
            self.find_part = true;
        }
        let held = self.placement.is_some();
        if self.gesture.is_none() && self.placement.as_ref().is_none_or(|placement| !placement.drag) {
            // egui-winit suppresses the V press when the system clipboard
            // is empty. Its release still arrives for the internal clipboard.
            let command = ui.input_mut(|i| {
                // Undo also matches with Shift, so Redo comes first.
                if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::CTRL, Key::Y)
                {
                    Some(Command::Redo)
                } else if i.consume_key(Modifiers::CTRL, Key::Z) {
                    Some(Command::Undo)
                } else if held {
                    None
                } else if i.consume_key(Modifiers::CTRL, Key::A) {
                    Some(Command::SelectAll)
                } else if i.consume_key(Modifiers::NONE, Key::Delete) {
                    Some(Command::Delete)
                } else {
                    let mut command = None;
                    for event in &i.events {
                        match event {
                            Event::Paste(_) => {
                                self.pasted = true;
                                command = Some(Command::Paste);
                            }
                            Event::Key { key: Key::V, pressed: false, modifiers, .. } => {
                                if !std::mem::take(&mut self.pasted) && modifiers.ctrl {
                                    command = Some(Command::Paste);
                                }
                            }
                            Event::Copy => command = Some(Command::Copy),
                            Event::Cut => command = Some(Command::Cut),
                            _ => {}
                        }
                    }
                    command
                }
            });
            if let Some(command) = command {
                self.execute(g, command)
            }
        }
    }
    pub fn draw(&mut self, ui: &mut Ui, g: &mut Value, sample: Sample, locked: bool, contacts: &mut Contacts) {
        let running = sample.ready;
        if running {
            self.live.switch_loads(&self.info, sample);
        }
        let locked = locked || running;
        let mut bounds = self.toolbar(ui, g, locked, sample, contacts);
        if !running && bounds.is_positive() {
            bounds = self.marks_bar(ui, bounds, locked);
        }
        if !bounds.is_positive() {
            return;
        }
        let response = ui.interact(bounds, ui.id().with("board"), Sense::click_and_drag());
        let canceled = ui.input(|i| i.key_pressed(Key::Escape) || i.events.contains(&Event::WindowFocused(false)));
        if !locked && !canceled {
            self.tidied(g);
        }
        let view = self.view(ui, bounds, &response);
        #[cfg(test)]
        {
            self.test_pins =
                self.diagram.pins.iter().map(|(name, (at, _))| (name.clone(), view.point(*at))).collect();
        }
        let pos = ui.input(|i| i.pointer.interact_pos());
        let pointer = pos.map(|pt| view.local(pt));
        let mods = ui.input(|i| i.modifiers);
        let toggle = mods.ctrl || mods.shift;
        let space = ui.input(|i| i.key_down(Key::Space));
        let editing = self.inline.is_some() || self.asks();
        if running {
            self.live_controls(ui, &response, &view, contacts);
        }
        let panning = locked
            && self.live.drag.is_none()
            && response.dragged()
            && (space || response.dragged_by(PointerButton::Middle));
        if panning {
            self.live.auto_fit = false;
            self.pan += response.drag_delta();
            ui.ctx().request_repaint();
        }
        if canceled {
            self.inspector.clear();
            self.live.selected = None;
        } else if response.clicked()
            && !space
            && (running || !toggle && !editing && !locked && self.pending.is_none())
            && let Some(pt) = pointer
        {
            self.inspect_at(pt, view.z, running);
        }
        // Keys that go into a text field must not turn or place a part.
        if ui.ctx().wants_keyboard_input()
            && !response.has_focus()
            && self.placement.as_ref().is_some_and(|placement| !placement.drag)
        {
            self.placement = None;
        }
        if locked || canceled {
            self.cancel();
            self.inline = None;
            self.command = None;
        }
        if !locked && !canceled && !editing {
            if self.placement.as_ref().is_some_and(|placement| placement.drag)
                && !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released())
            {
                self.placement = None;
            }
            if response.drag_started()
                && let Some(start) = ui.input(|i| i.pointer.press_origin()).map(|p| view.local(p))
            {
                self.pending = None;
                if response.dragged_by(PointerButton::Middle) || space {
                    self.gesture = Some(Gesture::Pan)
                } else if response.dragged_by(PointerButton::Primary) && self.placement.is_none() {
                    if let Some(id) = self.diagram.body(start) {
                        if !self.selected.contains(&id) {
                            let mut ids = if toggle { self.selected.clone() } else { Selection::new() };
                            ids.insert(id.clone());
                            self.select(ids);
                        }
                        self.gesture =
                            Some(Gesture::Move { start, anchor: self.diagram.parts[&id].mid, turns: 0 });
                    } else {
                        self.gesture = Some(Gesture::Box {
                            start,
                            base: if toggle { self.selected.clone() } else { Selection::new() },
                        });
                    }
                }
            }
            if !ui.ctx().wants_keyboard_input()
                || self.placement.is_some()
                || self.gesture.is_some()
                || response.has_focus()
            {
                self.shortcuts(ui, g);
            }
            if let Some(c) = self.command.take() {
                self.execute(g, c)
            }
            let over = pointer.filter(|_| response.contains_pointer()).map(Pos2::to_vec2);
            if matches!(self.gesture, Some(Gesture::Pan)) {
                self.pan += response.drag_delta();
                if response.drag_stopped() {
                    self.gesture = None;
                }
                ui.ctx().request_repaint();
            } else if self.placement.is_some() {
                self.placing(ui, g, &response, over, space);
            } else if let Some(pt) = pointer {
                if self.gesture.is_some() {
                    self.drag(g, pt, response.drag_stopped());
                } else if response.clicked() && !space && self.menu.is_none() {
                    self.click(g, pt, response.double_clicked(), toggle);
                } else if response.secondary_clicked() {
                    let from = self.pending.take();
                    let mark = || self.diagram.mark_at(pt).filter(|_| self.diagram.body(pt).is_none());
                    self.menu =
                        Some(if let Some(pin) = self.diagram.hit(pt).or_else(|| mark().map(str::to_owned)) {
                            CanvasMenu::Pin(pin)
                        } else {
                            if let Some(id) = self.diagram.body(pt)
                                && !self.selected.contains(&id)
                            {
                                self.select(Selection::from([id]));
                            }
                            if g["version"] == 2 && self.diagram.parts["uno"].body().contains(pt) {
                                self.pending = from;
                            }
                            CanvasMenu::Edit(pt)
                        });
                }
            }
        }
        if locked || canceled || editing || self.gesture.is_some() || self.placement.is_some() {
            self.menu = None;
        }
        if self.menu.is_some() {
            self.context_menu(&response, g);
        }
        let p = ui.painter().with_clip_rect(bounds.intersect(ui.clip_rect()));
        view.grid(&p);
        let routing = if let Some(preview) = &mut self.preview {
            preview.routes.advance(&preview.diagram)
        } else {
            self.routes.advance(&self.diagram)
        };
        if routing || self.tidying.is_some() {
            let missing = self.preview.is_none() && self.routes.missing();
            let note = if self.tidying.is_some() { "Tidying up…" } else { "Routing…" };
            view.routing(&p, (missing || self.tidying.is_some()).then_some(note));
        }
        if routing
            || panning
            || self.gesture.is_some()
            || self.pending.is_some()
            || self.inline.is_some()
            || self.asks()
            || self.placement.is_some()
            || self.preview.is_some()
            || self.live.drag.is_some()
        {
            self.trace.rest(ui.ctx());
        } else {
            let mut trace = std::mem::take(&mut self.trace);
            trace.update(ui.ctx(), self, response.hover_pos().map(|pt| view.local(pt)), view.z);
            self.trace = trace;
        }
        self.over = response.hover_pos().map(|pt| (view.local(pt), view.z));
        let still = self.gesture.is_none() && self.pending.is_none() && self.placement.is_none();
        self.pointed = self
            .over
            .filter(|(pt, _)| !locked && still && self.diagram.hit(*pt).is_none())
            .and_then(|(pt, _)| self.diagram.body(pt));
        self.glide(ui.ctx());
        let mut marks = self.marks.take();
        let overlay = marks.as_mut().filter(|_| !running).and_then(|marks| marks.show(ui, &p, view, self));
        let hovered = self.render(
            &p,
            view,
            pointer.filter(|_| !running && (response.contains_pointer() || self.gesture.is_some())),
            running.then_some(Live { sample, contacts, loads: &self.live.loads.active }),
            overlay,
        );
        self.marks = marks;
        if let Some(pin) = hovered.filter(|_| {
            !running
                && self.menu.is_none()
                && self.gesture.is_none()
                && self.placement.is_none()
                && self.pending.is_none()
                && self.inline.is_none()
        }) && let Some(lines) = gpio_details(&self.info, &pin, self.standalone_only).or_else(|| {
            let name = pin.strip_prefix("uno.")?;
            let alias = self.info["pin_aliases"][name].as_str();
            if let Some(alias) = alias {
                Some(vec![format!("{name} · also {alias}")])
            } else if view.z < 0.85 {
                Some(vec![name.to_owned()])
            } else {
                None
            }
        }) {
            let _ = Tooltip::always_open(
                ui.ctx().clone(),
                response.layer_id,
                ui.id().with(("gpio-tooltip", &pin)),
                PopupAnchor::Pointer,
            )
            .show(|ui| {
                ui.strong(&lines[0]);
                for line in &lines[1..] {
                    ui.label(line);
                }
            });
        }
        let shaded = paint::Dark::of(&p, self.trace.shade());
        self.pin_outline(&p, view);
        drop(shaded);
        if running {
            self.live_overlay(&p, view, sample, contacts);
        } else {
            self.context_note(ui, &p, bounds);
        }
        if self.inline.is_some() {
            self.edit_label(ui, g, view);
        }
        self.pin_dialog(ui.ctx(), g);
        self.arrange_dialog(ui.ctx(), g);
        if response.clicked() || response.drag_stopped() || response.secondary_clicked() {
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests;
