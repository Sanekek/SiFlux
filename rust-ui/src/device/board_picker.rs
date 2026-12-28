//! Stage the board, its processor and its settings until the user confirms the switch.
mod illustration;

use crate::{
    App,
    theme::{self, *},
};
use eframe::egui::*;
use embedded_lab::desktop::{Board, Family, Setting, added::Platform, all_boards, wiring_kind};

const WIDTH: f32 = 650.;
const LIST_WIDTH: f32 = 256.;
const HEADER_HEIGHT: f32 = 44.;
const SUBBAR_HEIGHT: f32 = 31.;
const ROW_HEIGHT: f32 = 33.;
const ICON_X: f32 = 24.;
const TEXT_X: f32 = 44.;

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

    fn count(&self) -> String {
        match self.results.len() {
            1 => "1 board".into(),
            n => format!("{n} boards"),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if ui.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(ui.ctx()) {
            return false;
        }
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;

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

        let (header_bar, search, closed, cleared) = self.search_header(ui, id);
        if closed {
            return false;
        }
        // Request focus after creating the field so the toolbar click cannot dismiss it.
        if self.focus {
            search.request_focus();
            self.focus = ui.is_sizing_pass();
        }
        let (filter_changed, open_more) = self.subbar(ui, app.project.graph.is_some());
        if open_more {
            crate::more_boards::open(app, ui.ctx());
            return false;
        }
        if search.changed() || cleared || filter_changed {
            self.filter(app.board().id);
            if cleared || filter_changed {
                search.request_focus();
            }
            reveal = true;
        }
        if step != 0 && !self.results.is_empty() {
            let row = self.row.saturating_add_signed(step).min(self.results.len() - 1);
            if row != self.row {
                self.select(row);
                reveal = true;
            }
        }

        // Paint the count after filtering so it never lags by a frame.
        let count_galley = ui.painter().layout_no_wrap(self.count(), FontId::monospace(11.), rgb(0x7c7f86));
        let count_right = header_bar.right() - 46.;
        ui.painter().galley(
            pos2(count_right - count_galley.size().x, header_bar.center().y - count_galley.size().y / 2.),
            count_galley,
            rgb(0x7c7f86),
        );

        let height = (ui.ctx().content_rect().height() - 180.).clamp(210., 380.);
        let (_, body) = ui.allocate_space(vec2(WIDTH, height));
        let (left, right) = body.split_left_right_at_x(body.left() + LIST_WIDTH);
        let p = ui.painter();
        p.rect_filled(left, 0., PANEL);
        p.rect_filled(right, 0., rgb(0x17181a));
        p.vline(right.left() + 0.5, body.y_range(), Stroke::new(1_f32, rgb(0x2b2d31)));

        let mut list = pane(ui, left, "board-list");
        if let Some(row) = self.list(&mut list, app.board().id, reveal) {
            if row != self.row {
                self.select(row);
            }
            search.request_focus();
        }

        let mut detail = pane(ui, right, "board-detail");
        self.details(&mut detail, app.board().id, &search);

        self.footer(ui, app, apply)
    }

    /// Search-first top bar: icon, borderless input, and clear/close ×.
    fn search_header(&mut self, ui: &mut Ui, id: Id) -> (Rect, Response, bool, bool) {
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, HEADER_HEIGHT), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(bar, CornerRadius { nw: 3, ne: 3, ..Default::default() }, HEADER);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x2e3034)));

        let action_rect = Rect::from_center_size(pos2(bar.right() - 24., bar.center().y), Vec2::splat(24.));
        let has_query = !self.query.is_empty();
        let action_hint = if has_query { "Clear search" } else { "Close (Esc)" };
        let action_res = ui
            .interact(action_rect, id.with(if has_query { "clear" } else { "close" }), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(action_hint);
        action_res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, action_hint));

        let count_reserve =
            p.layout_no_wrap(self.count(), FontId::monospace(11.), rgb(0x7c7f86)).size().x.max(72.);
        let field_rect = Rect::from_min_max(
            pos2(bar.left() + TEXT_X, bar.top() + 7.),
            pos2((action_rect.left() - 22. - count_reserve).max(bar.left() + TEXT_X + 60.), bar.bottom() - 7.),
        );
        let edit = pane(ui, field_rect, "board-search-input").add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .char_limit(256)
                .font(FontId::monospace(13.))
                .hint_text(RichText::new("Search boards or processors…").color(rgb(0x7c7f86)))
                .frame(false)
                .desired_width(field_rect.width())
                .min_size(field_rect.size())
                .vertical_align(Align::Center),
        );

        let icon_hit = ui
            .interact(
                Rect::from_min_max(bar.min, pos2(bar.left() + TEXT_X, bar.bottom())),
                id.with("icon"),
                Sense::CLICK,
            )
            .on_hover_cursor(CursorIcon::Text);
        if icon_hit.clicked() {
            edit.request_focus();
        }
        paint_search_icon(
            &p,
            pos2(bar.left() + ICON_X, bar.center().y),
            if edit.has_focus() { SIM } else { ICON },
        );

        let hot = action_res.hovered() || action_res.has_focus();
        if hot {
            p.rect_filled(action_rect, 2., rgb(0x2b2d31));
        }
        text(&p, action_rect.center(), Align2::CENTER_CENTER, "×", 15., if hot { INK } else { ICON });

        let mut closed = false;
        let mut cleared = false;
        if action_res.clicked() {
            if has_query {
                self.query.clear();
                cleared = true;
            } else {
                closed = true;
            }
        }
        (bar, edit, closed, cleared)
    }

    /// Quiet underline family tabs on the left and `More boards…` on the right.
    fn subbar(&mut self, ui: &mut Ui, has_wiring: bool) -> (bool, bool) {
        let old = self.family;
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, SUBBAR_HEIGHT), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar, 0., PANEL);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x292b2f)));

        let mut x = bar.left() + 16.;
        for family in std::iter::once(None).chain(self.families.iter().copied().map(Some)) {
            let active = self.family == family;
            let label = family.map_or("All", Family::name);
            let text_w = p.layout_no_wrap(label.into(), FontId::monospace(11.5), INK).size().x;
            let rect = Rect::from_min_max(pos2(x, bar.top()), pos2(x + text_w, bar.bottom()));
            let hit = rect.expand2(vec2(4., 0.));
            let res = ui
                .interact(hit, ui.id().with(("family-tab", label)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, active, label));
            if res.has_focus() {
                p.rect_stroke(hit.shrink2(vec2(0., 3.)), 2., BUTTON_BORDER, StrokeKind::Inside);
            }
            let color = if active {
                INK
            } else if res.hovered() || res.has_focus() {
                rgb(0xd0d2d6)
            } else {
                DETAIL
            };
            text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, color);
            if active {
                let line =
                    Rect::from_min_max(pos2(rect.left(), bar.bottom() - 2.), pos2(rect.right(), bar.bottom()));
                p.rect_filled(line, 0., SIM);
            }
            if res.clicked() {
                self.family = family;
            }
            x += text_w + 14.;
        }

        let label = "More boards…";
        let hint = if has_wiring {
            "Add board packages (for code-only sketches)"
        } else {
            "Add board packages from Arduino or a maker link"
        };
        let w = p.layout_no_wrap(label.into(), FontId::monospace(11.), INK).size().x + 14.;
        let rect = Align2::RIGHT_CENTER.anchor_size(pos2(bar.right() - 10., bar.center().y), vec2(w.ceil(), 22.));
        let res = ui
            .interact(rect, ui.id().with("more-boards"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint);
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
        let hot = res.hovered() || res.has_focus();
        if hot {
            p.rect_filled(rect, 2., rgb(0x25272b));
        }
        text(p, rect.center(), Align2::CENTER_CENTER, label, 11., if hot { INK } else { DETAIL });
        (old != self.family, res.clicked())
    }

    fn list(&self, ui: &mut Ui, current: &str, reveal: bool) -> Option<usize> {
        if self.results.is_empty() {
            text(
                ui.painter(),
                ui.available_rect_before_wrap().center(),
                Align2::CENTER_CENTER,
                "No matching boards",
                12.5,
                DETAIL,
            );
            return None;
        }
        let mut clicked = None;
        thin_scroll(ui);
        ScrollArea::vertical().id_salt("models").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.add_space(4.);
            for (row, &(index, _)) in self.results.iter().enumerate() {
                let model = &self.models[index];
                let active = model.variants.iter().any(|p| p.id == current);
                let response = board_row(ui, model.name, self.row == row, active);
                if reveal && self.row == row {
                    response.scroll_to_me_animation(None, style::ScrollAnimation::none());
                }
                if response.clicked() {
                    clicked = Some(row);
                }
            }
            ui.add_space(4.);
        });
        clicked
    }

    fn details(&mut self, ui: &mut Ui, current: &str, search: &Response) {
        let Some(&(index, _)) = self.results.get(self.row) else {
            return;
        };

        thin_scroll(ui);
        let mut area = ScrollArea::vertical().id_salt("details");
        let long = self.models[index].family == Family::Added && self.error.is_empty();
        if long {
            // These can have many settings. Each board starts with its name.
            area = area.id_salt(("details", index));
        }
        area.auto_shrink([false, true]).stick_to_bottom(!long).show(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                let model = &mut self.models[index];
                let settings = model.variants[0].settings().next().is_some();
                illustration::show(ui, model.variants[0], if settings { 96. } else { 123. });
                ui.add_space(12.);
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
                    ui.add(Label::new(RichText::new(&self.error).size(12.).color(Color32::LIGHT_RED)).wrap());
                }
            });
        });
    }

    fn processors(&mut self, ui: &mut Ui, index: usize, current: &str, search: &Response) {
        let model = &self.models[index];
        board_heading(ui, model.name, model.family.name(), None);
        if let Some(platform) = model.variants[0].platform() {
            maker_of(ui, platform);
            return;
        }
        if model.variants.len() == 1 {
            ui.add_space(5.);
            let processor = model.variants[0].processor.replace(" (", " · ").replace(')', "").replace(", ", " · ");
            ui.label(RichText::new(processor).size(11.5).color(DETAIL));
            return;
        }
        ui.add_space(11.);
        let clocks = model.variants.iter().any(|p| p.processor.contains("MHz"));
        let label = if clocks { "Processor and clock" } else { "Processor" };
        ui.label(RichText::new(label).size(11.).color(rgb(0x7c7f86)));
        ui.add_space(5.);
        Frame::NONE.fill(PAPER).stroke(Stroke::new(1_f32, rgb(0x282a2f))).inner_margin(1).corner_radius(3).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                theme::edge_rows(ui, |ui| {
                    let count = model.variants.len();
                    for (v, profile) in model.variants.iter().enumerate() {
                        let label = profile.processor.replace(" (", " · ").replace(')', "").replace(", ", " · ");
                        if variant_row(ui, &label, self.variant == v, profile.id == current, v + 1 < count)
                            .clicked()
                        {
                            self.variant = v;
                            self.error.clear();
                            search.request_focus();
                        }
                    }
                });
            },
        );
    }

    fn footer(&mut self, ui: &mut Ui, app: &mut App, mut apply: bool) -> bool {
        let selected = self.selected();
        let same = selected == Some(app.board());
        let settings = selected.is_some_and(|p| p.id == app.board().id);
        let mut cancel = false;
        let top = ui.cursor().top();
        let frame = Frame::NONE
            .fill(FIELD)
            .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
            .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(WIDTH - 28., 25.), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let label = match (same, settings) {
                        (true, _) => "Done",
                        (_, true) => "Apply settings",
                        _ => "Select board",
                    };
                    let primary_w =
                        (ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.5), INK).size().x + 24.)
                            .ceil()
                            .max(76.);
                    apply |= quiet_button(ui, label, primary_w, selected.is_some(), true).clicked();
                    cancel = quiet_button(ui, "Cancel", 64., true, false).clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 7.;
                        let (dot_rect, _) = ui.allocate_exact_size(vec2(6., 25.), Sense::hover());
                        ui.painter().circle_filled(dot_rect.center(), 3., TEAL);
                        ui.label(RichText::new("Current ·").size(11.5).color(DETAIL));
                        ui.add(
                            Label::new(RichText::new(app.board_name()).size(11.5).color(rgb(0xcfd1d5))).truncate(),
                        )
                        .on_hover_text(app.board_name());
                    });
                });
            });
        ui.painter().hline(frame.response.rect.x_range(), top + 0.5, Stroke::new(1_f32, rgb(0x2b2d31)));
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
}

/// Board name with a quiet family tag and an optional right-aligned Reset link.
fn board_heading(ui: &mut Ui, name: &str, family: &str, reset: Option<&mut bool>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let tag_w =
            (ui.painter().layout_no_wrap(family.into(), FontId::monospace(10.), DETAIL).size().x + 12.).ceil();
        let reset_w = if reset.is_some() {
            (ui.painter().layout_no_wrap("Reset".into(), FontId::monospace(11.), DETAIL).size().x + 10.).ceil()
                + 8.
        } else {
            0.
        };
        let font = FontId::monospace(13.5);
        let max_name_w = (ui.available_width() - tag_w - reset_w - 8.).max(40.);
        let shown = fit_label(ui.painter(), name, &font, max_name_w);
        let elided = shown != name;
        let name_res = ui.label(RichText::new(shown).size(13.5).color(Color32::WHITE));
        if elided {
            name_res.on_hover_text(name);
        }
        let (tag_rect, _) = ui.allocate_exact_size(vec2(tag_w, 18.), Sense::hover());
        ui.painter().rect_filled(tag_rect, 2., rgb(0x23252a));
        text(ui.painter(), tag_rect.center(), Align2::CENTER_CENTER, family, 10., DETAIL);
        if let Some(reset_clicked) = reset {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (r, res) = ui.allocate_exact_size(vec2(reset_w - 8., 20.), Sense::click());
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Reset"));
                let hot = res.hovered() || res.has_focus();
                if hot {
                    ui.painter().rect_filled(r, 2., rgb(0x25272b));
                }
                text(
                    ui.painter(),
                    r.center(),
                    Align2::CENTER_CENTER,
                    "Reset",
                    11.,
                    if hot { INK } else { DETAIL },
                );
                if res
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Back to the standard settings")
                    .clicked()
                {
                    *reset_clicked = true;
                }
            });
        }
    });
}

/// Where the files for an added board come from.
fn maker_of(ui: &mut Ui, platform: &Platform) {
    ui.add_space(4.);
    let from = format!("{} {}", platform.name, platform.version);
    ui.add(Label::new(RichText::new(from).size(11.5).color(DETAIL)).wrap());
}

/// The name of a board that comes with different modules, and what the one of the user has.
fn settings_of(ui: &mut Ui, board: &mut Board) {
    let mut reset = false;
    let changed = board.changed().next().is_some();
    board_heading(ui, board.name, board.family().name(), changed.then_some(&mut reset));
    if reset {
        *board = board.standard();
    }
    if let Some(platform) = board.platform() {
        maker_of(ui, platform);
    }
    ui.add_space(9.);
    let name = |ui: &Ui, setting: Setting| {
        let name = WidgetText::from(RichText::new(setting.name()).monospace().size(11.5).color(DETAIL));
        name.into_galley(ui, Some(TextWrapMode::Truncate), 140., FontId::monospace(11.5))
    };
    let width = board.settings().map(|setting| name(ui, setting).size().x).fold(86., f32::max);
    for setting in board.settings() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            ui.spacing_mut().interact_size.y = 26.;
            let name = name(ui, setting);
            let (place, response) = ui.allocate_exact_size(vec2(width, 26.), Sense::hover());
            if name.elided {
                response.on_hover_text(setting.name());
            }
            ui.painter().galley(place.left_center() - vec2(0., name.size().y / 2.), name, DETAIL);
            dropdown(ui, board, setting);
        });
        ui.add_space(5.);
    }
    if let Some(pins) = board.taken() {
        ui.add_space(3.);
        ui.add(Label::new(RichText::new(pins).size(11.).color(AMBER)).wrap());
    }
    if board.changed().next().is_some() && board.family() != Family::Added {
        ui.add_space(3.);
        let note = "For builds and uploads. The simulator keeps standard settings.";
        ui.add(Label::new(RichText::new(note).size(10.5).color(ICON)).wrap());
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
    let list = ComboBox::from_id_salt(("board-setting", board.id, setting.name()))
        .width(ui.available_width())
        .height(300.)
        .truncate()
        .selected_text(RichText::new(label(chosen)).size(11.5).color(INK));
    let response = theme::drop_down(ui, list, |ui| {
        for choice in board.choices(setting) {
            if theme::option_row(ui, choice == chosen, &label(choice)).clicked()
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

fn board_row(ui: &mut Ui, label: &str, selected: bool, current: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, label));
    if !ui.is_rect_visible(r) {
        return response;
    }
    let p = ui.painter();
    if selected || response.hovered() || response.has_focus() {
        p.rect_filled(r, 0., if selected { HOT } else { rgb(0x222429) });
    }
    if response.has_focus() {
        p.rect_stroke(r, 0., BUTTON_BORDER, StrokeKind::Inside);
    }
    let right_pad = if current { 28. } else { 14. };
    let font = FontId::monospace(12.5);
    let shown = fit_label(p, label, &font, (r.width() - 16. - right_pad).max(20.));
    p.text(
        pos2(r.left() + 16., r.center().y),
        Align2::LEFT_CENTER,
        shown,
        font,
        if selected { Color32::WHITE } else { INK },
    );
    if current {
        p.circle_filled(pos2(r.right() - 16., r.center().y), 3., TEAL);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn variant_row(ui: &mut Ui, label: &str, selected: bool, current: bool, divider: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, selected, label));
    if !ui.is_rect_visible(r) {
        return response;
    }
    if selected || response.hovered() || response.has_focus() {
        theme::fill_row(ui, r, if selected { HOT } else { rgb(0x1d1f24) });
    }
    let p = ui.painter();
    if response.has_focus() {
        p.rect_stroke(r, 0., BUTTON_BORDER, StrokeKind::Inside);
    }
    let center = pos2(r.left() + 15., r.center().y);
    p.circle_stroke(center, 5.2, Stroke::new(1.2_f32, if selected { SIM } else { rgb(0x6e727a) }));
    if selected {
        p.circle_filled(center, 2.5, SIM);
    }
    let right_pad = if current { 26. } else { 10. };
    let font = FontId::monospace(11.5);
    let shown = fit_label(p, label, &font, (r.width() - 30. - right_pad).max(20.));
    p.text(
        pos2(r.left() + 30., r.center().y),
        Align2::LEFT_CENTER,
        shown,
        font,
        if selected { Color32::WHITE } else { rgb(0xcfd1d5) },
    );
    if current {
        p.circle_filled(pos2(r.right() - 14., r.center().y), 3., TEAL);
    }
    if divider {
        p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1_f32, rgb(0x202226)));
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn quiet_button(ui: &mut Ui, label: &str, width: f32, enabled: bool, primary: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut res) = ui.allocate_exact_size(vec2(width, 25.), sense);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let active = enabled && res.is_pointer_button_down_on();
    let (fill, stroke, fg) = if !enabled {
        (rgb(0x1b1d20), Stroke::new(1_f32, rgb(0x2b2d32)), rgb(0x5d6068))
    } else if primary {
        if active {
            (rgb(0x2d3036), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
        } else if hot {
            (rgb(0x33363c), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
        } else {
            (rgb(0x282a2f), Stroke::new(1_f32, rgb(0x45474c)), INK)
        }
    } else if active {
        (rgb(0x26282d), Stroke::new(1_f32, rgb(0x4a4c52)), INK)
    } else if hot {
        (rgb(0x27292e), Stroke::new(1_f32, rgb(0x45474d)), INK)
    } else {
        (rgb(0x1d1f23), Stroke::new(1_f32, rgb(0x2e3035)), rgb(0x9b9fa6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, fg);
    res
}
