//! Canvas viewport camera, hints, pin-plan formatting and signal-highlight queries.
use super::*;

/// Camera motion: immediate 1:1 tracking for continuous touchpad/pinch input,
/// and a short, crisp glide for discrete mouse-wheel notches.
#[derive(Default)]
pub(super) struct SmoothCamera {
    pan: Vec2,
    zoom: f32,
    anchor: Pos2,
    direct_pan: Vec2,
    direct_zoom: f32,
    direct_anchor: Pos2,
}

impl SmoothCamera {
    pub(super) fn clear(&mut self) {
        self.pan = Vec2::ZERO;
        self.zoom = 0.;
        self.direct_pan = Vec2::ZERO;
        self.direct_zoom = 0.;
    }

    fn apply_zoom_at(
        log_delta: f32,
        anchor: Pos2,
        bounds: Rect,
        fit: f32,
        zoom_range: &std::ops::RangeInclusive<f32>,
        zoom: &mut f32,
        pan: &mut Vec2,
    ) -> bool {
        let prev_z = (*zoom * fit).min(2.5);
        let next_zoom = (*zoom * log_delta.exp()).clamp(*zoom_range.start(), *zoom_range.end());
        let next_z = (next_zoom * fit).min(2.5);
        if prev_z > 0. {
            *pan += (anchor - bounds.center() - *pan) * (1. - next_z / prev_z);
        }
        let changed = (next_zoom - *zoom).abs() >= f32::EPSILON;
        *zoom = next_zoom;
        changed
    }

    fn queue_wheel_zoom(&mut self, dz: f32, pos: Pos2) {
        if self.zoom != 0. && self.zoom.signum() != dz.signum() {
            // Cancel leftover momentum immediately when reversing direction.
            self.zoom = 0.;
        } else if self.zoom != 0. && (pos - self.anchor).length_sq() > 24. * 24. {
            // Finish the prior small glide at its own anchor so re-anchoring never slides sideways.
            self.direct_zoom += std::mem::take(&mut self.zoom);
            self.direct_anchor = self.anchor;
        }
        self.zoom += dz;
        self.anchor = pos;
    }

    /// Reads wheel, touchpad and pinch events while hovering `pos`.
    /// Returns true if any camera input arrived this frame.
    pub(super) fn take_input(&mut self, ui: &Ui, pos: Pos2) -> bool {
        let mut moved = false;
        let zoom_mod = ui.ctx().options(|o| o.input_options.zoom_modifier);
        let horiz_mod = ui.ctx().options(|o| o.input_options.horizontal_scroll_modifier);
        ui.input(|i| {
            for event in &i.events {
                match *event {
                    Event::MouseWheel { unit, delta, modifiers } => {
                        if delta == Vec2::ZERO {
                            continue;
                        }
                        moved = true;
                        let is_zoom = modifiers.matches_any(zoom_mod)
                            || modifiers.ctrl
                            || i.modifiers.matches_any(zoom_mod)
                            || i.modifiers.ctrl;
                        let is_horiz = modifiers.matches_any(horiz_mod) || i.modifiers.matches_any(horiz_mod);
                        match unit {
                            MouseWheelUnit::Point => {
                                if is_zoom {
                                    // Ctrl/Cmd + two-finger scroll zooms 1:1 immediately.
                                    let amount = if delta.y != 0. { delta.y } else { delta.x };
                                    self.zoom = 0.;
                                    self.direct_zoom += amount / 180.;
                                    self.direct_anchor = pos;
                                } else {
                                    // Two-finger touchpad scroll pans 1:1 immediately in 2D.
                                    self.zoom = 0.;
                                    self.pan = Vec2::ZERO;
                                    self.direct_pan += delta;
                                }
                            }
                            MouseWheelUnit::Line => {
                                if is_horiz && !is_zoom {
                                    let dx = (delta.x + delta.y) * crate::theme::LINE_SCROLL_SPEED;
                                    if self.pan.x * dx < 0. {
                                        self.pan.x = 0.;
                                    }
                                    self.pan.x += dx;
                                } else {
                                    if delta.y != 0. {
                                        self.queue_wheel_zoom(delta.y * 0.16, pos);
                                    }
                                    if delta.x != 0. {
                                        let dx = delta.x * crate::theme::LINE_SCROLL_SPEED;
                                        if self.pan.x * dx < 0. {
                                            self.pan.x = 0.;
                                        }
                                        self.pan.x += dx;
                                    }
                                }
                            }
                            MouseWheelUnit::Page => {
                                if is_horiz && !is_zoom {
                                    let dx = (delta.x + delta.y) * crate::theme::LINE_SCROLL_SPEED * 3.;
                                    if self.pan.x * dx < 0. {
                                        self.pan.x = 0.;
                                    }
                                    self.pan.x += dx;
                                } else if delta.y != 0. {
                                    self.queue_wheel_zoom(delta.y * 0.5, pos);
                                }
                            }
                        }
                    }
                    Event::Zoom(factor) if factor > 0. && (factor - 1.).abs() > f32::EPSILON => {
                        moved = true;
                        // Native touchpad pinch zooms 1:1 immediately around the pointer.
                        self.zoom = 0.;
                        self.direct_zoom += factor.ln();
                        self.direct_anchor = pos;
                    }
                    _ => {}
                }
            }
        });
        moved
    }

    /// Applies direct touchpad/pinch motion and advances smooth wheel glide.
    pub(super) fn advance(
        &mut self,
        ui: &Ui,
        bounds: Rect,
        fit: f32,
        zoom_range: std::ops::RangeInclusive<f32>,
        zoom: &mut f32,
        pan: &mut Vec2,
    ) {
        if self.direct_pan != Vec2::ZERO {
            *pan += std::mem::take(&mut self.direct_pan);
        }
        if self.direct_zoom != 0. {
            let dz = std::mem::take(&mut self.direct_zoom);
            Self::apply_zoom_at(dz, self.direct_anchor, bounds, fit, &zoom_range, zoom, pan);
        }
        if self.pan == Vec2::ZERO && self.zoom == 0. {
            return;
        }
        let dt = ui.input(|i| i.stable_dt).clamp(0., 0.05);
        let t = eframe::egui::emath::exponential_smooth_factor(0.90, 0.055, dt);
        if self.pan != Vec2::ZERO {
            let step = if self.pan.length_sq() < 0.25 * 0.25 {
                std::mem::take(&mut self.pan)
            } else {
                let s = self.pan * t;
                self.pan -= s;
                s
            };
            *pan += step;
        }
        if self.zoom != 0. {
            let step = if self.zoom.abs() < 0.001 {
                std::mem::take(&mut self.zoom)
            } else {
                let s = self.zoom * t;
                self.zoom -= s;
                s
            };
            if !Self::apply_zoom_at(step, self.anchor, bounds, fit, &zoom_range, zoom, pan) {
                self.zoom = 0.;
            }
        }
        if self.pan != Vec2::ZERO || self.zoom != 0. {
            ui.ctx().request_repaint();
        }
    }
}

impl Canvas {
    pub(super) fn hint(&self, ctx: &Context) -> String {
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
        String::new()
    }
    pub(super) fn model_notes(&self) -> Vec<&'static str> {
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
    pub(super) fn pin_plan(&self) -> String {
        self.format_pin_plan(false)
    }
    pub(super) fn format_pin_plan(&self, detailed: bool) -> String {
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
    pub(super) fn context_note(&self, ui: &Ui, p: &Painter, bounds: Rect) {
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
    pub(super) fn fit_scene(&mut self, bounds: Rect, limit: f32) {
        let scene = self.diagram.area(&self.routes);
        if scene.is_positive() {
            let margin = (bounds.height() * 0.1).clamp(10., 44.);
            let z = ((bounds.width() - margin).max(40.) / scene.width())
                .min((bounds.height() - margin).max(40.) / scene.height())
                .min(limit);
            self.zoom = z / view_fit(bounds);
            self.pan = (pos2(400., 205.) - scene.center()) * z;
            self.camera.clear();
        }
    }
    /// Whether all parts and wires are in sight.
    pub(super) fn shows_whole(&self, bounds: Rect) -> bool {
        let z = (self.zoom * view_fit(bounds)).min(2.5);
        let view = paint::View { bounds, z, zero: bounds.center() + self.pan - vec2(400., 205.) * z };
        self.diagram.parts.is_empty() || bounds.contains_rect(view.rect(self.diagram.area(&self.routes)))
    }
    pub(super) fn view(&mut self, ui: &Ui, bounds: Rect, res: &Response) -> paint::View {
        let fit = view_fit(bounds);
        if std::mem::take(&mut self.keep_whole) && self.live.editor.is_none() && !self.shows_whole(bounds) {
            self.zoom = 0.;
        }
        if self.zoom == 0. {
            self.fit_scene(bounds, 1.1);
        }
        let center = pos2(400., 205.);
        if self.gesture.is_none()
            && self.live.drag.is_none()
            && (!res.ctx.is_using_pointer() || self.live.editor.is_none())
            && let Some(pos) = res.hover_pos()
            && self.camera.take_input(ui, pos)
        {
            self.live.auto_fit = false;
        }
        let min_zoom = 0.12_f32.min(self.zoom);
        self.camera.advance(ui, bounds, fit, min_zoom..=(2.5 / fit), &mut self.zoom, &mut self.pan);
        let mut z = (self.zoom * fit).min(2.5);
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
                self.camera.clear();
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
        if let Some(area) = self.checks.take_focus_area() {
            self.live.auto_fit = false;
            let padded = area.expand2(vec2(90., 70.));
            let fit_z = (bounds.width() * 0.72 / padded.width().max(1.))
                .min(bounds.height() * 0.72 / padded.height().max(1.))
                .clamp(0.35, 1.35);
            z = fit_z;
            self.zoom = z / fit;
            self.pan = (center - area.center()) * z;
            self.camera.clear();
        }
        if let Some(at) = self.inspector.locate.take() {
            self.live.auto_fit = false;
            self.pan = (center - at) * z;
            self.camera.clear();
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
    pub(super) fn signal(&self, from: Vec<String>) -> BTreeSet<String> {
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
    pub(super) fn passed(&self, pin: &str) -> Option<String> {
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
    pub(super) fn called_signal(&self) -> BTreeSet<String> {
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
}
