use crate::{Result, run::Contacts, symbol, theme::*};
use eframe::egui::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const TEAL: Color32 = Color32::from_rgb(72, 212, 190);
mod geometry;
mod library;
mod paint;
mod review;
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
enum Gesture {
    Pan,
    Box {
        start: Pos2,
        base: Selection,
    },
    Move {
        start: Pos2,
        anchor: Pos2,
        turns: u64,
    },
}
struct Inline {
    id: String,
    value: bool,
    text: String,
    focus: bool,
}
struct Clipboard {
    graph: Value,
    diagram: Diagram,
    ids: Selection,
}
#[derive(Default)]
pub struct Canvas {
    info: Value,
    diagram: Diagram,
    routes: Routes,
    preview: Option<(Value, Diagram, Routes)>,
    pub free: bool,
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
    pub command: Option<Command>,
    pasted: bool,
    pub show_library: bool,
}
fn snap(p: Vec2, free: bool) -> Vec2 {
    if free {
        p.round()
    } else {
        (p / 20.).round() * 20.
    }
}
fn origin(g: &Value, id: &str) -> Vec2 {
    let l = &g["layout"][id];
    vec2(
        l[0].as_f64().unwrap_or_default() as f32,
        l[1].as_f64().unwrap_or_default() as f32,
    )
}
fn position(p: Vec2) -> Value {
    json!([p.x.round() as i32, p.y.round() as i32])
}
fn wire(g: &mut Value, a: &str, b: &str) {
    let Some(wires) = g["wires"].as_array_mut() else {
        return;
    };
    if let Some(i) = wires
        .iter()
        .position(|w| w == &json!([a, b]) || w == &json!([b, a]))
    {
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
    (1..=512)
        .map(|i| format!("{prefix}{i}"))
        .find(|k| g["parts"][k].is_null())
        .unwrap_or_default()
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
    pub fn load(graph: &Value) -> Result<Self> {
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(graph)?)?;
        let diagram = Diagram::new(&info["graph"], &info);
        let routes = Routes::new(&diagram);
        Ok(Self {
            info,
            diagram,
            routes,
            ..Default::default()
        })
    }
    pub fn panel(&self) -> &Value {
        &self.info["interactive"]
    }
    fn apply(&mut self, g: &mut Value, next: Value, record: bool) -> Result<()> {
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&next)?)?;
        if record && info["graph"] != *g {
            if self.undo.len() >= 64 {
                self.undo.pop_front();
            }
            self.undo.push_back(g.clone());
        }
        *g = info["graph"].clone();
        let diagram = Diagram::new(g, &info);
        if let Some((_, d, r)) = self.preview.take()
            && d.parts == diagram.parts
            && d.wires == diagram.wires
        {
            self.routes = r;
        } else if !self.routes.unchanged(&self.diagram, &diagram) {
            self.routes = Routes::new(&diagram);
        }
        self.diagram = diagram;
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
            && let Err(e) = self.apply(g, next, true)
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
                vec2(
                    (300 + i % 2 * 240 + i / 6 % 4 * 480) as f32,
                    (24 + i % 6 / 2 * 112 + i / 24 * 336) as f32,
                ) + offset,
                self.free,
            );
            let slot = Rect::from_min_size((center - offset).to_pos2(), vec2(146., 78.))
                .expand2(vec2(32., 28.));
            if self
                .diagram
                .parts
                .values()
                .all(|p| !p.body().intersects(slot))
            {
                break;
            }
        }
        center
    }
    fn paste(&mut self, g: &mut Value) {
        let Some(copy) = &self.copy else { return };
        let Some(first) = copy.ids.first() else {
            return;
        };
        let anchor = copy.diagram.parts[first].mid.to_vec2();
        let align = snap(anchor, self.free) - anchor;
        let free = |delta: Vec2| {
            copy.ids.iter().all(|id| {
                let at = origin(&copy.graph, id) + delta;
                let area = copy.diagram.parts[id].body().translate(delta);
                at.abs().max_elem() <= 4096.
                    && self
                        .diagram
                        .parts
                        .values()
                        .all(|p| !p.body().expand(12.).intersects(area))
            })
        };
        let step = if self.free { 24 } else { 20 };
        let shift = std::iter::once(align)
            .chain((step..=288).step_by(step).flat_map(|i| {
                let d = i as f32;
                [
                    vec2(0., d),
                    vec2(d, 0.),
                    vec2(0., -d),
                    vec2(-d, 0.),
                    vec2(d, d),
                    vec2(-d, d),
                    vec2(d, -d),
                    vec2(-d, -d),
                ]
                .map(|v| align + v)
            }))
            .find(|&v| free(v))
            .unwrap_or_else(|| snap(anchor + vec2(36., 60.), self.free) - anchor);
        let mut names = BTreeMap::new();
        g["version"] = json!(2);
        for id in &copy.ids {
            let kind = copy.graph["parts"][id].as_str().unwrap_or_default();
            let name = next_id(
                g,
                match kind {
                    "330 Ω" | "1 kΩ" | "10 kΩ pull-up" => "Resistor",
                    "Red LED" | "Green LED" | "Blue LED" => "LED",
                    _ => kind,
                },
            );
            for key in ["parts", "properties", "rotations"] {
                if let Some(v) = copy.graph[key].get(id) {
                    g[key][&name] = v.clone();
                }
            }
            g["layout"][&name] = position(origin(&copy.graph, id) + shift);
            names.insert(id.clone(), name);
        }
        for pair in &copy.diagram.wires {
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
            Command::Copy | Command::Cut | Command::Delete => {
                self.selected.iter().any(|id| id != "uno")
            }
            Command::Rotate => self
                .selected
                .iter()
                .any(|id| self.info["components"][id]["kind"] != "Junction"),
            Command::Paste => self.copy.is_some(),
            Command::SelectAll => true,
        }
    }
    fn execute(&mut self, g: &mut Value, c: Command) {
        if !self.enabled(c) {
            return;
        }
        let mut next = g.clone();
        match c {
            Command::Undo => {
                if let Some(old) = self.undo.back().cloned() {
                    match self.apply(g, old, false) {
                        Ok(()) => {
                            self.undo.pop_back();
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
                return;
            }
            Command::SelectAll => self.select(self.diagram.parts.keys().cloned().collect()),
            Command::Rotate => self.turn(&mut next, 1),
            Command::Paste => self.paste(&mut next),
            Command::Cut | Command::Copy | Command::Delete => {
                let mut ids = self.selected.clone();
                ids.remove("uno");
                if !matches!(c, Command::Delete) {
                    self.copy = Some(Clipboard {
                        graph: g.clone(),
                        diagram: self.diagram.clone(),
                        ids: ids.clone(),
                    });
                }
                if !matches!(c, Command::Copy) {
                    next["version"] = json!(2);
                    for id in ids {
                        remove(&mut next, &id, None)
                    }
                }
            }
        }
        self.commit(g, next)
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
        let mut next = g.clone();
        for id in &self.selected {
            next["version"] = json!(2);
            next["parts"][id] = json!(kind);
            next["properties"][id] = v.clone();
        }
        self.commit(g, next)
    }
    fn rename(&mut self, g: &mut Value, id: &str, name: &str) {
        if name == id {
            return;
        }
        if name.is_empty()
            || name.len() > 16
            || !name.bytes().all(|b| b.is_ascii_alphanumeric())
            || g["parts"].get(name).is_some()
            || id == "uno"
        {
            self.error = "Use a unique name with 1–16 ASCII letters or digits.".into();
            return;
        }
        let mut next = g.clone();
        next["version"] = json!(2);
        remove(&mut next, id, Some(name));
        self.commit(g, next);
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
                .map(|w| w[usize::from(&w[0] == pin)].as_str())
                .collect();
            if !neighbors.is_empty() {
                message += &format!(
                    "   ·   Wired to {}",
                    neighbors[..neighbors.len().min(4)].join(", ")
                );
                if neighbors.len() > 4 {
                    message += " …"
                }
            }
            return message;
        }
        if self.panel().is_object() {
            return format!("F5 to simulate · {}", self.pin_plan());
        }
        self.info["issue"].as_str().filter(|s|!s.is_empty()).unwrap_or("Click two pins to add or remove a wire. Drag to select · Ctrl/Shift-click to toggle · Middle-drag or Space + left-drag to pan · Scroll to zoom. Double-click a part label to edit its value or name.").into()
    }
    fn pin_plan(&self) -> String {
        if self.info["graph"]["version"] == 1 {
            return "sw D2 INPUT · led D13 OUTPUT".into();
        }
        let mut labels = vec![];
        for (id, v) in self.panel()["inputs"].as_object().into_iter().flatten() {
            labels.push(format!(
                "{id} D{} {}",
                v["pin"],
                if v["pull"] == true {
                    "INPUT"
                } else {
                    "INPUT_PULLUP"
                }
            ));
        }
        for (id, pin) in self.panel()["outputs"].as_object().into_iter().flatten() {
            labels.push(format!("{id} D{pin} OUTPUT"));
        }
        labels.join(" · ")
    }
    fn levels(&self, sample: u32) -> String {
        let mut levels = vec![];
        for group in ["inputs", "outputs"] {
            for (id, v) in self.panel()[group].as_object().into_iter().flatten() {
                let Some(pin) = v.as_u64().or_else(|| v["pin"].as_u64()) else {
                    continue;
                };
                let level = if group == "outputs" && sample & (1 << (pin + 16)) == 0 {
                    "undriven"
                } else if sample & (1 << pin) == 0 {
                    "LOW"
                } else {
                    "HIGH"
                };
                levels.push(format!("{id} D{pin} {level}"));
            }
        }
        format!(
            "{}\nLEDs qualitative · Shift-click to hold or release buttons",
            levels.join("   ·   ")
        )
    }
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        g: &mut Value,
        locked: bool,
        sample: u32,
        contacts: &mut Contacts,
    ) -> Rect {
        let r = ui.max_rect();
        let mut bar = pane(
            ui,
            Rect::from_min_size(r.min + vec2(12., 5.), vec2(r.width() - 24., 30.)),
            "wiring-actions",
        );
        bar.spacing_mut().item_spacing.x = 22.;
        bar.add_space(1.);
        bar.horizontal(|ui| {
            ui.add_space(9.);
            for (name, command) in [("Undo", Command::Undo), ("Rotate", Command::Rotate)] {
                if ui
                    .add_enabled(
                        !locked && self.enabled(command),
                        Button::new(name).frame(false),
                    )
                    .clicked()
                {
                    self.command = Some(command);
                }
            }
            if ui.add(Button::new("Reset view").frame(false)).clicked() {
                self.zoom = 0.;
            }
            if sample & 1 != 0 {
                if ui
                    .add(Button::new(if contacts.paused { "Resume" } else { "Pause" }).frame(false))
                    .clicked()
                {
                    contacts.paused = !contacts.paused;
                }
                if ui.add(Button::new("Restart").frame(false)).clicked() {
                    contacts.restart = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(9.);
                if ui
                    .add_enabled(!locked, Button::new("Clear wires").frame(false))
                    .clicked()
                {
                    let mut next = g.clone();
                    next["wires"] = json!([]);
                    self.commit(g, next);
                }
            });
        });
        let hint = if sample & 1 != 0 {
            self.levels(sample)
        } else {
            self.hint()
        };
        let label = ui.painter().layout(
            hint.clone(),
            FontId::monospace(13.),
            INK,
            (r.width() - 176.).max(40.),
        );
        let height = (label.rows.len() as f32 * 18. + 21.)
            .max(39.)
            .min((r.height() - 100.).max(39.));
        let footer = Rect::from_min_max(r.left_bottom() - vec2(0., height), r.max - vec2(0., 7.));
        let area = Rect::from_min_max(footer.min + vec2(14., 0.), footer.max - vec2(151., 0.));
        ui.painter()
            .with_clip_rect(area.intersect(ui.clip_rect()))
            .galley(
                area.left_center() - vec2(0., label.size().y / 2.),
                label,
                INK,
            );
        ui.interact(area, ui.id().with("issue"), Sense::hover())
            .on_hover_text(hint);
        if flat(
            ui,
            Rect::from_center_size(footer.right_center() - vec2(78., 0.), vec2(132., 30.)),
            "Free placement",
            self.free,
        )
        .clicked()
            && !locked
        {
            self.free = !self.free;
        }
        Rect::from_min_max(r.min + vec2(0., 40.), footer.right_top())
    }
    fn view(&mut self, ui: &Ui, bounds: Rect, res: &Response) -> paint::View {
        let fit = (bounds.width() / 800.)
            .min(bounds.height() / 410.)
            .clamp(0.01, 2.5);
        if self.zoom == 0. {
            self.zoom = 0.78;
            self.pan = Vec2::ZERO;
        }
        let mut z = (self.zoom * fit).min(2.5);
        let center = pos2(400., 205.);
        if self.gesture.is_none()
            && let Some(pos) = res.hover_pos()
        {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll != 0. {
                self.zoom =
                    (self.zoom * 1.12_f32.powf(scroll.signum())).clamp(0.35, 4_f32.min(2.5 / fit));
                let next = self.zoom * fit;
                self.pan += (pos - bounds.center() - self.pan) * (1. - next / z);
                z = next;
            }
        }
        if std::mem::take(&mut self.reveal) {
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
        paint::View {
            bounds,
            z,
            zero: bounds.center() + self.pan - center.to_vec2() * z,
        }
    }
    pub(crate) fn cancel(&mut self) {
        self.gesture = None;
        self.preview = None;
        self.placement = None;
        self.pending = None;
        self.error.clear();
    }
    fn click(&mut self, g: &mut Value, pt: Pos2, double: bool, toggle: bool) {
        if !toggle && let Some(pin) = self.diagram.hit(pt) {
            self.error.clear();
            if let Some(other) = self.pending.take() {
                let mut next = g.clone();
                wire(&mut next, &other, &pin);
                self.commit(g, next);
            } else {
                self.pending = Some(pin)
            }
            return;
        }
        let mut selection = if toggle {
            self.selected.clone()
        } else {
            Selection::new()
        };
        if let Some(id) = self.diagram.body(pt) {
            let part = &self.diagram.parts[&id];
            let value = part.value.contains(pt);
            let comp = &self.info["components"][&id];
            let prop = property(comp["kind"].as_str().unwrap_or_default());
            if double && id != "uno" && (part.name.contains(pt) || value && prop.is_some()) {
                let text = if value {
                    prop.map(|q| q.display(comp)).unwrap_or_default()
                } else {
                    id.clone()
                };
                self.inline = Some(Inline {
                    id: id.clone(),
                    text,
                    value,
                    focus: true,
                });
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
            Some(Gesture::Move {
                start,
                anchor,
                turns,
            }) => {
                let offset = pt - *start;
                let delta = if offset.round() == Vec2::ZERO {
                    Vec2::ZERO
                } else {
                    snap(anchor.to_vec2() + offset, self.free) - anchor.to_vec2()
                };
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
                } else if self
                    .preview
                    .as_ref()
                    .is_none_or(|(prev, _, _)| prev != &next)
                {
                    let d = Diagram::new(&next, &self.info);

                    let old = self
                        .preview
                        .as_ref()
                        .map_or(&self.routes, |(_, _, routes)| routes);
                    let routes = if *turns == 0 && self.selected.len() == d.parts.len() {
                        self.routes.moved(&d, Some(delta))
                    } else {
                        old.moved(&d, None)
                    };
                    self.preview = Some((next, d, routes));
                }
            }
            Some(Gesture::Box { start, base }) => {
                let area = Rect::from_two_pos(*start, pt);
                let mut ids = base.clone();
                ids.extend(
                    self.diagram
                        .parts
                        .iter()
                        .filter(|(_, p)| area.intersects(p.bounds))
                        .map(|(id, _)| id.clone()),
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
                            Event::Key {
                                key: Key::V,
                                pressed: false,
                                modifiers,
                                ..
                            } => {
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
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        g: &mut Value,
        sample: u32,
        locked: bool,
        contacts: &mut Contacts,
    ) {
        let bounds = self.toolbar(ui, g, locked, sample, contacts);
        if !bounds.is_positive() {
            return;
        }
        let response = ui.interact(bounds, ui.id().with("board"), Sense::click_and_drag());
        let view = self.view(ui, bounds, &response);
        let pos = ui.input(|i| i.pointer.interact_pos());
        let pointer = pos.map(|pt| view.local(pt));
        let mods = ui.input(|i| i.modifiers);
        let toggle = mods.ctrl || mods.shift;
        let space = ui.input(|i| i.key_down(Key::Space));
        let canceled = ui.input(|i| {
            i.key_pressed(Key::Escape) || i.events.contains(&Event::WindowFocused(false))
        });
        let editing = self.inline.is_some();
        if sample & 1 != 0
            && ui.is_enabled()
            && response.is_pointer_button_down_on()
            && ui.input(|i| i.pointer.primary_pressed())
            && let Some(id) = pointer.and_then(|p| self.diagram.body(p))
        {
            contacts.press(&self.panel()["inputs"][id], mods.shift);
        }
        if locked && response.dragged() && (space || response.dragged_by(PointerButton::Middle)) {
            self.pan += response.drag_delta();
            ui.ctx().request_repaint();
        }
        if locked || canceled {
            self.cancel();
            self.inline = None;
            self.command = None;
        }
        if !locked && !canceled && !editing {
            if self.placement.is_some()
                && !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released())
            {
                self.placement = None;
            }
            if response.drag_started()
                && let Some(start) = ui
                    .input(|i| i.pointer.press_origin())
                    .map(|p| view.local(p))
            {
                self.pending = None;
                if response.dragged_by(PointerButton::Middle) || space {
                    self.gesture = Some(Gesture::Pan)
                } else if response.dragged_by(PointerButton::Primary) {
                    if let Some(id) = self.diagram.body(start) {
                        if !self.selected.contains(&id) {
                            let mut ids = if toggle {
                                self.selected.clone()
                            } else {
                                Selection::new()
                            };
                            ids.insert(id.clone());
                            self.select(ids);
                        }
                        self.gesture = Some(Gesture::Move {
                            start,
                            anchor: self.diagram.parts[&id].mid,
                            turns: 0,
                        });
                    } else {
                        self.gesture = Some(Gesture::Box {
                            start,
                            base: if toggle {
                                self.selected.clone()
                            } else {
                                Selection::new()
                            },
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
                    let mut next = g.clone();
                    response.request_focus();
                    self.add(&mut next, &kind, at.to_vec2(), angle);
                    self.commit(g, next);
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
                } else if response.clicked() && !space {
                    self.click(g, pt, response.double_clicked(), toggle);
                } else if response.secondary_clicked()
                    && let Some(pin) = self.diagram.hit(pt)
                {
                    let mut next = g.clone();
                    if let Some(wires) = next["wires"].as_array_mut() {
                        wires.retain(|w| w[0] != pin && w[1] != pin);
                    }
                    self.commit(g, next);
                }
            }
        }
        let p = ui
            .painter()
            .with_clip_rect(bounds.intersect(ui.clip_rect()));
        view.grid(&p);
        let routing = if let Some((_, d, r)) = &mut self.preview {
            r.advance(d)
        } else {
            self.routes.advance(&self.diagram)
        };
        if routing {
            view.routing(&p);
        }
        self.render(
            &p,
            view,
            pointer.filter(|_| response.contains_pointer() || self.gesture.is_some()),
            sample,
            None,
        );
        if self.inline.is_some() {
            self.edit_label(ui, g, view);
        }
        if response.clicked() || response.drag_stopped() || response.secondary_clicked() {
            ui.ctx().request_repaint();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_toggle_rename_delete_undo_and_invalid_edit() {
        let mut g = crate::project::Project::new("Circuit").graph.unwrap();
        let mut c = Canvas::load(&g).unwrap();
        let mut next = g.clone();
        c.add(&mut next, "Resistor", vec2(100., 100.), 0);
        wire(&mut next, "R1.1", "uno.D2");
        c.apply(&mut g, next, true).unwrap();
        let before = g.clone();
        let mut next = g.clone();
        remove(&mut next, "R1", Some("R3"));
        c.apply(&mut g, next, true).unwrap();
        assert_eq!(g["wires"][0], json!(["R3.1", "uno.D2"]));
        let mut invalid = g.clone();
        wire(&mut invalid, "R3.3", "uno.D2");
        assert!(c.apply(&mut g, invalid, true).is_err());
        let previous = c.undo.pop_back().unwrap();
        c.apply(&mut g, previous, false).unwrap();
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
        c.apply(&mut g, next, false).unwrap();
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
        c.gesture = Some(Gesture::Box {
            start: pos2(450., 55.),
            base: Selection::new(),
        });
        c.drag(&mut g, pos2(564., 238.), true);
        assert_eq!(c.selected, Selection::from(["r1".into(), "r2".into()]));
        let start = c.diagram.parts["r1"].mid;
        let end = start + vec2(42., 31.);
        let gesture = || Gesture::Move {
            start,
            anchor: start,
            turns: 1,
        };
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
        assert!(
            c.diagram
                .wires
                .contains(&["R1000.2".into(), "red.A".into()])
        );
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
            c.apply(&mut g, next, true).unwrap();
            let part = &c.diagram.parts[c.selected.first().unwrap()];
            assert_eq!(part.mid.to_vec2(), at);
            assert_eq!(part.angle, if kind == "Junction" { 0 } else { 90 });
            for (name, (pin, _)) in &part.pins {
                assert_eq!(c.diagram.hit(*pin).as_ref(), Some(name));
            }
        }
        assert_eq!(c.diagram.parts.len(), 15);
        let mut fixture: Value =
            serde_json::from_str(include_str!("../../fixtures/button.json")).unwrap();
        let mut c = Canvas::load(&fixture).unwrap();
        assert_eq!(c.diagram.parts["uno"].bounds.height(), 214.);
        c.select(Selection::from(["uno".into()]));
        c.execute(&mut fixture, Command::Rotate);
        assert_eq!(fixture["version"], 2);
        c.execute(&mut fixture, Command::Undo);
        assert_eq!(fixture["version"], 1);
    }
}
