use crate::{Result, run::Contacts, symbol, theme::*};
use eframe::egui::*;
use embedded_lab::desktop::Sample;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const TEAL: Color32 = Color32::from_rgb(72, 212, 190);
mod analog;
mod board;
mod buzzer;
pub(crate) use buzzer::Buzzer;
mod geometry;
mod library;
mod live;
pub(crate) use live::PinPrefs;
mod paint;
mod review;
mod trace;
pub use review::Review;
mod value;
use geometry::{Diagram, Routes};
use value::property;

const GOLD: Color32 = rgb(0xf2cc93);
type Selection = BTreeSet<String>;
#[derive(Clone, Copy)]
pub enum Command {
    Undo,
    Rotate,
    Copy,
    Cut,
    Paste,
    Delete,
    SelectAll,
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
struct Clipboard {
    parts: BTreeMap<String, CopiedPart>,
    wires: Vec<[String; 2]>,
}
struct CopiedPart {
    kind: String,
    origin: Vec2,
    mid: Vec2,
    body: Rect,
    label: Value,
    property: Value,
    rotation: Value,
}
#[derive(Default)]
pub struct Canvas {
    info: Value,
    analog: analog::Panel,
    live: live::State,
    inspector: live::Inspector,
    pub show_inspector: bool,
    pub inspector_visible: bool,
    pub diff_available: bool,
    pub show_diff: bool,
    colors: paint::WireColors,
    trace: trace::Trace,
    menu: Option<CanvasMenu>,
    picker: Option<board::Picker>,
    diagram: Diagram,
    routes: Routes,
    preview: Option<((Vec2, u64), Diagram, Routes)>,
    pub free: bool,
    pub changed: bool,
    zoom: f32,
    pan: Vec2,
    selected: Selection,
    pending: Option<String>,
    undo: VecDeque<Value>,
    gesture: Option<Gesture>,
    inline: Option<Inline>,
    field: Option<String>,
    error: String,
    library: usize,
    placement: Option<(String, u64)>,
    copy: Option<Clipboard>,
    reveal: bool,
    reveal_pin: Option<(String, Rect)>,
    pin_accent: Option<(String, f64)>,
    pub command: Option<Command>,
    pasted: bool,
    pub show_library: bool,
    pub standalone_only: bool,
    #[cfg(test)]
    pub(crate) test_pins: BTreeMap<String, Pos2>,
}
fn view_fit(bounds: Rect) -> f32 {
    (bounds.width() / 800.).min(bounds.height() / 410.).clamp(0.01, 2.5)
}
fn digital_prefix(info: &Value) -> &'static str {
    if info["graph"]["parts"]["uno"].as_str().is_some_and(|k| k.starts_with("ESP ")) { "GPIO" } else { "D" }
}

fn gpio_details(info: &Value, pin: &str, standalone_only: bool) -> Option<Vec<String>> {
    let board = embedded_lab::desktop::wiring_board(info["graph"]["parts"]["uno"].as_str()?)?;
    let n = pin.strip_prefix("uno.GPIO")?.parse::<u8>().ok()?;
    let direction = embedded_lab::desktop::esp_gpio_direction(board, n)?;
    let mut lines = vec![
        format!("GPIO{n}"),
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
        lines.push("Standalone analog analysis available".into());
    } else {
        lines.push("No ADC channel".into());
    }
    Some(lines)
}
fn input_mode(v: &Value) -> (&'static str, &'static str) {
    let external = v["pull"] == true;
    let active_high = v["active_high"] == true;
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
fn snap(p: Vec2, free: bool) -> Vec2 {
    if free { p.round() } else { (p / 20.).round() * 20. }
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
    for field in ["parts", "layout", "properties", "rotations"] {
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
fn next_id(g: &Value, kind: &str) -> String {
    let prefix = match kind {
        "Resistor" => "R",
        "Potentiometer" => "RV",
        "LED" | "Diode" => "D",
        "Capacitor" => "C",
        "Inductor" => "L",
        "Pushbutton" | "Switch" => "SW",
        "Battery" => "BT",
        "Photoresistor" => "PR",
        "Fuse" => "F",
        "Buzzer" => "BZ",
        "Ground" => "GND",
        _ => "J",
    };
    (1..=512).map(|i| format!("{prefix}{i}")).find(|k| g["parts"][k].is_null()).unwrap_or_default()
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
    /// Finishes time-sliced routing so tests do not depend on frame timing under load.
    #[cfg(test)]
    pub fn settle_routes(&mut self) {
        while self.routes.advance(&self.diagram) {}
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
    pub fn buzzer_active(&self, sample: Sample, analog_visible: bool) -> bool {
        if sample.ready {
            return self.panel()["outputs"].as_object().into_iter().flatten().any(|(id, pin)| {
                self.info["components"][id]["kind"] == "Buzzer"
                    && pin.as_u64().is_some_and(|n| driven_high(sample, n))
            });
        }
        analog_visible
            && self.analog.open
            && self.info["components"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(id, c)| c["kind"] == "Buzzer" && self.analog.active(id, "Buzzer"))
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
        if changed {
            self.analog.reset();
        }
        if record && changed {
            if self.undo.len() >= 64 {
                self.undo.pop_front();
            }
            self.undo.push_back(previous);
        }
        let diagram = Diagram::new(g, &info);
        if let Some((_, d, r)) = self.preview.take()
            && d.parts == diagram.parts
            && d.wires == diagram.wires
        {
            self.routes = r;
        } else if !self.routes.unchanged(&self.diagram, &diagram) {
            self.routes = Routes::new(&diagram);
        }
        self.trace = trace::Trace::default();
        self.pin_accent = None;
        self.reveal_pin = None;
        self.menu = None;
        self.diagram = diagram;
        self.colors = self.colors.updated(&info);
        self.inspector.refresh(&info);
        self.info = info;
        self.selected.retain(|id| g["parts"].get(id).is_some());
        self.field = None;
        self.inline = None;
        self.pending = None;
        self.gesture = None;
        self.error.clear();
        Ok(())
    }
    fn commit(&mut self, g: &mut Value, next: Value) {
        if *g != next
            && let Err(e) = self.apply(g, &next, true)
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
            self.show_library = !self.selected.is_empty();
        }
        self.error.clear();
        self.pending = None;
    }
    fn add(&mut self, g: &mut Value, kind: &str, at: Vec2, angle: u64) {
        let id = next_id(g, kind);
        g["version"] = json!(2);
        g["parts"][&id] = json!(kind);
        g["layout"][&id] = position(snap(at, self.free) - symbol::offset(kind));
        match kind {
            "Capacitor" => g["properties"][&id] = json!({"picofarads":100000}),
            "Inductor" => g["properties"][&id] = json!({"nanohenries":10000}),
            "Potentiometer" => g["properties"][&id] = json!({"ohms":10000}),
            _ => (),
        }
        if angle != 0 && kind != "Junction" {
            g["rotations"][&id] = json!(angle);
        }
        self.select(Selection::from([id]));
    }
    fn slot(&self, kind: &str) -> Vec2 {
        let mut center = Vec2::ZERO;
        let offset = symbol::offset(kind);
        for i in 0..144 {
            center = snap(
                vec2((300 + i % 2 * 240 + i / 6 % 4 * 480) as f32, (24 + i % 6 / 2 * 112 + i / 24 * 336) as f32)
                    + offset,
                self.free,
            );
            let slot = Rect::from_min_size((center - offset).to_pos2(), vec2(146., 78.)).expand2(vec2(32., 28.));
            if self.diagram.parts.values().all(|p| !p.body().intersects(slot)) {
                break;
            }
        }
        center
    }
    fn paste(&mut self, g: &mut Value, at: Option<Pos2>) {
        let Some(copy) = &self.copy else { return };
        let Some(first) = copy.parts.values().next() else { return };
        let anchor = first.mid;
        let align = snap(at.map_or(anchor, |p| p.to_vec2()), self.free) - anchor;
        let free = |delta: Vec2| {
            copy.parts.values().all(|part| {
                let at = part.origin + delta;
                let area = part.body.translate(delta);
                at.abs().max_elem() <= 4096.
                    && self.diagram.parts.values().all(|p| !p.body().expand(12.).intersects(area))
            })
        };
        let step = if self.free { 24 } else { 20 };
        let shift = std::iter::once(align)
            .chain((step..=288).step_by(step).flat_map(|i| {
                [(0, 1), (1, 0), (0, -1), (-1, 0), (1, 1), (-1, 1), (1, -1), (-1, -1)]
                    .map(|(x, y)| align + vec2(x as f32, y as f32) * i as f32)
            }))
            .find(|&v| free(v))
            .unwrap_or_else(|| snap(anchor + vec2(36., 60.), self.free) - anchor);
        let mut names = BTreeMap::new();
        g["version"] = json!(2);
        for (id, part) in &copy.parts {
            let name = next_id(g, &part.kind);
            g["parts"][&name] = part.label.clone();
            for (key, value) in [("properties", &part.property), ("rotations", &part.rotation)] {
                if !value.is_null() {
                    g[key][&name] = value.clone();
                }
            }
            g["layout"][&name] = position(part.origin + shift);
            names.insert(id.as_str(), name);
        }
        for pair in &copy.wires {
            let map = |s: &str| {
                let (id, pin) = s.split_once('.')?;
                Some(format!("{}.{pin}", names.get(id)?))
            };
            if let (Some(a), Some(b)) = (map(&pair[0]), map(&pair[1])) {
                wire(g, &a, &b)
            }
        }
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
            Command::Copy | Command::Cut | Command::Delete => self.selected.iter().any(|id| id != "uno"),
            Command::Rotate => self.selected.iter().any(|id| self.info["components"][id]["kind"] != "Junction"),
            Command::Paste => self.copy.is_some(),
            Command::SelectAll => true,
        }
    }
    fn execute(&mut self, g: &mut Value, c: Command) {
        if !self.enabled(c) {
            return;
        }
        if matches!(c, Command::Copy | Command::Cut) {
            let mut parts = BTreeMap::new();
            for id in self.selected.iter().filter(|id| *id != "uno") {
                let part = &self.diagram.parts[id];
                parts.insert(
                    id.clone(),
                    CopiedPart {
                        kind: self.info["components"][id]["kind"].as_str().unwrap_or_default().into(),
                        origin: origin(g, id),
                        mid: part.mid.to_vec2(),
                        body: part.body(),
                        label: g["parts"][id].clone(),
                        property: g["properties"][id].clone(),
                        rotation: g["rotations"][id].clone(),
                    },
                );
            }
            let internal = |pin: &String| pin.split_once('.').is_some_and(|(id, _)| parts.contains_key(id));
            let wires = self.diagram.wires.iter().filter(|w| w.iter().all(internal)).cloned().collect();
            self.copy = Some(Clipboard { parts, wires });
        }
        match c {
            Command::Copy => (),
            Command::SelectAll => self.select(self.diagram.parts.keys().cloned().collect()),
            Command::Undo => {
                if let Some(old) = self.undo.pop_back()
                    && let Err(e) = self.apply(g, &old, false)
                {
                    self.undo.push_back(old);
                    self.error = e.to_string();
                }
            }
            Command::Rotate => self.edit(g, |canvas, next| canvas.turn(next, 1)),
            Command::Paste => self.edit(g, |canvas, next| canvas.paste(next, None)),
            Command::Cut | Command::Delete => self.edit(g, |canvas, next| {
                next["version"] = json!(2);
                for id in canvas.selected.iter().filter(|id| *id != "uno") {
                    remove(next, id, None)
                }
            }),
        }
    }
    fn edit(&mut self, g: &mut Value, change: impl FnOnce(&mut Self, &mut Value)) {
        let mut next = g.clone();
        change(self, &mut next);
        self.commit(g, next);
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
    }
    fn rename(&mut self, g: &mut Value, id: &str, name: &str) {
        if name == id {
            return;
        }
        if name.is_empty()
            || name.len() > embedded_lab::desktop::MAX_PART_ID
            || !name.bytes().all(|b| b.is_ascii_alphanumeric())
            || g["parts"].get(name).is_some()
            || id == "uno"
        {
            self.error = format!(
                "Use a unique name with 1–{} ASCII letters or digits.",
                embedded_lab::desktop::MAX_PART_ID
            );
            return;
        }
        self.edit(g, |_, next| {
            next["version"] = json!(2);
            remove(next, id, Some(name));
        });
        if g["parts"].get(name).is_some() {
            self.select(Selection::from([name.into()]));
        }
    }
}

impl Canvas {
    fn hint(&self) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        if self.inline.is_some() {
            return "Enter to apply · Esc to cancel".into();
        }
        if let Some(pin) = &self.pending {
            let mut message = format!("From {pin}   ·   Choose another pin");
            let neighbors: Vec<_> = self
                .diagram
                .wires
                .iter()
                .filter(|w| w.contains(pin))
                .take(5)
                .map(|w| w[usize::from(&w[0] == pin)].as_str())
                .collect();
            if !neighbors.is_empty() {
                message += &format!("   ·   Wired to {}", neighbors[..neighbors.len().min(4)].join(", "));
                if neighbors.len() > 4 {
                    message += " …"
                }
            }
            return message;
        }
        if self.analog.open {
            return "Analog · select a voltage or current to plot it. Editing the circuit closes the analysis."
                .into();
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
        if digital_prefix(&self.info) == "GPIO" {
            notes.push("ESP registers only · no pin routing");
        }
        for (kind, note) in [
            ("Potentiometer", "Click the potentiometer to switch HIGH or LOW."),
            ("Photoresistor", "Click the light sensor to switch between dark and light."),
            ("Capacitor", "Capacitors act as open circuits."),
            ("Inductor", "Inductors act as short circuits."),
            ("Fuse", "Fuses stay intact."),
            ("Battery", "Batteries act as ideal supplies."),
            ("Buzzer", "Buzzer sounds when HIGH."),
            ("Diode", "Diodes indicate drive only."),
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
        let prefix = digital_prefix(&self.info);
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
                        labels.push(format!("GPIO{pin} analogRead{}", adc_note(pin)));
                    } else {
                        labels.push(format!("A{n} analogRead"));
                    }
                }
            }
        }
        for (id, v) in self.panel()["inputs"].as_object().into_iter().flatten() {
            let pin = v["pin"].as_u64().unwrap_or_default();
            let (mode, wiring) = input_mode(v);
            let mut label = format!("{id} {prefix}{pin} {mode}");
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
            labels.push(format!("{id} {prefix}{pin} OUTPUT{}", adc_note(pin)));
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
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        g: &mut Value,
        locked: bool,
        sample: Sample,
        contacts: &mut Contacts,
    ) -> Rect {
        if sample.ready {
            return self.live_toolbar(ui, contacts);
        }
        self.end_live();
        let r = ui.max_rect();
        let mut bar =
            pane(ui, Rect::from_min_size(r.min + vec2(8., 5.), vec2(r.width() - 16., 34.)), "wiring-actions");
        bar.spacing_mut().item_spacing.x = 5.;
        bar.spacing_mut().button_padding.x = 6.;
        ScrollArea::horizontal().id_salt("circuit-tools").show(&mut bar, |ui| {
            ui.horizontal(|ui| {
                for (name, command) in [("Undo", Command::Undo), ("Rotate", Command::Rotate)] {
                    if ui.add_enabled(!locked && self.enabled(command), Button::new(name)).clicked() {
                        self.command = Some(command);
                    }
                }
                if ui.add(Button::new("Reset view")).clicked() {
                    self.zoom = 0.;
                }
                if !locked
                    && !self.standalone_only
                    && let Some(pin) = self
                        .pending
                        .as_deref()
                        .and_then(|p| p.strip_prefix("uno.GPIO"))
                        .and_then(|n| n.parse::<u8>().ok())
                    && let Some(board) = g["parts"]["uno"].as_str().and_then(embedded_lab::desktop::wiring_board)
                    && let Some(cap) = embedded_lab::desktop::esp_adc_capability(board, pin)
                    && cap.warning().is_none()
                {
                    let enabled = g["esp_adc"].as_array().is_some_and(|pins| pins.contains(&json!(pin)));
                    let action = if enabled { "Use digital" } else { "Use ADC" };
                    if ui.button(format!("{action} · GPIO{pin}")).clicked() {
                        self.edit(g, |_, next| {
                            let mut pins = next["esp_adc"].as_array().cloned().unwrap_or_default();
                            if enabled {
                                pins.retain(|p| *p != pin);
                            } else {
                                pins.push(json!(pin));
                            }
                            next["esp_adc"] = json!(pins);
                        });
                    }
                }
                if self.info["graph"]["version"] == 2
                    && ui
                        .add_enabled(!locked, Button::selectable(self.analog.open, "Analog"))
                        .on_hover_text("DC and transient analysis · no firmware or hardware")
                        .clicked()
                    && self.finish_fields(g)
                {
                    self.analog.open = !self.analog.open;
                }
                if ui.add_enabled(!locked, Button::selectable(self.free, "Free placement")).clicked() {
                    self.free = !self.free;
                }
                if self.diff_available
                    && ui.button("Circuit diff").on_hover_text("View the last applied wiring changes").clicked()
                {
                    self.show_diff = true;
                }
                if ui.add_enabled(!locked, Button::new("Clear wires")).clicked() {
                    self.edit(g, |_, next| next["wires"] = json!([]));
                }
            })
        });
        Rect::from_min_max(r.min + vec2(0., 40.), r.max)
    }
    // Keep wire targets stationary. Move the note away from the pointer instead of resizing the board.
    fn context_note(&self, ui: &Ui, p: &Painter, bounds: Rect) {
        let hint = self.hint();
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
        let parts = self.diagram.parts.values().fold(Rect::NOTHING, |r, p| r.union(p.body()));
        let scene = self.routes.paths.iter().flatten().fold(parts, |r, &pt| r.union(Rect::from_pos(pt)));
        if scene.is_positive() {
            let margin = (bounds.height() * 0.1).clamp(10., 44.);
            let z = ((bounds.width() - margin).max(40.) / scene.width())
                .min((bounds.height() - margin).max(40.) / scene.height())
                .min(limit);
            self.zoom = z / view_fit(bounds);
            self.pan = (pos2(400., 205.) - scene.center()) * z;
        }
    }
    fn view(&mut self, ui: &Ui, bounds: Rect, res: &Response) -> paint::View {
        let fit = view_fit(bounds);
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
        paint::View { bounds, z, zero: bounds.center() + self.pan - center.to_vec2() * z }
    }
    pub(crate) fn cancel(&mut self) {
        self.gesture = None;
        self.preview = None;
        self.placement = None;
        self.picker = None;
        self.pending = None;
        self.error.clear();
    }
    fn context_menu(&mut self, response: &Response, g: &mut Value) {
        use crate::chrome::{item, separator};
        response.context_menu(|ui| {
            ui.set_width(190.);
            if let Some(CanvasMenu::Pin(pin)) = &self.menu {
                let wired = self.diagram.wires.iter().any(|pair| pair.contains(pin));
                if g["version"] == 2
                    && let Some(name) = pin.strip_prefix("uno.")
                {
                    let name = name.to_owned();
                    if item(ui, "Hide pin", "", !wired, 0.) {
                        self.set_pin_visible(g, &name, false);
                        return;
                    }
                    separator(ui);
                }
                if item(ui, "Remove wires", "", wired, 0.) {
                    let pin = pin.clone();
                    self.edit(g, |_, next| {
                        if let Some(wires) = next["wires"].as_array_mut() {
                            wires.retain(|w| w[0] != pin && w[1] != pin);
                        }
                    });
                }
                return;
            }
            let Some(CanvasMenu::Edit(at)) = self.menu else { return };
            if g["version"] == 2 && self.diagram.parts["uno"].body().contains(at) {
                if item(ui, "Add pin…", "", true, 0.) {
                    self.picker = Some(board::Picker::new());
                    return;
                }
                separator(ui);
            }
            for (label, key, command) in [
                ("Cut", "Ctrl+X", Command::Cut),
                ("Copy", "Ctrl+C", Command::Copy),
                ("Paste", "Ctrl+V", Command::Paste),
                ("Rotate", "R", Command::Rotate),
                ("Delete", "Delete", Command::Delete),
                ("Undo", "Ctrl+Z", Command::Undo),
                ("Select all", "Ctrl+A", Command::SelectAll),
            ] {
                if self.selected.is_empty()
                    && !matches!(command, Command::Paste | Command::Undo | Command::SelectAll)
                {
                    continue;
                }
                if matches!(command, Command::Rotate | Command::Undo) {
                    separator(ui);
                }
                if item(ui, label, key, self.enabled(command), 116.) {
                    if matches!(command, Command::Paste) {
                        self.edit(g, |canvas, next| canvas.paste(next, Some(at)));
                    } else {
                        self.execute(g, command);
                    }
                    break;
                }
            }
        });
        if !response.context_menu_opened() {
            self.menu = None;
        }
    }
    fn click(&mut self, g: &mut Value, pt: Pos2, double: bool, toggle: bool) {
        if !toggle && let Some(pin) = self.diagram.hit(pt) {
            self.error.clear();
            if let Some(other) = self.pending.take() {
                self.edit(g, |_, next| wire(next, &other, &pin));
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
            if double && id != "uno" && (part.name.contains(pt) || value && prop.is_some()) {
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
                if !stop && self.preview.as_ref().is_some_and(|p| p.0 == motion) {
                    return;
                }
                let mut next = g.clone();
                for id in &self.selected {
                    next["layout"][id] = position(origin(g, id) + delta);
                }
                if *turns != 0 {
                    self.turn(&mut next, *turns);
                }
                if stop {
                    self.commit(g, next);
                    self.preview = None;
                } else {
                    let d = Diagram::new(&next, &self.info);

                    let old = self.preview.as_ref().map_or(&self.routes, |(_, _, routes)| routes);
                    let routes = if *turns == 0 && self.selected.len() == d.parts.len() {
                        self.routes.moved(&d, Some(delta))
                    } else {
                        old.moved(&d, None)
                    };
                    self.preview = Some((motion, d, routes));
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
    fn shortcuts(&mut self, ui: &Ui, g: &mut Value) {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::R)) {
            if let Some((_, a)) = &mut self.placement {
                *a = (*a + 90) % 360;
            } else if let Some(Gesture::Move { turns, .. }) = &mut self.gesture {
                *turns = (*turns + 1) % 4;
            } else if self.gesture.is_none() {
                self.command = Some(Command::Rotate);
            }
        }
        if self.gesture.is_none() && self.placement.is_none() {
            // egui-winit suppresses the V press when the system clipboard
            // is empty. Its release still arrives for the internal clipboard.
            let command = ui.input_mut(|i| {
                if i.consume_key(Modifiers::CTRL, Key::Z) {
                    Some(Command::Undo)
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
        let locked = locked || running;
        let bounds = self.toolbar(ui, g, locked, sample, contacts);
        if locked {
            self.analog.open = false;
        } else {
            self.analog.show(ui, &self.info);
        }
        if !bounds.is_positive() {
            return;
        }
        let response = ui.interact(bounds, ui.id().with("board"), Sense::click_and_drag());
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
        let canceled = ui.input(|i| i.key_pressed(Key::Escape) || i.events.contains(&Event::WindowFocused(false)));
        let editing = self.inline.is_some() || self.picker.is_some();
        if running {
            self.live_controls(ui, &response, &view, contacts);
        }
        if locked
            && self.live.drag.is_none()
            && response.dragged()
            && (space || response.dragged_by(PointerButton::Middle))
        {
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
        if locked || canceled {
            self.cancel();
            self.inline = None;
            self.command = None;
        }
        if !locked && !canceled && !editing {
            if self.placement.is_some() && !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released())
            {
                self.placement = None;
            }
            if response.drag_started()
                && let Some(start) = ui.input(|i| i.pointer.press_origin()).map(|p| view.local(p))
            {
                self.pending = None;
                if response.dragged_by(PointerButton::Middle) || space {
                    self.gesture = Some(Gesture::Pan)
                } else if response.dragged_by(PointerButton::Primary) {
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
            if self.placement.is_some() && ui.input(|i| i.pointer.primary_released()) {
                if let Some((kind, angle)) = self.placement.take()
                    && response.contains_pointer()
                    && let Some(at) = pointer
                {
                    response.request_focus();
                    self.edit(g, |canvas, next| canvas.add(next, &kind, at.to_vec2(), angle));
                }
            } else if let Some(pt) = pointer {
                if matches!(self.gesture, Some(Gesture::Pan)) {
                    self.pan += response.drag_delta();
                    if response.drag_stopped() {
                        self.gesture = None;
                    }
                    ui.ctx().request_repaint();
                } else if self.gesture.is_some() {
                    self.drag(g, pt, response.drag_stopped());
                } else if response.clicked() && !space && self.menu.is_none() {
                    self.click(g, pt, response.double_clicked(), toggle);
                } else if response.secondary_clicked() {
                    let from = self.pending.take();
                    self.menu = Some(if let Some(pin) = self.diagram.hit(pt) {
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
        let routing = if let Some((_, d, r)) = &mut self.preview {
            r.advance(d)
        } else {
            self.routes.advance(&self.diagram)
        };
        if routing {
            view.routing(&p);
        }
        if routing
            || self.gesture.is_some()
            || self.pending.is_some()
            || self.inline.is_some()
            || self.placement.is_some()
            || self.preview.is_some()
            || self.live.drag.is_some()
        {
            self.trace = trace::Trace::default();
        } else {
            let mut trace = std::mem::take(&mut self.trace);
            trace.update(ui.ctx(), self, response.hover_pos().map(|pt| view.local(pt)), view.z);
            self.trace = trace;
        }
        let hovered = self.render(
            &p,
            view,
            pointer.filter(|_| !running && (response.contains_pointer() || self.gesture.is_some())),
            running.then_some((sample, &*contacts)),
            None,
        );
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
        self.pin_outline(&p, view);
        if running {
            self.live_overlay(&p, view, sample, contacts);
        } else {
            self.context_note(ui, &p, bounds);
        }
        if self.inline.is_some() {
            self.edit_label(ui, g, view);
        }
        self.pin_dialog(ui.ctx(), g);
        if response.clicked() || response.drag_stopped() || response.secondary_clicked() {
            ui.ctx().request_repaint();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_mode_hint_follows_button_rail() {
        let mut graph = json!({"version":2,"parts":{"uno":"ESP esp32","b":"Pushbutton"},
            "layout":{"uno":[0,0],"b":[200,0]},
            "wires":[["b.A","uno.GPIO5"],["b.B","uno.3V3"]]});
        let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
        assert!(hint.contains("b GPIO5 INPUT_PULLDOWN"));
        assert!(hint.contains("internal pull-down, active-high"));
        graph["wires"][1][1] = json!("uno.GND");
        let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
        assert!(hint.contains("b GPIO5 INPUT_PULLUP"));
        assert!(hint.contains("internal pull-up, active-low"));
    }

    #[test]
    fn gpio_hints_explain_pulls_polarity_and_input_only_pins() {
        let mut graph = json!({
            "version":2,
            "parts":{"uno":"ESP esp32","b":"Pushbutton","pull":"Resistor","r":"Resistor","led":"LED"},
            "layout":{"uno":[0,0],"b":[200,0],"pull":[200,80],"r":[200,160],"led":[200,240]},
            "properties":{"pull":{"ohms":10000},"r":{"ohms":330},"led":{"color":"red"}},
            "wires":[
                ["b.A","uno.GPIO34"],["b.B","uno.GND"],["pull.1","b.A"],["pull.2","uno.3V3"],
                ["uno.GPIO13","r.1"],["r.2","led.A"],["led.K","uno.GND"]
            ]
        });
        let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
        assert!(hint.contains("b GPIO34 INPUT (external pull-up, active-low, input-only pin)"), "{hint}");
        let s2 = json!({
            "version":2, "parts":{"uno":"ESP esp32s2","b":"Pushbutton"},
            "layout":{"uno":[0,0],"b":[200,0]},
            "wires":[["b.A","uno.GPIO46"],["b.B","uno.3V3"]]
        });
        let canvas = Canvas::load(&s2).unwrap();
        assert!(canvas.pin_plan().contains("b GPIO46 INPUT_PULLDOWN"));
        assert!(
            canvas
                .format_pin_plan(true)
                .contains("b GPIO46 INPUT_PULLDOWN (internal pull-down, active-high, input-only pin)")
        );

        graph["parts"]["uno"] = json!("Uno Rev3");
        graph["wires"] = json!([
            ["b.A", "uno.D2"],
            ["b.B", "uno.5V"],
            ["pull.1", "b.A"],
            ["pull.2", "uno.GND"],
            ["uno.D13", "r.1"],
            ["r.2", "led.A"],
            ["led.K", "uno.GND"]
        ]);
        let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
        assert!(hint.contains("b D2 INPUT (external pull-down, active-high)"), "{hint}");

        graph["wires"] = json!([
            ["b.A", "uno.D2"],
            ["b.B", "uno.GND"],
            ["uno.D13", "r.1"],
            ["r.2", "led.A"],
            ["led.K", "uno.GND"]
        ]);
        graph["layout"].as_object_mut().unwrap().remove("pull");
        graph["parts"].as_object_mut().unwrap().remove("pull");
        graph["properties"].as_object_mut().unwrap().remove("pull");
        let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
        assert!(hint.contains("b D2 INPUT_PULLUP (internal pull-up, active-low)"), "{hint}");

        let invalid = json!({
            "version":2,
            "parts":{"uno":"ESP esp32","r":"Resistor","led":"LED"},
            "layout":{"uno":[0,0],"r":[200,0],"led":[200,80]},
            "properties":{"r":{"ohms":330},"led":{"color":"red"}},
            "wires":[["uno.GPIO34","r.1"],["r.2","led.A"],["led.K","uno.GND"]]
        });
        let hint = Canvas::load(&invalid).unwrap().hint();
        assert!(hint.contains("ESP32 Dev Module (esp32)") && hint.contains("GPIO34 is input only"), "{hint}");
        assert!(hint.contains("Fix") && hint.contains("output-capable"), "{hint}");
    }
    #[test]
    fn esp_adc_hints_show_unit_and_channel_only_for_mapped_gpio() {
        for (board, pin, expected) in [
            ("esp32", 32, Some("ADC1 ch4")),
            ("esp32cam", 4, Some("ADC2 ch0")),
            ("esp32s2", 20, Some("ADC2 ch9")),
            ("esp32s2", 46, None),
            ("esp32s3", 10, Some("ADC1 ch9")),
            ("esp32c3", 5, Some("ADC2 ch0")),
            ("esp32c3", 6, None),
            ("esp32c6", 6, Some("ADC1 ch6")),
            ("esp32", 23, None),
        ] {
            let graph = json!({
                "version":2,
                "parts":{"uno":format!("ESP {board}"),"b":"Pushbutton","pull":"Resistor"},
                "layout":{"uno":[0,0],"b":[200,0],"pull":[200,80]},
                "properties":{"pull":{"ohms":10000}},
                "wires":[
                    ["b.A",format!("uno.GPIO{pin}")],["b.B","uno.GND"],
                    ["pull.1",format!("uno.GPIO{pin}")],["pull.2","uno.3V3"]
                ]
            });
            let canvas = Canvas::load(&graph).unwrap();
            assert_eq!(canvas.info["ready"], true, "{board} GPIO{pin}: {}", canvas.info["issue"]);
            let hint = canvas.pin_plan();
            let hover = canvas.format_pin_plan(true);
            assert!(hint.contains(&format!("b GPIO{pin} INPUT")), "{board}: {hint}");
            assert!(
                hover.contains(&format!("b GPIO{pin} INPUT (external pull-up, active-low")),
                "{board}: {hover}"
            );
            if let Some(adc) = expected {
                assert!(hint.contains(&format!(" · {adc}")), "{board}: {hint}");
                assert!(hover.contains(&format!(") · {adc}")), "{board}: {hover}");
            } else {
                assert!(!hint.contains("ADC") && !hover.contains("ADC"), "{board}: {hint} / {hover}");
            }
        }
    }

    #[test]
    fn sensor_and_buzzer_show_digital_states() {
        let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","s":"Photoresistor","b":"Buzzer","g":"Ground"},
            "layout":{"uno":[0,0],"s":[200,0],"b":[200,100],"g":[200,200]},
            "wires":[["s.1","uno.D2"],["s.2","g.GND"],["b.+","uno.D4"],["b.-","g.GND"]]});
        let canvas = Canvas::load(&graph).unwrap();
        assert!(canvas.pin_plan().contains("s D2 INPUT_PULLUP"));
        assert!(canvas.pin_plan().contains("sounds when HIGH"));
        assert!(!canvas.buzzer_active(Sample { ready: true, levels: 20, ..Default::default() }, false));
        assert!(
            canvas.buzzer_active(Sample { ready: true, levels: 16, outputs: 16, ..Default::default() }, false)
        );
    }

    #[test]
    fn wire_toggle_rename_delete_undo_and_invalid_edit() {
        let mut g = crate::project::Project::new("Circuit").graph.unwrap();
        let mut c = Canvas::load(&g).unwrap();
        let mut next = g.clone();
        c.add(&mut next, "Resistor", vec2(100., 100.), 0);
        wire(&mut next, "R1.1", "uno.D2");
        c.apply(&mut g, &next, true).unwrap();
        let before = g.clone();
        let mut next = g.clone();
        remove(&mut next, "R1", Some("R3"));
        c.apply(&mut g, &next, true).unwrap();
        assert_eq!(g["wires"][0], json!(["R3.1", "uno.D2"]));
        let mut invalid = g.clone();
        wire(&mut invalid, "R3.3", "uno.D2");
        assert!(c.apply(&mut g, &invalid, true).is_err());
        let previous = c.undo.pop_back().unwrap();
        c.apply(&mut g, &previous, false).unwrap();
        assert_eq!(g, before);
        wire(&mut g, "uno.D2", "R1.1");
        assert_eq!(g["wires"], json!([]));
        remove(&mut g, "R1", None);
        assert!(g["layout"].get("R1").is_none());
    }
    #[test]
    fn captions_keep_designators_and_values_but_not_part_names() {
        let mut g = crate::project::Project::new("Circuit").graph.unwrap();
        let mut c = Canvas::load(&g).unwrap();
        let mut next = g.clone();
        for kind in ["Pushbutton", "Switch", "Ground", "LED"] {
            c.add(&mut next, kind, c.slot(kind), 0);
        }
        c.apply(&mut g, &next, false).unwrap();
        let caption = |id: &str| c.diagram.parts[id].caption.clone();
        assert_eq!(caption("SW1"), "SW1");
        assert_eq!(caption("SW2"), "SW2");
        assert_eq!(caption("GND1"), "GND1");
        assert_eq!(caption("D1"), "D1  Red");
    }
}

#[cfg(test)]
mod editing {
    use super::*;
    fn setup() -> (Canvas, Value) {
        let graph = crate::project::Project::new("RGB").graph.unwrap();
        (Canvas::load(&graph).unwrap(), graph)
    }
    #[test]
    fn group_drag_preview_cancel_and_one_step_undo() {
        let (mut c, mut g) = setup();
        let original = g.clone();
        c.gesture = Some(Gesture::Box { start: pos2(450., 55.), base: Selection::new() });
        c.drag(&mut g, pos2(564., 238.), true);
        assert_eq!(c.selected, Selection::from(["r1".into(), "r2".into()]));
        let start = c.diagram.parts["r1"].mid;
        let end = start + vec2(42., 31.);
        let gesture = || Gesture::Move { start, anchor: start, turns: 1 };
        c.gesture = Some(gesture());
        c.drag(&mut g, end, false);
        assert_eq!(g, original);
        let preview = &c.preview.as_ref().unwrap().1;
        assert_eq!(preview.parts["r1"].mid, pos2(540., 120.));
        assert_eq!(preview.parts["r2"].mid, pos2(540., 250.));
        assert_eq!(preview.parts["r1"].angle, 90);
        c.cancel();
        assert!(c.preview.is_none() && c.undo.is_empty());
        c.gesture = Some(gesture());
        c.drag(&mut g, pos2(5000., 100.), true);
        assert_eq!(g, original);
        assert!(!c.error.is_empty());
        c.gesture = Some(gesture());
        c.drag(&mut g, end, true);
        assert_eq!(g["rotations"]["r2"], 90);
        assert_eq!(g["layout"]["r1"], json!([467, 64]));
        assert_eq!(c.undo.len(), 1);
        c.execute(&mut g, Command::Undo);
        assert_eq!(g, original);
    }
    #[test]
    fn editing_legacy_labels_and_copying_a_connected_group() {
        let (mut c, mut g) = setup();
        c.select(Selection::from(["r1".into(), "r2".into()]));
        c.change_value(&mut g, "Resistor", "4.7k");
        assert_eq!(g["properties"]["r1"], g["properties"]["r2"]);
        let saved = g.clone();
        c.change_value(&mut g, "Resistor", "1.2");
        assert_eq!(g, saved);
        c.select(Selection::from(["red".into()]));
        c.change_value(&mut g, "LED", "Green");
        assert_eq!(c.diagram.parts["red"].caption, "red  Green");
        c.select(Selection::from(["r1".into(), "red".into(), "uno".into()]));
        c.execute(&mut g, Command::Rotate);
        let before = g.clone();
        c.execute(&mut g, Command::Copy);
        let copied = c.copy.as_ref().unwrap();
        assert_eq!((copied.parts.len(), copied.wires.len()), (2, 1));
        c.execute(&mut g, Command::Paste);
        assert_eq!(c.selected, Selection::from(["R1".into(), "D1".into()]));
        assert_eq!(g["rotations"]["R1"], 90);
        assert_eq!(g["properties"]["R1"]["ohms"], 4700);
        assert_eq!(g["properties"]["D1"]["color"], "green");
        assert_eq!(g["wires"].as_array().unwrap().len(), 18);
        assert!(c.diagram.wires.contains(&["D1.A".into(), "R1.2".into()]));
        assert_eq!(origin(&g, "D1") - origin(&g, "R1"), vec2(200., 0.));
        c.execute(&mut g, Command::Cut);
        assert_eq!(g, before);
        c.rename(&mut g, "r1", "uno");
        assert_eq!(g, before);
        c.rename(&mut g, "r1", "R1000");
        assert_eq!(g["rotations"]["R1000"], 90);
        assert_eq!(g["properties"]["R1000"]["ohms"], 4700);
        assert!(c.diagram.wires.contains(&["R1000.2".into(), "red.A".into()]));
        c.execute(&mut g, Command::Undo);
        assert_eq!(g, before);
    }
    #[test]
    fn all_library_parts_have_slots_and_pin_targets() {
        let mut g = crate::project::Project::new("Circuit").graph.unwrap();
        let mut c = Canvas::load(&g).unwrap();
        for item in c.info["palette"].as_array().unwrap().clone() {
            let kind = item.as_str().unwrap();
            let mut next = g.clone();
            let at = c.slot(kind);
            c.add(&mut next, kind, at, 90);
            c.apply(&mut g, &next, true).unwrap();
            let part = &c.diagram.parts[c.selected.first().unwrap()];
            assert_eq!(part.mid.to_vec2(), at);
            assert_eq!(part.angle, if kind == "Junction" { 0 } else { 90 });
            for (name, (pin, _)) in &part.pins {
                assert_eq!(c.diagram.hit(*pin).as_ref(), Some(name));
            }
        }
        assert_eq!(c.diagram.parts.len(), 15);
        let mut fixture: Value = serde_json::from_str(include_str!("../../fixtures/button.json")).unwrap();
        let mut c = Canvas::load(&fixture).unwrap();
        assert_eq!(c.diagram.parts["uno"].bounds.height(), 214.);
        c.select(Selection::from(["uno".into()]));
        c.execute(&mut fixture, Command::Rotate);
        assert_eq!(fixture["version"], 2);
        c.execute(&mut fixture, Command::Undo);
        assert_eq!(fixture["version"], 1);
    }
}
