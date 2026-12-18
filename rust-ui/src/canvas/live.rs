//! Transient simulation controls. Selection here never edits the saved graph.
use super::*;

mod inspector;
pub(crate) use inspector::{Inspector, PinPrefs};

const FOCUS: Color32 = rgb(0x88bdff);

#[derive(Default)]
pub(super) struct State {
    items: Vec<Item>,
    pub(super) editor: Option<(f32, Vec2)>,
    pub(super) auto_fit: bool,
    pub(super) selected: Option<usize>,
    hovered: Option<usize>,
    pub(super) drag: Option<(usize, Pos2, u16)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Channel {
    Analog,
    Input(u64),
    Output(u64),
}

struct Item {
    id: String,
    kind: String,
    channel: Channel,
    detail: String,
}

impl Item {
    fn list(info: &Value) -> Vec<Self> {
        let panel = &info["interactive"];
        let mut items = Vec::new();
        for group in [&panel["adc"]["controls"], &panel["inputs"], &panel["outputs"]] {
            for (id, entry) in group.as_object().into_iter().flatten() {
                let component = &info["components"][id];
                let kind = component["kind"].as_str().unwrap_or_default();
                let (channel, pin) = if let Some(pin) = entry.as_u64() {
                    (Channel::Output(pin), format!("{}{pin}", super::digital_prefix(info)))
                } else if let Some(pin) = entry["pin"].as_u64() {
                    (Channel::Input(pin), format!("{}{pin}", super::digital_prefix(info)))
                } else {
                    // Only name ADC pins on a shared net. A divider can have
                    // controls on other nets, so the plan's mask isn't enough.
                    let mut pins = Vec::new();
                    for net in panel["adc"]["nets"].as_array().into_iter().flatten() {
                        let ends = net.as_array().into_iter().flatten().filter_map(Value::as_str);
                        if ends.clone().any(|p| p.split_once('.').is_some_and(|(part, _)| part == id)) {
                            pins.extend(
                                ends.filter_map(|p| p.strip_prefix("uno."))
                                    .filter(|p| p.starts_with('A') || p.starts_with("GPIO")),
                            );
                        }
                    }
                    (Channel::Analog, if pins.is_empty() { "ADC network".into() } else { pins.join(", ") })
                };
                let value = property(kind).map(|p| p.display(component)).unwrap_or_default();
                let detail = if value.is_empty() { pin } else { format!("{pin} · {value}") };
                items.push(Self { id: id.clone(), kind: kind.into(), channel, detail });
            }
        }
        items
    }

    fn slider(&self) -> bool {
        self.channel == Channel::Analog && matches!(self.kind.as_str(), "Potentiometer" | "Photoresistor")
    }

    fn on(&self, sample: Sample) -> bool {
        matches!(self.channel, Channel::Output(n) if driven_high(sample, n))
    }

    fn status(&self, sample: Sample, contacts: &Contacts) -> String {
        let closed = match self.channel {
            Channel::Output(pin) => {
                return if sample.outputs & (1 << pin) == 0 {
                    "Undriven"
                } else if self.on(sample) {
                    "On · HIGH"
                } else {
                    "Off · LOW"
                }
                .into();
            }
            Channel::Input(pin) => contacts.closed(pin),
            Channel::Analog if self.slider() => {
                let value = contacts.adc.get(&self.id).copied().unwrap_or(500);
                return format!("{}%", value as f32 / 10.);
            }
            Channel::Analog => contacts.adc.get(&self.id) == Some(&1000),
        };
        match (self.kind.as_str(), closed) {
            ("Photoresistor", true) => "Light",
            ("Photoresistor", false) => "Dark",
            ("Potentiometer", true) => "LOW",
            ("Potentiometer", false) => "HIGH",
            (_, true) => "Closed",
            (_, false) => "Open",
        }
        .into()
    }

    fn hint(&self) -> &'static str {
        match self.kind.as_str() {
            "Potentiometer" if self.slider() => "Drag horizontally to move wiper",
            "Photoresistor" if self.slider() => "Drag to adjust relative light",
            "Pushbutton" => "Hold to press · Shift-click to latch or release",
            "Buzzer" => "Sounds on HIGH · volume in the bottom bar",
            "LED" | "Diode" => "Qualitative indication of digital output",
            _ => "Click the symbol to toggle",
        }
    }

    fn press(&self, inputs: &Value, contacts: &mut Contacts, shift: bool) {
        match self.channel {
            Channel::Input(_) => contacts.press(&inputs[&self.id], shift),
            Channel::Analog if !self.slider() => contacts.press_adc(&self.id, shift || self.kind != "Pushbutton"),
            _ => (),
        }
    }
}

impl Canvas {
    pub fn begin_live(&mut self, contacts: &mut Contacts) {
        if self.live.editor.is_none() {
            self.live.editor = Some((self.zoom, self.pan));
            self.live.auto_fit = true;
            self.inspector.begin_live();
            self.live.items = Item::list(&self.info);

            for item in self.live.items.iter().filter(|item| item.slider()) {
                contacts.adc.entry(item.id.clone()).or_insert(500);
            }
        }
    }
    pub(super) fn live_toolbar(&mut self, ui: &mut Ui, contacts: &mut Contacts) -> Rect {
        self.begin_live(contacts);
        let r = ui.max_rect();
        let mut bar =
            pane(ui, Rect::from_min_max(r.min + vec2(6., 5.), r.right_top() + vec2(-6., 38.)), "live-bar");
        bar.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding.x = 6.;
            if ui.button("Pins").on_hover_text("Open Pin inspector").clicked() {
                self.show_inspector = true;
            }
            if ui.button(if contacts.paused { "Resume" } else { "Pause" }).clicked() {
                contacts.paused = !contacts.paused;
            }
            if ui.button("Restart").clicked() {
                contacts.restart = true;
            }
            if ui.button(if r.width() < 382. { "Fit" } else { "Reset view" }).clicked() {
                self.live.auto_fit = true;
            }
        });
        let board = Rect::from_min_max(r.min + vec2(0., 40.), r.max);
        if self.live.auto_fit && board.is_positive() && self.live.drag.is_none() {
            let parts = self.diagram.parts.values().fold(Rect::NOTHING, |r, part| r.union(part.body()));
            let scene = self.routes.paths.iter().flatten().fold(parts, |r, &pt| r.union(Rect::from_pos(pt)));
            if scene.is_positive() {
                let fit = view_fit(board);
                let margin = (board.height() * 0.1).clamp(10., 44.);
                let zoom = ((board.width() - margin).max(40.) / scene.width())
                    .min((board.height() - margin).max(40.) / scene.height())
                    .min(2.5);
                self.zoom = zoom / fit;
                self.pan = (pos2(400., 205.) - scene.center()) * zoom;
            }
        }
        board
    }

    pub(super) fn live_controls(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        view: &paint::View,
        contacts: &mut Contacts,
    ) {
        let (pos, down, pressed, mods, pan, cancel) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
                i.modifiers,
                i.key_down(Key::Space) || i.pointer.middle_down(),
                i.key_pressed(Key::Escape) || !i.focused,
            )
        });
        let state = &mut self.live;
        if !self.inspector_visible {
            state.hovered = None;
        }

        if !ui.is_enabled() || cancel {
            state.drag = None;
            contacts.release();
        } else if let Some(pt) = pos {
            let local = view.local(pt);
            if !pan
                && (response.hovered() || response.is_pointer_button_down_on())
                && view.bounds.contains(pt)
                && let Some(id) = self.diagram.body(local)
                && let Some(index) = state.items.iter().position(|item| item.id == id)
            {
                state.hovered = Some(index);
                let item = &state.items[index];
                let symbol = self.diagram.parts[&id].bounds.contains(local);
                ui.ctx().set_cursor_icon(if symbol && item.slider() {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::PointingHand
                });
                if pressed && (response.is_pointer_button_down_on() || response.clicked()) {
                    state.selected = Some(index);
                    self.inspector.reveal_part(&id);
                    if !symbol {
                        self.show_inspector = true;
                    }
                    if symbol && item.slider() {
                        state.drag = Some((index, pt, *contacts.adc.entry(id.clone()).or_insert(500)));
                    } else if symbol {
                        item.press(&self.info["interactive"]["inputs"], contacts, mods.shift);
                    }
                }
            }
            if let Some((index, start, initial)) = state.drag {
                let value = (initial as f32 + (pt.x - start.x) * 5.).round().clamp(0., 1000.) as u16;
                contacts.adc.insert(state.items[index].id.clone(), value);
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
        }
        if !down || pos.is_none() {
            state.drag = None;
        }
    }
}

impl State {
    fn focus(&self) -> Option<usize> {
        self.drag.map(|(index, ..)| index).or(self.hovered).or(self.selected)
    }
}

#[derive(Default)]
struct Action {
    selected: bool,
    locate: bool,
}

impl Item {
    fn card(&self, ui: &mut Ui, sample: Sample, contacts: &mut Contacts, info: &Value) -> InnerResponse<Action> {
        Frame::NONE.fill(rgb(0x23262b)).stroke(SEP).corner_radius(7).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.;
            ui.spacing_mut().interact_size.y = 24.;
            let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
            let select = ui
                .interact(header, ui.id().with("center"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("Click to center {} at the current zoom\n{}", self.id, self.hint()));
            let p = ui.painter();
            let icon = header.left_center() + vec2(17., 0.);
            p.rect_filled(Rect::from_center_size(icon, Vec2::splat(34.)), 5., FIELD);
            let state = paint::symbol_state(
                &info["components"][&self.id],
                &info["interactive"],
                &self.id,
                Some((sample, contacts)),
            );
            symbol::draw(p, icon, &self.kind, 0.40, 0, state);
            let label = p.with_clip_rect(header.intersect(ui.clip_rect()));
            let at = header.left_center() + vec2(42., 0.);
            label.text(
                at - vec2(0., 9.),
                Align2::LEFT_CENTER,
                &self.kind,
                FontId::proportional(15.5),
                if select.hovered() || select.has_focus() { FOCUS } else { INK },
            );
            let detail = format!("{} · {}", self.id, self.detail);
            let line = label.layout_no_wrap(detail.clone(), FontId::monospace(12.), MUTED);
            if line.size().x <= header.right() - at.x {
                label.galley(at + vec2(0., 10. - line.size().y / 2.), line, MUTED);
            } else {
                ui.label(RichText::new(detail).size(12.).color(MUTED));
            }
            let mut action = Action { selected: select.clicked(), locate: select.clicked() };
            if self.slider() {
                let position = contacts.adc.entry(self.id.clone()).or_insert(500);
                let mut pct = *position as f64 / 10.;
                ui.horizontal(|ui| {
                    ui.label(if self.kind == "Potentiometer" { "Wiper" } else { "Light" });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let field = ui.add(
                            DragValue::new(&mut pct).speed(0.1).fixed_decimals(1).range(0.0..=100.0).suffix("%"),
                        );
                        action.selected |= field.changed() || field.has_focus() || field.dragged();
                    });
                });
                ui.spacing_mut().slider_width = ui.available_width();
                ui.spacing_mut().slider_rail_height = 4.;
                ui.spacing_mut().interact_size.y = 16.;
                ui.visuals_mut().selection.bg_fill = FOCUS;
                let slider = ui.add(
                    Slider::new(&mut pct, 0.0..=100.0)
                        .step_by(0.1)
                        .show_value(false)
                        .trailing_fill(true)
                        .handle_shape(style::HandleShape::Circle),
                );
                action.selected |= slider.changed() || slider.dragged() || slider.clicked();
                *position = (pct * 10.).round() as u16;
            } else {
                let status = self.status(sample, contacts);
                ui.horizontal(|ui| {
                    let color = if self.on(sample) || status == "Closed" { TEAL } else { INK };
                    ui.colored_label(color, &status);
                    if !matches!(self.channel, Channel::Output(_)) {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let toggle = match (self.kind.as_str(), status.as_str()) {
                                ("Pushbutton", "Closed") => "Release",
                                ("Pushbutton", _) => "Latch",
                                ("Switch", "Closed") => "Open",
                                ("Switch", _) => "Close",
                                _ => "Toggle",
                            };
                            if ui.button(toggle).clicked() {
                                self.press(&info["interactive"]["inputs"], contacts, true);
                                action.selected = true;
                            }
                        });
                    }
                });
            }
            action
        })
    }
}

impl Canvas {
    pub(super) fn live_overlay(&self, p: &Painter, view: paint::View, sample: Sample, contacts: &Contacts) {
        let active = self.live.focus();
        for (index, item) in self.live.items.iter().enumerate() {
            let Some(part) = self.diagram.parts.get(&item.id) else { continue };
            let body = view.rect(part.body()).expand(5.);
            if active != Some(index) {
                if !matches!(item.channel, Channel::Output(_)) {
                    let r = view.rect(part.bounds).expand(3.);
                    for (corner, sign) in [(r.left_top(), 1.), (r.right_bottom(), -1.)] {
                        p.line_segment([corner, corner + Vec2::X * 6. * sign], Stroke::new(1.5_f32, FOCUS));
                        p.line_segment([corner, corner + Vec2::Y * 6. * sign], Stroke::new(1.5_f32, FOCUS));
                    }
                }
                continue;
            }
            let value = item.status(sample, contacts);
            if !body.intersects(view.bounds) {
                continue;
            }
            p.rect(body, 5., FOCUS.gamma_multiply(0.08), Stroke::new(2_f32, FOCUS), StrokeKind::Outside);
            let label = p.layout_no_wrap(format!("{}  {value}", item.id), FontId::monospace(13.), INK);
            let size = label.size() + vec2(18., 10.);
            let gap = size * 0.5 + Vec2::splat(8.);
            let candidates = [
                body.center_bottom() + vec2(0., gap.y),
                body.center_top() - vec2(0., gap.y),
                body.right_center() + vec2(gap.x, 0.),
                body.left_center() - vec2(gap.x, 0.),
                body.left_top() - gap,
                body.right_top() + vec2(gap.x, -gap.y),
                body.left_bottom() + vec2(-gap.x, gap.y),
                body.right_bottom() + gap,
            ];
            // Crowded nets still have a readout in the inspector.
            for center in candidates {
                let rect = Rect::from_center_size(center, size);
                if view.bounds.contains_rect(rect)
                    && !self.diagram.parts.values().any(|part| rect.intersects(view.rect(part.body()).expand(3.)))
                    && !self.routes.paths.iter().any(|path| {
                        path.windows(2).any(|pair| {
                            rect.intersects(
                                Rect::from_two_pos(view.point(pair[0]), view.point(pair[1])).expand(2.),
                            )
                        })
                    })
                {
                    p.rect(rect, 5., rgb(0x22354b), Stroke::new(1_f32, FOCUS), StrokeKind::Inside);
                    p.galley(rect.min + vec2(9., 5.), label, INK);
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
