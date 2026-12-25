//! Stage the board, its processor and its settings until the user confirms the switch.
mod illustration;

use crate::{
    App,
    theme::{self, *},
};
use eframe::egui::*;
use embedded_lab::desktop::{Board, Family, Setting, added::Platform, all_boards, wiring_kind};

struct Model {
    name: &'static str,
    family: Family,
    /// With the settings that were picked here.
    variants: Vec<Board>,
}

pub struct Picker {
    models: Vec<Model>,
    families: Vec<Family>,
    /// Shows only this one.
    family: Option<Family>,
    query: String,
    // Model index and suggested variant, preferring the active profile when it matches.
    results: Vec<(usize, usize)>,
    row: usize,
    variant: usize,
    focus: bool,
    error: String,
}

fn normalize(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

impl Picker {
    pub fn new(app: &App) -> Self {
        let mut models: Vec<Model> = Vec::new();
        let mut families = Vec::new();
        let current = app.board();
        for p in all_boards() {
            let p = if p.id == current.id { current } else { p };
            if app.project.graph.is_some() && wiring_kind(p.id).is_none() {
                continue;
            }
            if !families.contains(&p.family()) {
                families.push(p.family());
            }
            // Boards with one name are the same board, unless others made them.
            let own = p.family() != Family::Added;
            if let Some(model) = models.iter_mut().find(|m| own && m.name == p.name && m.family == p.family()) {
                model.variants.push(p);
            } else {
                models.push(Model { name: p.name, family: p.family(), variants: vec![p] });
            }
        }
        let mut picker = Self {
            models,
            families,
            family: None,
            query: String::new(),
            results: Vec::new(),
            row: 0,
            variant: 0,
            focus: true,
            error: String::new(),
        };
        picker.filter(current.id);
        if let Some(index) =
            picker.results.iter().position(|&(i, v)| picker.models[i].variants[v].id == current.id)
        {
            picker.row = index;
            picker.variant = picker.results[index].1;
        }
        picker
    }

    /// Shows only the boards of one platform.
    pub fn of(app: &App, platform: &Platform) -> Self {
        let mut picker = Self::new(app);
        picker.family = Some(Family::Added);
        picker.query.clone_from(&platform.name);
        picker.filter(app.board().id);
        picker
    }

    fn filter(&mut self, current: &str) {
        let terms: Vec<_> = self.query.split_whitespace().map(normalize).collect();
        self.results.clear();
        for (i, model) in self.models.iter().enumerate() {
            if self.family.is_some_and(|family| family != model.family) {
                continue;
            }
            let matches = |p: &Board| {
                let maker = p.platform().map_or("", |platform| &platform.name);
                let fields = [p.name, p.family().name(), p.processor, p.id, maker].map(normalize);
                terms.iter().all(|term| fields.iter().any(|s| s.contains(term)))
            };
            let mut hits = model.variants.iter().enumerate().filter(|(_, p)| matches(p));
            if let Some((first, _)) = hits.next() {
                let variant = hits.find(|(_, p)| p.id == current).map_or(first, |(v, _)| v);
                self.results.push((i, variant));
            }
        }
        // Prefer a board name match (Mega) over a processor substring (ATmega).
        self.results.sort_by_key(|&(i, _)| {
            let name = normalize(self.models[i].name);
            terms.iter().filter(|term| !name.contains(*term)).count()
        });
        self.select(0);
    }

    fn select(&mut self, row: usize) {
        self.row = row;
        self.variant = self.results.get(row).map_or(0, |&(_, variant)| variant);
        self.error.clear();
    }

    fn selected(&self) -> Option<Board> {
        let &(i, _) = self.results.get(self.row)?;
        self.models[i].variants.get(self.variant).copied()
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if ui.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(ui.ctx()) {
            return false;
        }
        ui.set_width(658.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        if header(ui) {
            return false;
        }
        let id = ui.make_persistent_id("board-search");
        // Its first pass only measures, and scrolling then would add to that of the next one.
        let mut reveal = self.focus && !ui.is_sizing_pass();
        let mut step = 0;
        let mut apply = false;
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                step = i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
                apply = i.consume_key(Modifiers::NONE, Key::Enter);
            });
        }
        let search = Frame::NONE
            .inner_margin(Margin::symmetric(14, 13))
            .show(ui, |ui| {
                search_field(
                    ui,
                    id,
                    &mut self.query,
                    "Search boards or processors…",
                    vec2(ui.available_width(), 36.),
                )
            })
            .inner;
        // Request focus after creating the field so the toolbar click cannot dismiss it.
        if self.focus {
            search.request_focus();
            self.focus = ui.is_sizing_pass();
        }
        if search.changed() {
            self.filter(app.board().id);
            reveal = true;
        }
        if self.query.is_empty() {
            text(
                ui.painter(),
                search.rect.right_center() - vec2(12., 0.),
                Align2::RIGHT_CENTER,
                &format!("{} boards", self.results.len()),
                11.,
                MUTED,
            );
        }
        let height = (ui.ctx().content_rect().height() - 182.).clamp(200., 396.);
        let (_, body) = ui.allocate_space(vec2(ui.available_width(), height));
        let (left, right) = body.split_left_right_at_x(body.left() + 282.);
        let mut place = left.shrink2(vec2(8., 9.));
        // An added board has no wiring.
        if app.project.graph.is_none() {
            let more = Rect::from_min_max(pos2(place.left(), place.bottom() - 32.), place.max);
            let button = pane(ui, more, "more-boards")
                .add_sized(more.size(), Button::new(RichText::new("More boards…").size(12.).color(MUTED)));
            if button.clicked() {
                crate::more_boards::open(app, ui.ctx());
                return false;
            }
            place.max.y = more.top() - 8.;
        }
        let mut list = pane(ui, place, "board-list");
        if self.filters(&mut list) {
            self.filter(app.board().id);
            search.request_focus();
            reveal = true;
        }
        if step != 0 && !self.results.is_empty() {
            let row = self.row.saturating_add_signed(step).min(self.results.len() - 1);
            if row != self.row {
                self.select(row);
                reveal = true;
            }
        }
        list.add_space(8.);
        if let Some(row) = self.list(&mut list, app.board().id, reveal) {
            if row != self.row {
                self.select(row);
            }
            search.request_focus();
        }
        let p = ui.painter();
        p.rect_filled(right, 0., rgb(0x18191b));
        p.hline(body.x_range(), body.top() + 0.5, SEP);
        p.vline(right.left() + 0.5, body.y_range(), SEP);
        p.hline(body.x_range(), body.bottom() - 0.5, SEP);
        let mut detail = pane(ui, right.shrink2(vec2(18., 14.)), "board-detail");
        self.details(&mut detail, app.board().id, &search);
        self.footer(ui, app, apply)
    }

    fn details(&mut self, ui: &mut Ui, current: &str, search: &Response) {
        let Some(&(index, _)) = self.results.get(self.row) else {
            return;
        };

        let mut area = ScrollArea::vertical().id_salt("details");
        let long = self.models[index].family == Family::Added && self.error.is_empty();
        if long {
            // These can have many settings. Each board starts with its name.
            area = area.id_salt(("details", index));
        }
        area.auto_shrink([false, true]).stick_to_bottom(!long).show(ui, |ui| {
            let model = &mut self.models[index];
            let settings = model.variants[0].settings().next().is_some();
            illustration::show(ui, model.variants[0], if settings { 96. } else { 123. });
            ui.add_space(13.);
            if settings {
                let before = model.variants[0];
                settings_of(ui, &mut model.variants[0]);
                if model.variants[0] != before {
                    // Enter applies again.
                    search.request_focus();
                }
            } else {
                self.processors(ui, index, current, search);
            }
            if !self.error.is_empty() {
                ui.add_space(9.);
                ui.colored_label(Color32::LIGHT_RED, &self.error);
            }
        });
    }

    fn processors(&mut self, ui: &mut Ui, index: usize, current: &str, search: &Response) {
        let model = &self.models[index];
        ui.label(RichText::new(model.name).size(15.).color(INK));
        if let Some(platform) = model.variants[0].platform() {
            maker_of(ui, platform);
            return;
        }
        if model.variants.len() == 1 {
            ui.add_space(5.);
            ui.colored_label(MUTED, model.family.name());
            return;
        }
        ui.add_space(12.);
        let clocks = model.variants.iter().any(|p| p.processor.contains("MHz"));
        let label = if clocks { "Processor and clock" } else { "Processor" };
        ui.label(RichText::new(label).size(12.).color(MUTED));
        ui.add_space(5.);
        for (v, profile) in model.variants.iter().enumerate() {
            let label = profile.processor.replace(" (", " · ").replace(')', "").replace(", ", " · ");
            if row_button(ui, &label, self.variant == v, profile.id == current, true).clicked() {
                self.variant = v;
                self.error.clear();
                search.request_focus();
            }
        }
    }

    fn footer(&mut self, ui: &mut Ui, app: &mut App, mut apply: bool) -> bool {
        let selected = self.selected();
        let same = selected == Some(app.board());
        let settings = selected.is_some_and(|p| p.id == app.board().id);
        let mut cancel = false;
        Frame::NONE.inner_margin(Margin::symmetric(14, 13)).show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                apply |= ui
                    .add_enabled_ui(selected.is_some(), |ui| {
                        let label = match (same, settings) {
                            (true, _) => "Done",
                            (_, true) => "Apply settings",
                            _ => "Select board",
                        };
                        dialog_button(ui, label, 122., true, INK).clicked()
                    })
                    .inner;
                cancel = dialog_button(ui, "Cancel", 74., false, MUTED).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new("Current ·").size(12.).color(MUTED));
                    ui.add(Label::new(RichText::new(app.board_name()).size(12.)).truncate())
                        .on_hover_text(app.board_name());
                });
            });
        });
        if cancel {
            return false;
        }
        if apply && let Some(profile) = selected {
            if same {
                return false;
            }
            match app.select_board(profile) {
                Ok(()) => return false,
                Err(e) => self.error = e.to_string(),
            }
        }
        true
    }

    fn filters(&mut self, ui: &mut Ui) -> bool {
        let old = self.family;
        Frame::NONE.fill(PAPER).corner_radius(2).inner_margin(3).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2., 2.);
                ui.spacing_mut().interact_size.y = 25.;
                ui.spacing_mut().button_padding = vec2(7., 3.);
                for family in std::iter::once(None).chain(self.families.iter().copied().map(Some)) {
                    let active = self.family == family;
                    let button = Button::new(
                        RichText::new(family.map_or("All", Family::name)).size(12.).color(if active {
                            INK
                        } else {
                            MUTED
                        }),
                    )
                    .selected(active)
                    .corner_radius(2);
                    let button = if active { button.fill(rgb(0x343539)) } else { button };
                    if ui.add(button).clicked() {
                        self.family = family;
                    }
                }
            });
        });
        old != self.family
    }

    fn list(&self, ui: &mut Ui, current: &str, reveal: bool) -> Option<usize> {
        if self.results.is_empty() {
            text(
                ui.painter(),
                ui.available_rect_before_wrap().center(),
                Align2::CENTER_CENTER,
                "No matching boards",
                13.,
                MUTED,
            );
            return None;
        }
        let mut clicked = None;
        ui.spacing_mut().scroll = style::ScrollStyle::solid();
        ui.spacing_mut().scroll.bar_width = 5.;
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_fill = rgb(0x48494c);
        widgets.hovered.bg_fill = rgb(0x696b70);
        widgets.active.bg_fill = rgb(0x85888e);
        ScrollArea::vertical().id_salt("models").auto_shrink([false, false]).show(ui, |ui| {
            for (row, &(index, _)) in self.results.iter().enumerate() {
                let model = &self.models[index];
                let active = model.variants.iter().any(|p| p.id == current);
                let response = row_button(ui, model.name, self.row == row, active, false);
                if reveal && self.row == row {
                    response.scroll_to_me_animation(None, style::ScrollAnimation::none());
                }
                if response.clicked() {
                    clicked = Some(row);
                }
            }
        });
        clicked
    }
}

/// Where the files for an added board come from.
fn maker_of(ui: &mut Ui, platform: &Platform) {
    ui.add_space(5.);
    let from = format!("{} {}", platform.name, platform.version);
    ui.add(Label::new(RichText::new(from).size(12.).color(MUTED)).wrap());
}

/// The name of a board that comes with different modules, and what the one of the user has.
fn settings_of(ui: &mut Ui, board: &mut Board) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(board.name).size(15.).color(INK));
        if board.changed().next().is_some() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let reset = Button::new(RichText::new("Reset").size(12.).color(MUTED)).frame(false);
                if ui.add(reset).on_hover_text("Back to the standard settings").clicked() {
                    *board = board.standard();
                }
            });
        }
    });
    if let Some(platform) = board.platform() {
        maker_of(ui, platform);
        ui.add_space(4.);
    }
    ui.add_space(6.);
    let name = |ui: &Ui, setting: Setting| {
        let name = WidgetText::from(RichText::new(setting.name()).monospace().size(12.).color(MUTED));
        name.into_galley(ui, Some(TextWrapMode::Truncate), 150., FontId::monospace(12.))
    };
    let width = board.settings().map(|setting| name(ui, setting).size().x).fold(88., f32::max);
    for setting in board.settings() {
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 27.;
            let name = name(ui, setting);
            let (place, response) = ui.allocate_exact_size(vec2(width, 27.), Sense::hover());
            if name.elided {
                response.on_hover_text(setting.name());
            }
            ui.painter().galley(place.left_center() - vec2(0., name.size().y / 2.), name, MUTED);
            dropdown(ui, board, setting);
        });
        ui.add_space(4.);
    }
    ui.add_space(4.);
    if let Some(pins) = board.taken() {
        ui.label(RichText::new(pins).size(11.).color(AMBER));
        ui.add_space(4.);
    }
    if board.changed().next().is_some() && board.family() != Family::Added {
        let note = "For builds and uploads. The simulator keeps standard settings.";
        ui.label(RichText::new(note).size(11.).color(MUTED));
    }
}

fn dropdown(ui: &mut Ui, board: &mut Board, setting: Setting) {
    let Some(chosen) = board.chosen(setting) else { return };
    let changed = board.changed().any(|(other, _)| other == setting);
    if changed {
        let widgets = &mut ui.visuals_mut().widgets;
        for widget in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            widget.bg_stroke = CHANGED_BORDER;
        }
    }
    let label = |choice: embedded_lab::desktop::Choice| match choice.hint {
        "" => choice.label.to_owned(),
        hint => format!("{} · {hint}", choice.label),
    };
    let response = ComboBox::from_id_salt(("board-setting", board.id, setting.name()))
        .width(ui.available_width())
        .height(300.)
        .truncate()
        .selected_text(RichText::new(label(chosen)).size(12.).color(INK))
        .show_ui(ui, |ui| {
            for choice in board.choices(setting) {
                let row = theme::choice(choice == chosen, RichText::new(label(choice)).size(12.));
                if ui.add(row).clicked()
                    && let Some(next) = board.with(setting, choice.id)
                {
                    *board = next;
                }
            }
        })
        .response;
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::ComboBox, true, format!("{}: {}", setting.name(), chosen.label))
    });
    response.on_hover_text(setting.help());
}

fn header(ui: &mut Ui) -> bool {
    let r = dialog_header(ui, ui.available_width(), 42.);
    let p = ui.painter();
    let c = r.left_center() + vec2(24., 0.);
    let stroke = Stroke::new(1.3_f32, MUTED);
    p.rect_stroke(Rect::from_center_size(c, vec2(16., 12.)), 1., stroke, StrokeKind::Middle);
    p.rect_filled(Rect::from_center_size(c - vec2(7., 0.), vec2(5., 5.)), 0., MUTED);
    for x in [-2., 1., 4.] {
        for y in [-3., 3.] {
            p.circle_filled(c + vec2(x, y), 0.8, MUTED);
        }
    }
    text(p, c + vec2(19., 0.), Align2::LEFT_CENTER, "Select board", 13., INK);
    let close = Rect::from_center_size(r.right_center() - vec2(22., 0.), Vec2::splat(26.));
    let response = ui.interact(close, ui.id().with("close-board"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Close"));
    if response.hovered() || response.has_focus() {
        p.rect(close, 2., BORDER, BUTTON_BORDER, StrokeKind::Inside);
    }
    for d in [vec2(4., 4.), vec2(4., -4.)] {
        p.line_segment([close.center() - d, close.center() + d], stroke);
    }
    response.on_hover_text("Close (Esc)").clicked()
}

fn row_button(ui: &mut Ui, label: &str, selected: bool, current: bool, radio: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::click());
    let kind = if radio { WidgetType::RadioButton } else { WidgetType::SelectableLabel };
    response.widget_info(|| WidgetInfo::selected(kind, true, selected, label));
    if !ui.is_rect_visible(r) {
        return response;
    }
    let p = ui.painter();
    if selected || response.hovered() || response.has_focus() {
        p.rect_filled(r, 2., if selected { rgb(0x313337) } else { rgb(0x292a2d) });
    }
    let c = r.left_center();
    if radio {
        let center = c + vec2(15., 0.);
        p.circle_stroke(center, 5.5, Stroke::new(1_f32, if selected { INK } else { MUTED }));
        if selected {
            p.circle_filled(center, 3., INK);
        }
    } else if selected {
        p.rect_filled(Rect::from_center_size(c + vec2(1., 0.), vec2(2., r.height())), 1., rgb(0xc9cbd0));
    }
    let x = if radio { 30. } else { 10. };
    text(
        p,
        c + vec2(x, 0.),
        Align2::LEFT_CENTER,
        label,
        if radio { 12. } else { 13. },
        if selected { Color32::WHITE } else { INK },
    );
    if current {
        let v = r.right_center() - vec2(17., 0.);
        p.add(Shape::line(
            vec![v - vec2(5., 0.), v + vec2(-1., 3.), v + vec2(5., -4.)],
            Stroke::new(1.3_f32, MUTED),
        ));
    }
    response
}
