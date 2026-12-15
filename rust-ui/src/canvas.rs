use crate::{Result, symbol, theme::*};
use eframe::egui::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const TEAL: Color32 = Color32::from_rgb(72, 212, 190);
const GOLD: Color32 = Color32::from_rgb(252, 191, 96);
#[derive(Default)]
pub struct Canvas {
    info: Value,
    pub free: bool,
    zoom: f32,
    pan: Vec2,
    selected: BTreeSet<String>,
    pending: Option<String>,
    undo: VecDeque<Value>,
    drag: Option<(String, Pos2)>,
    rename: String,
    value: String,
    error: String,
    library: usize,
    edit_part: bool,
    paths: Vec<Vec<Pos2>>,
    copy: Option<(Value, BTreeSet<String>)>,
}
fn origin(g: &Value, id: &str) -> Vec2 {
    let l = &g["layout"][id];
    vec2(
        l[0].as_f64().unwrap_or_default() as f32,
        l[1].as_f64().unwrap_or_default() as f32,
    )
}
fn position(p: Vec2, free: bool) -> Value {
    let step = if free { 1.0 } else { 20.0 };
    json!([
        (p.x / step).round() as i32 * step as i32,
        (p.y / step).round() as i32 * step as i32
    ])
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
fn property(kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        "Resistor" => ("ohms", "330"),
        "Photoresistor" | "Potentiometer" => ("ohms", "10000"),
        "Capacitor" => ("picofarads", "100000"),
        "Inductor" => ("nanohenries", "10000"),
        "Battery" => ("millivolts", "5000"),
        "Fuse" => ("milliamps", "500"),
        "LED" => ("color", "red"),
        _ => return None,
    })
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
        Ok(Self {
            info,
            zoom: 0.,
            ..Default::default()
        })
    }
    pub fn panel(&self) -> &Value {
        &self.info["interactive"]
    }
    fn apply(&mut self, graph: &mut Value, next: Value, record: bool) -> Result<()> {
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&next)?)?;
        if record && &info["graph"] != graph {
            if self.undo.len() >= 64 {
                self.undo.pop_front();
            }
            self.undo.push_back(graph.clone());
        }
        *graph = info["graph"].clone();
        self.paths.clear();
        self.info = info;
        self.selected.retain(|id| graph["parts"].get(id).is_some());
        self.pending = None;
        self.drag = None;
        self.error.clear();
        Ok(())
    }
    fn select(&mut self, id: String, add: bool) {
        if !add {
            self.selected.clear();
        }
        if !self.selected.insert(id.clone()) {
            self.selected.remove(&id);
        }
        self.rename = id;
        self.value.clear();
    }
    fn paste(&mut self, g: &mut Value) {
        let Some((old, ids)) = &self.copy else { return };
        let mut names = BTreeMap::new();
        for id in ids.iter().filter(|id| *id != "uno") {
            let name = next_id(g, old["parts"][id].as_str().unwrap_or_default());
            for key in ["parts", "properties", "rotations"] {
                if let Some(v) = old[key].get(id) {
                    g[key][&name] = v.clone()
                }
            }
            g["layout"][&name] = position(origin(old, id) + vec2(40., 40.), true);
            names.insert(id.clone(), name);
        }
        for pair in old["wires"].as_array().into_iter().flatten() {
            let map = |k: usize| {
                let (id, pin) = pair[k].as_str()?.split_once('.')?;
                Some(format!("{}.{pin}", names.get(id)?))
            };
            if let (Some(a), Some(b)) = (map(0), map(1)) {
                wire(g, &a, &b)
            }
        }
        self.selected = names.into_values().collect();
    }
    fn add(&mut self, g: &mut Value, kind: &str, at: Vec2) {
        let id = next_id(g, kind);
        g["parts"][&id] = json!(kind);
        let center = if self.free {
            at
        } else {
            (at / 20.).round() * 20.
        };
        g["layout"][&id] = position(center - symbol::offset(kind), true);
        if let Some((key, value)) = property(kind)
            && let Ok(n) = value.parse::<u32>()
        {
            g["properties"][&id] = json!({(key):n});
        }
        self.select(id, false);
    }
    pub fn tools(&mut self, ui: &mut Ui, graph: &mut Value) {
        let mut g = graph.clone();
        let bounds = ui.max_rect();
        let mut start = bounds.min;
        let label=RichText::new("Drag onto the schematic · R to rotate · Enter to place · Double-click a label to edit its value or name").size(12.).color(MUTED);
        let hint = ui.add(Label::new(label).wrap());
        start.y = hint.rect.bottom() + 10.;
        let height =
            (bounds.bottom() - start.y - if self.selected.is_empty() { 116. } else { 260. })
                .max(60.);
        let area = Rect::from_min_size(start, vec2(bounds.width(), height));
        ui.painter().rect(area, 0., FIELD, SEP, StrokeKind::Inside);
        let mut list = pane(ui, area.shrink(2.), "palette");
        list.style_mut().spacing.scroll = style::ScrollStyle::solid();
        list.style_mut().spacing.scroll.foreground_color = true;
        list.visuals_mut().widgets.inactive.fg_stroke.color = rgb(0x77797c);
        let mut add = None;
        ScrollArea::vertical().show(&mut list, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for (i, kind) in self.info["palette"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .enumerate()
            {
                let (r, response) = ui
                    .allocate_exact_size(vec2(ui.available_width(), 42.), Sense::click_and_drag());
                if i == self.library || response.hovered() {
                    ui.painter().rect_filled(r, 0., rgb(0x303236));
                }
                if i == self.library {
                    ui.painter()
                        .vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, INK));
                }
                symbol::draw(
                    ui.painter(),
                    r.left_center() + vec2(40., 3.),
                    kind,
                    0.53,
                    0,
                    false,
                    rgb(0xff9175),
                );
                text(
                    ui.painter(),
                    r.left_center() + vec2(74., -2.),
                    Align2::LEFT_CENTER,
                    kind,
                    13.,
                    INK,
                );
                if response.clicked() || response.drag_started() {
                    self.library = i;
                }
                response.dnd_set_drag_payload(kind.to_owned());
                if response.double_clicked()
                    || response.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                {
                    add = Some(kind.to_owned());
                }
            }
        });
        if let Some(kind) = add {
            self.add(&mut g, &kind, -self.pan / self.zoom.max(0.15));
        }
        let mut properties = pane(
            ui,
            Rect::from_min_max(area.left_bottom() + vec2(0., 10.), bounds.max),
            "properties",
        );
        ScrollArea::vertical()
            .id_salt("properties")
            .show(&mut properties, |ui| {
                let hint = match self.info["palette"][self.library].as_str() {
                    Some("Resistor") => {
                        "Pins 1 and 2 are interchangeable. Select a resistor to set its value."
                    }
                    Some("LED") => "A is the anode, K the cathode. Use a series resistor.",
                    _ => "Drag onto the schematic or double-click to place a part.",
                };
                ui.label(RichText::new(hint).size(12.).color(MUTED));
                ui.add_space(5.);
                ui.strong("PROPERTIES");
                ui.add_space(5.);
                if self.selected.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().interact_size.y = 34.;
                        ui.spacing_mut().item_spacing.x = 10.;
                        ui.visuals_mut().widgets.inactive.weak_bg_fill = FIELD;
                        ComboBox::from_id_salt("part")
                            .width((ui.available_width() - 80.).max(100.))
                            .selected_text("Select a part")
                            .show_ui(ui, |ui| {
                                for id in graph["parts"]
                                    .as_object()
                                    .into_iter()
                                    .flat_map(|o| o.keys())
                                {
                                    if ui.button(id).clicked() {
                                        self.select(id.clone(), false);
                                        ui.close();
                                    }
                                }
                            });
                        ui.add_enabled(false, Button::new("Remove"));
                    });
                }
                if !self.selected.is_empty() {
                    ui.separator();
                    ui.label(self.selected.iter().cloned().collect::<Vec<_>>().join(", "));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Rotate").clicked() {
                            for id in &self.selected {
                                g["rotations"][id] =
                                    json!((g["rotations"][id].as_u64().unwrap_or(0) + 90) % 360)
                            }
                        }
                        if ui.button("Copy").clicked() {
                            self.copy = Some((graph.clone(), self.selected.clone()))
                        }
                        if ui.button("Remove").clicked() {
                            for id in &self.selected {
                                if id != "uno" {
                                    remove(&mut g, id, None)
                                }
                            }
                        }
                    });
                    if self.selected.len() == 1
                        && let Some(id) = self.selected.first().cloned()
                        && id != "uno"
                    {
                        ui.horizontal(|ui| {
                            let rename = ui.add(
                                TextEdit::singleline(&mut self.rename)
                                    .desired_width(83.)
                                    .char_limit(16),
                            );
                            if self.edit_part {
                                rename.request_focus();
                                self.edit_part = false;
                            }
                            if ui.button("Rename").clicked() {
                                if g["parts"].get(&self.rename).is_none() {
                                    remove(&mut g, &id, Some(&self.rename));
                                } else {
                                    self.error = "ID already in use".into()
                                }
                            }
                        });
                        let kind = self.info["components"][&id]["kind"]
                            .as_str()
                            .unwrap_or_default();
                        if let Some((key, default)) = property(kind) {
                            let v = &self.info["components"][&id]["value"][key];
                            ui.label(format!("{key}  ·  {v}"));
                            if key == "color" {
                                for color in ["red", "green", "blue", "amber", "white"] {
                                    if ui.selectable_label(v == color, color).clicked() {
                                        g["properties"][&id] = json!({"color":color});
                                    }
                                }
                            } else {
                                ui.horizontal(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.value)
                                    .hint_text(default)
                                    .desired_width(92.)
                                    .char_limit(10),
                            );
                            if ui.button("Set").clicked() {
                                g["properties"][&id] =
                                    json!({(key):self.value.parse::<u32>().unwrap_or_default()});
                            }
                        });
                            }
                        }
                    }
                }
                if self.copy.is_some() && ui.button("Paste group").clicked() {
                    self.paste(&mut g)
                }
            });
        if &g != graph
            && let Err(e) = self.apply(graph, g, true)
        {
            self.error = e.to_string();
            self.selected.retain(|id| graph["parts"].get(id).is_some());
        }
    }
    pub fn draw(&mut self, ui: &mut Ui, graph: &mut Value, sample: u32, locked: bool) {
        let r = ui.max_rect();
        let mut next = graph.clone();
        let mut record = true;
        let mut bar = pane(
            ui,
            Rect::from_min_size(r.min + vec2(13., 6.), vec2(r.width() - 24., 34.)),
            "wiring-actions",
        );
        bar.spacing_mut().item_spacing.x = 22.;
        bar.horizontal(|ui| {
            ui.add_space(9.);
            if locked {
                ui.disable();
            }
            if (ui
                .add_enabled(!self.undo.is_empty(), Button::new("Undo").frame(false))
                .clicked()
                || !locked && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z)))
                && let Some(old) = self.undo.pop_back()
            {
                next = old;
                record = false;
            }
            if ui
                .add_enabled(
                    !self.selected.is_empty(),
                    Button::new("Rotate").frame(false),
                )
                .clicked()
                || !locked
                    && !ui.ctx().wants_keyboard_input()
                    && ui.input(|i| i.key_pressed(Key::R))
            {
                for id in &self.selected {
                    next["rotations"][id] =
                        json!((graph["rotations"][id].as_u64().unwrap_or_default() + 90) % 360);
                }
            }
            if ui.add(Button::new("Reset view").frame(false)).clicked() {
                self.zoom = 0.;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(Button::new("Clear wires").frame(false)).clicked() {
                    next["wires"] = json!([]);
                }
            });
        });
        if !locked
            && &next != graph
            && let Err(e) = self.apply(graph, next, record)
        {
            self.error = e.to_string();
        }
        let footer = Rect::from_min_size(r.left_bottom() - vec2(0., 39.), vec2(r.width(), 39.));
        let issue = if !self.error.is_empty() {
            &self.error
        } else if let Some(pin) = &self.pending {
            pin
        } else if self.info["ready"] == true {
            "Digital simulation ready"
        } else {
            self.info["issue"].as_str().unwrap_or_default()
        };
        let message = Rect::from_min_max(footer.min + vec2(14., 0.), footer.max - vec2(145., 0.));
        text(
            &ui.painter().with_clip_rect(message),
            message.left_center() - vec2(0., 3.),
            Align2::LEFT_CENTER,
            issue,
            13.,
            INK,
        );
        ui.interact(message, ui.id().with("issue"), Sense::hover())
            .on_hover_text(issue);
        if flat(
            ui,
            Rect::from_min_size(footer.right_top() + vec2(-144., 1.), vec2(136., 30.)),
            "Free placement",
            self.free,
        )
        .clicked()
        {
            self.free = !self.free;
        }
        let bounds = Rect::from_min_max(r.min + vec2(0., 40.), footer.right_top());
        let response = ui.interact(bounds, ui.id().with("board"), Sense::click_and_drag());
        let painter = ui
            .painter()
            .with_clip_rect(bounds.intersect(ui.clip_rect()));
        painter.rect_filled(bounds, 0., PAPER);
        let Some(parts) = graph["parts"].as_object() else {
            return;
        };
        if self.zoom == 0. {
            self.zoom = (bounds.width() / 800.)
                .min(bounds.height() / 410.)
                .clamp(0.2, 2.5)
                * 0.78;
            self.pan = -vec2(400., 205.) * self.zoom;
        }
        let pointer = response.interact_pointer_pos().or(response.hover_pos());
        let mut g = graph.clone();
        if response.double_clicked() && !locked {
            self.value.clear();
        }
        if response.hovered()
            && let Some(pos) = pointer
        {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            let z = (self.zoom * (scroll * 0.004).exp()).clamp(0.15, 2.5);
            self.pan += (pos - bounds.center() - self.pan) * (1. - z / self.zoom);
            self.zoom = z;
        }
        let z = self.zoom;
        let center = bounds.center() + self.pan;
        let grid = 20. * z * (3. / (20. * z)).ceil();
        // One mesh keeps single-pixel grid dots crisp even when zoomed out.
        let mut dots = Mesh::default();
        let scale = ui.ctx().pixels_per_point();
        let mut x = bounds.left() + (center.x - bounds.left()).rem_euclid(grid);
        while x < bounds.right() {
            let mut y = bounds.top() + (center.y - bounds.top()).rem_euclid(grid);
            while y < bounds.bottom() {
                let pixel = pos2((x * scale).floor() / scale, (y * scale).floor() / scale);
                dots.add_colored_rect(
                    Rect::from_min_size(pixel, Vec2::splat(1. / scale)),
                    rgb(0x43464b),
                );
                y += grid;
            }
            x += grid;
        }
        painter.add(dots);
        if !locked
            && let Some(kind) = response.dnd_release_payload::<String>()
            && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
        {
            self.add(&mut g, &kind, (pos - center) / z);
        }
        let mut pins = BTreeMap::new();
        let mut boxes = Vec::new();
        for id in parts.keys() {
            let kind = self.info["components"][id]["kind"]
                .as_str()
                .unwrap_or_default();
            let mid = center + (origin(graph, id) + symbol::offset(kind)) * z;
            let deg = graph["rotations"][id].as_u64().unwrap_or_default();
            let Some(labels) = self.info["pins"][id].as_array() else {
                continue;
            };
            let rect = Rect::from_center_size(
                mid,
                rotate(
                    if id == "uno" {
                        vec2(158., 366.)
                    } else {
                        vec2((symbol::lead(kind) * 2.).max(24.), 54.)
                    },
                    deg,
                )
                .abs()
                    * z,
            );
            boxes.push((id, rect));
            for (i, label) in labels.iter().enumerate() {
                let (point, inward) = if id == "uno" {
                    let side = if i < 12 { 1. } else { -1. };
                    (
                        vec2(side * 79., -132. + (i % 12) as f32 * 27.),
                        vec2(-side, 0.),
                    )
                } else if labels.len() == 1 {
                    (Vec2::ZERO, Vec2::Y)
                } else if i == 1 && labels.len() == 3 {
                    (vec2(0., 32.), -Vec2::Y)
                } else {
                    let side = if i == 0 { -1. } else { 1. };
                    (vec2(side * symbol::lead(kind), 0.), vec2(-side, 0.))
                };
                pins.insert(
                    format!("{id}.{}", label.as_str().unwrap_or_default()),
                    (mid + rotate(point, deg) * z, rotate(inward, deg)),
                );
            }
        }
        let hit = pointer.and_then(|pos| {
            pins.iter()
                .find(|(_, (pt, _))| pt.distance(pos) < (8. * z).max(6.))
                .map(|(name, _)| name.clone())
        });
        let body = pointer.and_then(|pos| {
            boxes
                .iter()
                .rev()
                .find(|(_, r)| r.expand(14. * z).contains(pos))
                .map(|(id, _)| (*id).clone())
        });
        let mut connected = BTreeSet::new();
        let local = |pt: Pos2| ((pt - center) / z).to_pos2();
        let obstacles: Vec<_> = boxes
            .iter()
            .map(|(_, r)| Rect::from_min_max(local(r.min), local(r.max)).expand(4.))
            .collect();
        for (index, pair) in graph["wires"].as_array().into_iter().flatten().enumerate() {
            let a = pair[0].as_str().unwrap_or_default();
            let b = pair[1].as_str().unwrap_or_default();
            if let (Some(&(p, dp)), Some(&(q, dq))) = (pins.get(a), pins.get(b)) {
                connected.extend([a, b]);
                let color = if self.pending.as_deref().is_some_and(|k| k == a || k == b) {
                    GOLD
                } else {
                    if [a, b].contains(&"uno.GND") {
                        rgb(0x939ca6)
                    } else if [a, b].contains(&"uno.5V") {
                        rgb(0xe7ac96)
                    } else {
                        rgb(0x98cbe8)
                    }
                };
                if index == self.paths.len() {
                    self.paths.push(crate::route::path(
                        (local(p), dp),
                        (local(q), dq),
                        &obstacles,
                        index,
                    ));
                }
                if let Some(path) = self.paths.get(index) {
                    let points: Vec<_> = path.iter().map(|pt| center + pt.to_vec2() * z).collect();
                    painter.add(Shape::line(points.clone(), Stroke::new(7. * z, PAPER)));
                    painter.add(Shape::line(points, Stroke::new(2. * z, color)));
                }
            }
        }
        for (id, r) in boxes {
            let selected = self.selected.contains(id);
            let lit = self.panel()["outputs"][id]
                .as_u64()
                .is_some_and(|n| sample & (sample >> 16) & (1 << n) != 0);
            let comp = &self.info["components"][id];
            let kind = comp["kind"].as_str().unwrap_or_default();
            if selected {
                painter.rect_stroke(
                    r.expand(5.),
                    1.,
                    Stroke::new(1_f32, rgb(0x8da8ba)),
                    StrokeKind::Outside,
                );
            }
            let tint = match comp["value"]["color"].as_str() {
                Some("green") => rgb(0x90df95),
                Some("blue") => rgb(0x83c6ff),
                Some("amber") => GOLD,
                Some("white") => INK,
                _ => rgb(0xff9175),
            };
            let active = lit
                || self.panel()["inputs"][id]["pin"]
                    .as_u64()
                    .is_some_and(|n| sample & 1 != 0 && sample & (1 << n) == 0);
            symbol::draw(
                &painter,
                r.center(),
                kind,
                z,
                graph["rotations"][id].as_u64().unwrap_or_default(),
                active,
                tint,
            );
            if id != "uno" && z >= 0.58 {
                let caption = if let Some((key, v)) =
                    comp["value"].as_object().and_then(|m| m.iter().next())
                {
                    if let Some(c) = v.as_str() {
                        format!("{c} LED")
                    } else {
                        format!("{v} {key}")
                    }
                } else {
                    kind.to_owned()
                };
                text(
                    &painter,
                    r.center_top() - vec2(0., 12. * z),
                    Align2::CENTER_CENTER,
                    &format!("{id}  {caption}"),
                    14. * z,
                    INK,
                );
            }
        }
        for (name, (pt, inward)) in pins {
            let uno = name.starts_with("uno.");
            let active = hit.as_ref() == Some(&name) || self.pending.as_ref() == Some(&name);
            let color = if active { GOLD } else { rgb(0xd3d6da) };
            if uno {
                painter.line_segment([pt, pt + inward * 18. * z], Stroke::new(2. * z, INK));
            }
            painter.circle(
                pt,
                3.75 * z,
                if connected.contains(name.as_str()) || active {
                    color
                } else {
                    PAPER
                },
                Stroke::new(1.7 * z, color),
            );
            if active {
                painter.circle_stroke(pt, 8.5 * z, Stroke::new(1.5_f32, color));
            }
            let offset = if uno {
                inward * 39.
            } else if inward.x == 0. {
                vec2(14., 0.)
            } else {
                vec2(0., -14.)
            };
            if z >= 0.58 {
                text(
                    &painter,
                    pt + offset * z,
                    Align2::CENTER_CENTER,
                    name.split('.').next_back().unwrap_or_default(),
                    14. * z,
                    rgb(0xbdc1c6),
                );
            }
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.pending = None;
            self.drag = None;
        }
        if response.drag_started()
            && !locked
            && !response.dragged_by(PointerButton::Middle)
            && let Some(id) = body.clone()
            && let Some(pos) = pointer
        {
            if !self.selected.contains(&id) {
                self.select(id.clone(), false)
            }
            self.drag = Some((id, pos - response.drag_delta()));
        }
        if let Some((id, start)) = &self.drag
            && let Some(pos) = pointer
        {
            let shift = (pos - *start) / z;
            let anchor = origin(graph, id)
                + symbol::offset(
                    self.info["components"][id]["kind"]
                        .as_str()
                        .unwrap_or_default(),
                );
            let delta = if self.free {
                shift
            } else {
                ((anchor + shift) / 20.).round() * 20. - anchor
            };
            for name in &self.selected {
                painter.rect_stroke(
                    Rect::from_min_size(center + (origin(graph, name) + delta) * z, size(name) * z),
                    4.,
                    Stroke::new(2_f32, GOLD),
                    StrokeKind::Outside,
                );
            }
            if response.drag_stopped() {
                for name in &self.selected {
                    g["layout"][name] = position(origin(graph, name) + delta, true);
                }
                self.drag = None;
            }
        } else if response.dragged() {
            self.pan += response.drag_delta();
        }
        if !locked && response.clicked() {
            if let Some(pin) = hit {
                if let Some(other) = self.pending.take() {
                    wire(&mut g, &other, &pin)
                } else {
                    self.pending = Some(pin)
                }
            } else if let Some(id) = body {
                if response.double_clicked() {
                    self.edit_part = true;
                }
                self.select(id, ui.input(|i| i.modifiers.shift || i.modifiers.ctrl));
            } else {
                self.selected.clear();
                self.pending = None;
            }
        } else if !locked
            && response.secondary_clicked()
            && let Some(pin) = hit
            && let Some(wires) = g["wires"].as_array_mut()
        {
            wires.retain(|w| w[0] != pin && w[1] != pin);
        }
        if !locked && response.hovered() && !ui.ctx().wants_keyboard_input() {
            if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::A)) {
                self.selected = parts.keys().cloned().collect();
            }
            if ui.input(|i| i.key_pressed(Key::Delete)) {
                for name in &self.selected {
                    if name != "uno" {
                        remove(&mut g, name, None);
                    }
                }
            }
            if ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy))) {
                self.copy = Some((graph.clone(), self.selected.clone()));
            }
            if ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Paste(_)))) {
                self.paste(&mut g);
            }
        }
        if !locked
            && &g != graph
            && let Err(e) = self.apply(graph, g, true)
        {
            self.error = e.to_string();
        }
    }
}
fn size(id: &str) -> Vec2 {
    if id == "uno" {
        vec2(158., 366.)
    } else {
        vec2(146., 86.)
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
        c.add(&mut next, "Resistor", vec2(100., 100.));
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
}
