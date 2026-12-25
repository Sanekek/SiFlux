//! What the selected parts can be set to, below the library, and the labels that are edited in the wiring.
use super::{control::Bound, value::grid, *};
use eframe::egui::text::{CCursor, CCursorRange};

const ROW: f32 = 28.;
const GAP: f32 = 6.;
const SWATCH: f32 = 26.;
/// From this width on, the start and the range of a level fit side by side.
const LEVEL_WIDTH: f32 = 282.;

/// Whether the two states of a part need a row of their own.
fn stacked(component: &Value, width: f32) -> bool {
    let states = control::states(component["kind"].as_str().unwrap_or_default());
    // A letter of 12 points is a little over 7 wide.
    let letters = states.iter().map(|state| state.len()).sum::<usize>() + "Starts".len();
    width < letters as f32 * 7.3 + 70.
}

/// The frame of a value with its usual choices behind the arrow.
fn combo(ui: &mut Ui, r: Rect, shown: &str, options: &[&'static str]) -> Option<&'static str> {
    let arrow = r.right_center() - vec2(12., 0.);
    let button = ui.interact(r.with_min_x(r.right() - 24.), ui.id().with("presets"), Sense::click());
    button.widget_info(|| WidgetInfo::labeled(WidgetType::ComboBox, ui.is_enabled(), "Usual values"));
    let p = ui.painter();
    p.rect(r, 3., FIELD, BUTTON_BORDER, StrokeKind::Inside);
    if button.hovered() || button.has_focus() {
        p.rect_filled(button.rect.shrink(1.), 2., rgb(0x383a3d));
    }
    p.add(Shape::convex_polygon(
        vec![arrow - vec2(4., 2.), arrow + vec2(4., -2.), arrow + vec2(0., 2.)],
        rgb(0x929498),
        Stroke::NONE,
    ));
    let mut chosen = None;
    Popup::menu(&button).anchor(r).width(r.width()).frame(Frame::NONE.fill(FIELD).stroke(SEP)).show(|ui| {
        ui.set_width(r.width() - 2.);
        ui.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical().max_height(300.).show(ui, |ui| {
            for &option in options {
                let (rect, entry) = ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::click());
                if entry.hovered() || option == shown {
                    ui.painter().rect_filled(rect, 0., rgb(0x484a4e));
                }
                text(ui.painter(), rect.left_center() + vec2(10., 0.), Align2::LEFT_CENTER, option, 13., INK);
                if entry.clicked() {
                    chosen = Some(option);
                    ui.close();
                }
            }
        });
    });
    chosen
}

/// What was chosen for the order of the modules of LED matrices.
enum Chain {
    Rows { snake: bool, top: bool },
    Custom,
}

/// The ways to connect the modules of LED matrices, side by side. Regular ones are drawn as the path of the
/// data. They only differ with several rows.
fn orders(ui: &mut Ui, row: Rect, grids: &[Grid]) -> Option<Chain> {
    const CUSTOM: f32 = 66.;
    let p = ui.painter().clone();
    let several: Vec<_> = grids.iter().filter(|grid| grid.size().0 > 1 && grid.full()).collect();
    let width = ((row.width() - CUSTOM) / 4. - 2.).min(34.);
    let start = row.right() - CUSTOM - if several.is_empty() { 0. } else { 4. * (width + 2.) };
    if start - row.left() > 44. {
        p.text(row.left_center(), Align2::LEFT_CENTER, "Order", FontId::monospace(12.), MUTED);
    }
    let mut chosen = None;
    for (i, (snake, top, name, more)) in [
        (false, false, "Straight, up", "Every row starts on the right. The first is at the bottom."),
        (false, true, "Straight, down", "Every row starts on the right. The first is at the top."),
        (true, false, "Snake, up", "Every second row is upside down and runs back. The first is at the bottom."),
        (true, true, "Snake, down", "Every second row is upside down and runs back. The first is at the top."),
    ]
    .into_iter()
    .enumerate()
    .filter(|_| !several.is_empty())
    {
        let corner = pos2(start + i as f32 * (width + 2.), row.center().y - 13.);
        let at = Rect::from_min_size(corner, vec2(width, 26.));
        let res = ui.interact(at, ui.id().with(("order", i)), Sense::click());
        let is_on = |rows: Rows| (rows.snake, rows.top) == (snake, top);
        let on = several.iter().all(|grid| grid.rows().is_some_and(is_on));
        res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), on, name));
        if res.hovered() || res.has_focus() {
            p.rect_filled(at, 2., rgb(0x383a3d));
        }
        if on {
            p.rect_stroke(at, 2., Stroke::new(1_f32, INK), StrokeKind::Inside);
        }
        let ink = if on { INK } else { MUTED };
        let y = if top { -5. } else { 5. };
        let first = [at.center() + vec2(9., y), at.center() + vec2(-9., y)];
        let mut second = [at.center() + vec2(9., -y), at.center() + vec2(-9., -y)];
        if snake {
            second.reverse();
        }
        let faint = ink.gamma_multiply(0.45);
        p.line_segment([first[1], second[0]], Stroke::new(1_f32, faint));
        p.line_segment(first, Stroke::new(1.6_f32, ink));
        p.line_segment(second, Stroke::new(1.6_f32, ink));
        p.circle_filled(first[0], 2.6, ink);
        let back = if snake { -4. } else { 4. };
        for side in [-3., 3.] {
            p.line_segment([second[1], second[1] + vec2(back, side)], Stroke::new(1.6_f32, ink));
        }
        let res = res.on_hover_cursor(CursorIcon::PointingHand);
        if res.on_hover_text(format!("{name}. {more}")).clicked() && !on {
            chosen = Some(Chain::Rows { snake, top });
        }
    }
    let at =
        Rect::from_min_max(pos2(row.right() - CUSTOM, row.center().y - 13.), row.right_center() + vec2(0., 13.));
    let on = grids.iter().all(|grid| grid.rows().is_none());
    let res = ui.interact(at, ui.id().with("custom order"), Sense::click());
    res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), on, "Custom"));
    let hot = res.hovered() || res.has_focus();
    let edge = if on { Stroke::new(1_f32, INK) } else { BUTTON_BORDER };
    p.rect(at, 2., if hot { rgb(0x383a3d) } else { Color32::TRANSPARENT }, edge, StrokeKind::Inside);
    let ink = if on || hot { INK } else { MUTED };
    text(&p, at.center(), Align2::CENTER_CENTER, "Custom…", 12., ink);
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    if res.on_hover_text("Place and turn every module, as they are on your desk.").clicked() {
        chosen = Some(Chain::Custom);
    }
    chosen
}

/// The colors of an LED side by side.
fn colors(ui: &mut Ui, r: Rect, shown: &str, options: &[&'static str]) -> Option<&'static str> {
    let mut chosen = None;
    for (i, &name) in options.iter().enumerate() {
        let at = Rect::from_min_size(r.left_top() + vec2(i as f32 * SWATCH, 1.), vec2(24., 24.));
        let res = ui.interact(at, ui.id().with(name), Sense::click());
        let on = name == shown;
        res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), on, name));
        if res.hovered() || res.has_focus() {
            ui.painter().rect_filled(at, 2., rgb(0x383a3d));
        }
        if on {
            ui.painter().rect_stroke(at, 2., Stroke::new(1_f32, INK), StrokeKind::Inside);
        }
        let tint = symbol::led_tint(Some(&json!({"color":name.to_ascii_lowercase()})));
        ui.painter().circle_filled(at.center(), 6., tint);
        if res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name).clicked() {
            chosen = Some(name);
        }
    }
    chosen
}

/// Numbers look like the value field above them, not like buttons.
fn level_look(ui: &mut Ui) {
    let style = ui.style_mut();
    style.override_font_id = Some(FontId::monospace(12.));
    style.spacing.interact_size.y = 24.;
    style.spacing.button_padding = vec2(4., 2.);
    let widgets = &mut style.visuals.widgets;
    for (look, fill) in [
        (&mut widgets.inactive, FIELD),
        (&mut widgets.hovered, rgb(0x1f2022)),
        (&mut widgets.active, rgb(0x1f2022)),
    ] {
        look.corner_radius = 3.into();
        look.weak_bg_fill = fill;
        look.expansion = 0.;
    }
}

/// Shows above the field `r` what the typed value amounts to. The field itself has no room for it.
fn converted_label(ui: &Ui, r: Rect, field: &Response, kind: &str, typed: &str) {
    let converted = property(kind).filter(|_| field.has_focus()).and_then(|q| q.converted(typed));
    let Some(converted) = converted else { return };
    let p = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, ui.id().with("converted")));
    let galley = p.layout_no_wrap(format!("= {converted}"), FontId::monospace(13.), INK);
    let size = vec2(galley.size().x + 18., 25.);
    let screen = ui.ctx().content_rect().shrink(2.);
    let top = if r.top() - 5. - size.y < screen.top() { r.bottom() + 5. } else { r.top() - 5. - size.y };
    let left = (r.right() - size.x).max(screen.left());
    let label = Rect::from_min_size(pos2(left, top), size);
    p.add(ui.visuals().popup_shadow.as_shape(label, 3.));
    p.rect(label, 3., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
    p.galley(label.center() - galley.size() / 2., galley, INK);
}

fn field(
    ui: &mut Ui,
    r: Rect,
    buf: &mut String,
    kind: &str,
    focus: bool,
    size: f32,
    placeholder: &str,
) -> Response {
    let mut child = pane(ui, r, "quantity");
    let font = FontId::monospace(size);
    let mut output = TextEdit::singleline(buf)
        .char_limit(32)
        .hint_text(placeholder)
        .font(font.clone())
        .desired_width(r.width())
        .min_size(r.size())
        .frame(false)
        .vertical_align(Align::Center)
        .margin(Margin::symmetric(4, 0))
        .show(&mut child);
    if focus {
        output.response.request_focus();
        output
            .state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(buf.chars().count()))));
        output.state.store(ui.ctx(), output.response.id);
    }
    if let Some(unit) = property(kind).and_then(|q| q.implied_unit(buf)) {
        let at = output.galley_pos + vec2(output.galley.size().x, 0.);
        child.painter().text(at, Align2::LEFT_TOP, format!(" {unit}"), font, rgb(0x909297));
    }
    field_hover(child.painter(), r, &output.response);
    output.response
}
impl Canvas {
    pub(super) fn edit_label(&mut self, ui: &mut Ui, g: &mut Value, view: paint::View) {
        if view.bounds.width() <= 8. || view.bounds.height() <= 8. {
            self.inline = None;
            return;
        }
        let Some(mut edit) = self.inline.take() else {
            return;
        };
        let Some(part) = self.diagram.parts.get(&edit.id) else {
            return;
        };
        let area = view.rect(if edit.value { part.value } else { part.name });
        let kind =
            if edit.value { self.info["components"][&edit.id]["kind"].as_str().unwrap_or_default() } else { "" };
        let size =
            vec2((area.width() + 16.).max(if edit.value { 96. } else { 64. }), (area.height() + 8.).max(24.))
                .min(view.bounds.size() - Vec2::splat(4.));
        let r = Rect::from_center_size(area.center(), size);
        let r = Rect::from_min_size(
            r.min.clamp(view.bounds.min + Vec2::splat(2.), view.bounds.max - size - Vec2::splat(2.)),
            size,
        );
        ui.painter().rect(r, 3., FIELD, Stroke::new(1_f32, INK), StrokeKind::Inside);
        let response =
            field(ui, r.shrink(1.), &mut edit.text, kind, edit.focus, (14. * view.z).round().clamp(11., 20.), "");
        converted_label(ui, r, &response, kind, &edit.text);
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        let commit = !edit.focus
            && (response.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)) || response.clicked_elsewhere());
        edit.focus = false;
        self.inline = Some(edit);
        if commit {
            self.finish_fields(g);
        }
    }
    pub fn finish_fields(&mut self, g: &mut Value) -> bool {
        if let Some(edit) = self.inline.take() {
            self.error.clear();
            if edit.value {
                let kind = self.info["components"][&edit.id]["kind"].as_str().unwrap_or_default().to_string();
                self.change_value(g, &kind, &edit.text)
            } else {
                self.rename(g, &edit.id, edit.text.trim())
            }
            return self.error.is_empty();
        }
        if let Some((bound, value)) = self.level.take() {
            self.error.clear();
            self.change_start(g, |start| control::moved(start, bound, value));
            return self.error.is_empty();
        }
        if let Some(text) = self.field.take()
            && let Some((kind, shown)) = self.common()
            && text != shown
        {
            let kind = kind.to_owned();
            self.error.clear();
            self.change_field(g, &kind, &text);
            return self.error.is_empty();
        }
        true
    }
    fn common(&self) -> Option<(&str, String)> {
        let first = &self.info["components"][self.selected.first()?];
        let kind = first["kind"].as_str()?;
        let q = property(kind)?;
        // The order of the modules has its own buttons.
        let shown = |component: &Value| {
            grid(Some(&component["value"])).map_or_else(
                || q.display(component),
                |grid| grid.rows().map_or("Custom".into(), |size| format!("{}x{}", size.rows, size.columns)),
            )
        };
        let mut same = true;
        for id in &self.selected {
            let component = &self.info["components"][id];
            if component["kind"] != kind {
                return None;
            }
            same &= shown(first) == shown(component);
        }
        Some((kind, if same { shown(first) } else { String::new() }))
    }
    /// What is selected, if it is only LED matrices.
    fn grids(&self) -> Vec<Grid> {
        let grids = self.selected.iter().map(|id| grid(Some(&self.info["components"][id]["value"])));
        grids.collect::<Option<_>>().unwrap_or_default()
    }
    /// Where the selected parts start, if they are of one kind, and whether they all start alike.
    fn common_start(&self) -> Option<(&Value, Start, bool)> {
        let first = &self.info["components"][self.selected.first()?];
        let start = control::start(first)?;
        let mut same = true;
        for id in &self.selected {
            let component = &self.info["components"][id];
            if component["kind"] != first["kind"] {
                return None;
            }
            same &= component["control"] == first["control"];
        }
        Some((first, start, same))
    }
    /// The room for the selected parts. It is only there if they can be set to something.
    pub(super) fn properties_height(&self, width: f32) -> f32 {
        let start = match self.common_start() {
            Some((_, Start::Level { .. }, _)) => 1. + f32::from(u8::from(width < LEVEL_WIDTH)),
            Some((component, ..)) => 1. + f32::from(u8::from(stacked(component, width))),
            None if self.common().is_some() => f32::from(u8::from(!self.grids().is_empty())),
            None => return 0.,
        };
        20. + ROW + start * (ROW + GAP)
    }

    /// Sets the value and the start of the selected parts.
    pub(super) fn properties(&mut self, ui: &mut Ui, g: &mut Value) {
        let r = ui.max_rect();
        ui.painter().rect_filled(r, 0., HEADER);
        ui.painter().hline(r.x_range(), r.top() + 0.5, SEP);
        let row = Rect::from_min_max(r.min + vec2(14., 10.), pos2(r.right() - 10., r.top() + 10. + ROW));
        let Some(first) = self.selected.first() else { return };
        let kind = self.info["components"][first]["kind"].as_str().unwrap_or_default().to_owned();
        let name = if self.selected.len() == 1 { first.clone() } else { format!("{} ×", self.selected.len()) };

        let value = self.common().map(|(_, shown)| shown);
        let width = match (&value, kind.as_str()) {
            (None, _) => 0.,
            (_, "LED") => 5. * SWATCH - 2.,
            _ => 112_f32.min(row.width() * 0.6),
        };
        let title = ui.painter().with_clip_rect(row.with_max_x(row.right() - width - 6.));
        let id = title.text(row.left_center(), Align2::LEFT_CENTER, name, FontId::monospace(13.), Color32::WHITE);
        text(&title, pos2(id.right() + 8., row.center().y), Align2::LEFT_CENTER, &kind, 13., MUTED);

        self.start_rows(ui, g, row.translate(vec2(0., ROW + GAP)));
        let grids = self.grids();
        if let Some(first) = grids.first() {
            match orders(ui, row.translate(vec2(0., ROW + GAP)), &grids) {
                Some(Chain::Rows { snake, top }) => {
                    self.change_grids(g, |old| match old.size() {
                        (rows, columns) if old.full() => {
                            Rows { rows: rows as u8, columns: columns as u8, snake, top }.into()
                        }
                        _ => old.clone(),
                    });
                    return;
                }
                Some(Chain::Custom) => self.arranger = Some(arrange::Arranger::new(first)),
                None => {}
            }
        }
        let (Some(shown), Some(q)) = (value, property(&kind)) else { return };
        let rect = row.with_min_x(row.right() - width);
        let change = if kind == "LED" {
            colors(ui, rect, &shown, q.presets).map(str::to_owned)
        } else {
            let mut change = combo(ui, rect, &shown, q.presets).map(str::to_owned);
            let buf = self.field.get_or_insert_with(|| shown.clone());
            let inside = Rect::from_min_max(rect.min + vec2(4., 1.), rect.max - vec2(24., 1.));
            let hint = if shown.is_empty() { "Mixed" } else { q.presets[0] };
            let res = field(ui, inside, buf, &kind, false, 13., hint);
            converted_label(ui, rect, &res, &kind, buf);
            if ui.is_enabled() && res.lost_focus() {
                if change.is_none() && *buf != shown && !ui.input(|i| i.key_pressed(Key::Escape)) {
                    change = Some(buf.clone())
                }
                self.field = None;
            }
            change
        };
        if let Some(s) = change {
            self.change_field(g, &kind, &s)
        }
    }

    /// How the selected parts start, and between which levels they move.
    fn start_rows(&mut self, ui: &mut Ui, g: &mut Value, row: Rect) {
        let Some((component, start, same)) = self.common_start() else { return };
        let kind = component["kind"].as_str().unwrap_or_default();
        let caption = |ui: &Ui, row: Rect, name: &str| {
            let at = row.left_center();
            let label = ui.painter().text(at, Align2::LEFT_CENTER, name, FontId::monospace(12.), MUTED);
            row.with_min_x(label.right() + 8.)
        };
        let Some(level) = Level::of(component) else {
            let states = control::states(kind);
            let shown = same.then_some(start == Start::On(true));
            caption(ui, row, "Starts");
            let stacked = stacked(component, row.width() + 24.);
            let row = if stacked { row.translate(vec2(0., ROW + GAP)) } else { row };
            let mut chosen = None;
            let sides = Layout::right_to_left(Align::Center);
            ui.scope_builder(UiBuilder::new().id_salt("start").max_rect(row).layout(sides), |ui| {
                ui.spacing_mut().button_padding = vec2(if stacked { 4. } else { 8. }, 2.);
                ui.spacing_mut().item_spacing.x = 3.;
                ui.spacing_mut().interact_size.y = 24.;
                for on in [true, false] {
                    let label = RichText::new(states[usize::from(on)]).size(12.);
                    if ui.add(choice(shown == Some(on), label)).clicked() {
                        chosen = Some(on);
                    }
                }
            });
            if let Some(on) = chosen {
                self.change_start(g, |_| Start::On(on));
            }
            return;
        };
        // Both are in one row if there is room, with three fields of the same width.
        let narrow = row.width() + 24. < LEVEL_WIDTH;
        let first = caption(ui, row, "Start");
        let (first, range) = if narrow {
            (first, row.translate(vec2(0., ROW + GAP)))
        } else {
            let width = (first.width() - (first.left() - row.left()) - 16.) / 3.;
            (first.with_max_x(first.left() + width), row.with_min_x(first.left() + width + 8.))
        };
        let limits_at = caption(ui, range, "Range");
        let (min, max) = limits_at.split_left_right_at_fraction(0.5);
        let limits = |a, b| if same { a..=b } else { level.low..=level.high };
        for (bound, rect, value, limits) in [
            (Bound::Start, first, level.start, limits(level.min, level.max)),
            (Bound::Min, min.with_max_x(min.right() - 4.), level.min, limits(level.low, level.max - 1)),
            (Bound::Max, max.with_min_x(max.left() + 4.), level.max, limits(level.min + 1, level.high)),
        ] {
            let editing = self.level.filter(|(edited, _)| *edited == bound).map(|(_, value)| value);
            let mut number = editing.unwrap_or(value);
            let mut field = DragValue::new(&mut number).range(limits).speed(0.5);
            field = if same || editing.is_some() {
                field.suffix(level.suffix())
            } else {
                field.custom_formatter(|_, _| "Mixed".into())
            };
            let id = ui.id().with(("level", bound as u8));
            let look = |ui: &mut Ui| {
                level_look(ui);
                ui.put(rect.shrink2(vec2(0., 2.)), field)
            };
            let res = ui.push_id(id, look).inner.on_hover_text(match bound {
                Bound::Start => "Where the part stands when a run or an analysis starts",
                Bound::Min => "The lowest level its slider reaches",
                Bound::Max => "The highest level its slider reaches",
            });
            if res.changed() {
                self.level = Some((bound, number));
            }
            if res.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.level = None;
            } else if self.level.is_some_and(|(edited, _)| edited == bound) && !res.has_focus() && !res.dragged() {
                self.finish_fields(g);
                return;
            }
        }
    }
}
