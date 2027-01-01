//! Browse names, dates and whether there is a circuit. Read a project through the locked book on explicit
//! activation.
use crate::{
    App, Book, Dialog,
    libraries::catalog::MONTHS,
    project::{
        folder,
        store::{self, FolderKind, Listed},
    },
    shell::view_switch::{code_icon, wiring_icon},
    theme::*,
};
use eframe::egui::*;
use std::{
    cmp::Reverse,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const WIDTH: f32 = 540.;
const ROW_HEIGHT: f32 = 36.;
/// Left rail for leading icons and text across search, list and footer.
const ICON_X: f32 = 24.;
const TEXT_X: f32 = 44.;
/// Everything but the rows, with room around the window.
const AROUND: f32 = 240.;
const DAY: Duration = Duration::from_secs(86_400);

pub struct Picker {
    location: String,
    local: Sketches,
    other: Option<OtherFolder>,
    /// Set when the user picks a single sketch folder directly; opened on the next frame.
    direct: Option<(Book, String)>,
    pending: Option<folder::Request>,
    focus: bool,
}

struct OtherFolder {
    book: Book,
    sketches: Sketches,
    location: String,
}

#[derive(Default)]
struct Sketches {
    /// In the order on screen.
    all: Vec<Listed>,
    query: String,
    /// Only sketches with or without a circuit.
    circuit: Option<bool>,
    by_name: bool,
    selected: usize,
    clicked_at: Option<f64>,
    error: String,
}

/// What the user did in the list.
struct Choice {
    name: Option<String>,
    open: bool,
    close: bool,
}

impl App {
    pub fn open_menu(&mut self) {
        let mut picker = Picker {
            location: self.book.location().map(|p| p.display().to_string()).unwrap_or_else(|e| e.to_string()),
            local: Sketches::default(),
            other: None,
            direct: None,
            pending: None,
            focus: true,
        };
        match self.book.list() {
            Ok(all) => picker.local = Sketches::new(all),
            Err(e) => picker.local.error = format!("Cannot list sketches. {e}"),
        }
        self.dialog = Some(Dialog::Open(Box::new(picker)));
    }
}

impl Picker {
    pub(crate) fn selected_folder(&mut self, selection: folder::Selection) {
        self.pending = None;
        self.focus = true;
        let path = match selection {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(message) => {
                self.local.error = message.into();
                return;
            }
        };
        match store::detect_folder(&path) {
            Ok(FolderKind::Sketch { book, name }) => {
                self.local.error.clear();
                self.direct = Some((book, name));
            }
            Ok(FolderKind::Book(book)) => match book.list() {
                Ok(all) => {
                    self.local.error.clear();
                    let location = book.location().unwrap_or(path).display().to_string();
                    self.other = Some(OtherFolder { book, sketches: Sketches::new(all), location });
                }
                Err(e) => self.local.error = format!("Cannot read this sketchbook. {e}"),
            },
            Err(e) => self.local.error = format!("Cannot read this sketchbook. {e}"),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if let Some(request) = &self.pending {
            match request.result.try_recv() {
                Ok(result) => self.selected_folder(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if waiting(ui) || escape {
                        self.selected_folder(Ok(None));
                        ui.ctx().request_repaint();
                    }
                    return true;
                }
                Err(_) => self.selected_folder(Err("Folder chooser stopped unexpectedly.")),
            }
        } else if escape {
            return false;
        }
        if let Some((book, name)) = self.direct.take() {
            match book.open(&name) {
                Ok(mut project) => {
                    let _ = app.book.hydrate(&mut project);
                    let folder = (!book.same(&app.book)).then(|| book.location().ok()).flatten();
                    app.choose_in(project, true, folder);
                    return false;
                }
                Err(e) => {
                    self.local.error = format!("Cannot open {name}. {e}");
                    self.focus = true;
                }
            }
        }
        let external = self.other.is_some();
        let focus = std::mem::replace(&mut self.focus, ui.is_sizing_pass());
        let (book, sketches, location) = if let Some(other) = &mut self.other {
            (&other.book, &mut other.sketches, &other.location)
        } else {
            (&app.book, &mut self.local, &self.location)
        };
        let is_current_book = if external {
            app.sketch_book.as_ref().is_some_and(|b| b.same(book))
        } else {
            app.sketch_book.is_none()
        };
        let current = (app.saved && is_current_book).then_some(app.project.name.as_str());
        let (choice, back_from_banner) = sketches.show(ui, current, focus, external);
        if choice.close {
            return false;
        }
        let (switch_folder, open) = footer(ui, &sketches.error, location, "Open", external, choice.name.is_some());
        if back_from_banner || switch_folder {
            if external {
                self.other = None;
            } else {
                match folder::choose(ui.ctx().clone(), "Choose a sketch or sketchbook folder") {
                    Ok(request) => self.pending = Some(request),
                    Err(e) => self.local.error = format!("Cannot start folder chooser. {e}"),
                }
            }
            self.focus = true;
            ui.ctx().request_discard("Changed sketchbook");
            return true;
        }
        if (choice.open || open)
            && let Some(name) = choice.name
        {
            match book.open(&name) {
                Ok(mut project) => {
                    if external {
                        let _ = app.book.hydrate(&mut project);
                    }
                    let folder = (external && !book.same(&app.book)).then(|| book.location().ok()).flatten();
                    app.choose_in(project, true, folder);
                    return false;
                }
                Err(e) => {
                    sketches.error = format!("Cannot open {name}. {e}");
                    self.focus = true;
                }
            }
        }
        true
    }
}

/// A folder in thin lines, like the other icons here.
fn folder_icon(p: &Painter, c: Pos2, color: Color32) {
    let outline =
        [vec2(-6.5, 5.), vec2(-6.5, -5.), vec2(-2., -5.), vec2(-0.5, -3.), vec2(6.5, -3.), vec2(6.5, 5.)];
    p.add(Shape::closed_line(outline.map(|d| c + d).into(), Stroke::new(1.3_f32, color)));
}

/// Up and down arrows for the sort toggle.
fn sort_icon(p: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3_f32, color);
    p.line_segment([c + vec2(-2.5, -4.), c + vec2(-2.5, 4.)], stroke);
    p.add(Shape::line(vec![c + vec2(-4.5, 2.), c + vec2(-2.5, 4.), c + vec2(-0.5, 2.)], stroke));
    p.line_segment([c + vec2(2.5, 4.), c + vec2(2.5, -4.)], stroke);
    p.add(Shape::line(vec![c + vec2(0.5, -2.), c + vec2(2.5, -4.), c + vec2(4.5, -2.)], stroke));
}

/// A tiny return arrow shown on the active row.
fn return_icon(p: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3_f32, color);
    p.add(Shape::line(vec![c + vec2(3.5, -3.5), c + vec2(3.5, 1.5), c + vec2(-3.5, 1.5)], stroke));
    p.add(Shape::line(vec![c + vec2(-1.2, -0.8), c + vec2(-3.5, 1.5), c + vec2(-1.2, 3.8)], stroke));
}

/// Shown while the system asks for a folder. Returns whether the user cancelled that.
fn waiting(ui: &mut Ui) -> bool {
    let header = dialog_header(ui, WIDTH, 42.);
    let p = ui.painter();
    let c = header.left_center();
    folder_icon(p, c + vec2(ICON_X, 0.), MUTED);
    text(p, c + vec2(TEXT_X, 0.), Align2::LEFT_CENTER, "Open folder", 13., INK);
    Frame::NONE
        .inner_margin(14)
        .show(ui, |ui| {
            ui.label("Choose a sketch or sketchbook folder in the system dialog.");
            ui.add_space(14.);
            dialog_footer(ui, |ui| dialog_button(ui, "Cancel", 74., false, MUTED).clicked())
        })
        .inner
}

/// Banner shown while browsing another sketchbook folder.
fn copy_banner(ui: &mut Ui) -> bool {
    let mut back = false;
    let frame = Frame::NONE
        .fill(rgb(0x1e2330))
        .inner_margin(Margin { left: 16, right: 12, top: 6, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(WIDTH - 28.);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Other folder · Saves directly to this folder").size(11.5).color(rgb(0xb9c7e6)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    back = quiet_button(ui, "← Sketchbook", "Back to your own sketches", true).clicked();
                });
            });
        });
    ui.painter().hline(
        frame.response.rect.x_range(),
        frame.response.rect.bottom() - 0.5,
        Stroke::new(1_f32, rgb(0x2e374b)),
    );
    back
}

fn footer(ui: &mut Ui, error: &str, location: &str, action: &str, external: bool, enabled: bool) -> (bool, bool) {
    let mut switch_folder = false;
    let mut open = false;
    let top = ui.cursor().top();
    let frame = Frame::NONE
        .fill(FIELD)
        .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
        .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_width(WIDTH - 28.);
            if !error.is_empty() {
                ui.add(Label::new(RichText::new(error).size(12.).color(Color32::LIGHT_RED)).wrap());
                ui.add_space(8.);
            }
            let (row_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
            let open_rect = Align2::RIGHT_CENTER.anchor_size(row_rect.right_center(), vec2(62., 24.));
            open = open_button(ui, open_rect, action, enabled).clicked();

            let (switch_label, switch_hint) = if external {
                ("← Sketchbook", "Back to your own sketches")
            } else {
                ("Other folder…", "Open a sketch or sketchbook from another folder")
            };
            let p = ui.painter();
            let switch_text_w = p.layout_no_wrap(switch_label.into(), FontId::monospace(11.), INK).size().x;
            let switch_w = (switch_text_w + 16.).ceil();

            // Folder icon sits on the same ICON_X rail as search and list icons.
            let icon_center = pos2(row_rect.left() + (ICON_X - 16.), row_rect.center().y);
            folder_icon(p, icon_center, DETAIL);

            let path_start = row_rect.left() + (TEXT_X - 16.) - 4.;
            let max_path_w = (open_rect.left() - 12. - switch_w - 10. - path_start).max(40.);
            let path_font = FontId::monospace(11.5);
            let shown_path = fit_label(p, location, &path_font, max_path_w);
            let path_galley = p.layout_no_wrap(shown_path, path_font, DETAIL);
            let path_rect = Rect::from_min_size(
                pos2(path_start, row_rect.center().y - path_galley.size().y / 2.),
                path_galley.size(),
            );
            p.galley(path_rect.min, path_galley, DETAIL);
            let path_res = ui.interact(
                Rect::from_min_max(
                    pos2(row_rect.left(), row_rect.top()),
                    pos2(path_rect.right(), row_rect.bottom()),
                ),
                ui.id().with("sketchbook-path"),
                Sense::hover(),
            );
            path_res.on_hover_text(location);

            let switch_rect = Align2::LEFT_CENTER
                .anchor_size(pos2(path_rect.right() + 10., row_rect.center().y), vec2(switch_w, 22.));
            let mut switch_ui = pane(ui, switch_rect, "switch-folder");
            switch_folder = quiet_button(&mut switch_ui, switch_label, switch_hint, false).clicked();
        });
    ui.painter().hline(frame.response.rect.x_range(), top + 0.5, Stroke::new(1_f32, rgb(0x2b2d31)));
    (switch_folder, open)
}

/// Quiet compact Open / Open copy button matching the footer tone.
fn open_button(ui: &mut Ui, rect: Rect, label: &str, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let mut res = ui.interact(rect, ui.id().with(("picker-open", label)), sense);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hovered = enabled && (res.hovered() || res.has_focus());
    let active = enabled && res.is_pointer_button_down_on();
    let (fill, stroke, fg) = if !enabled {
        (rgb(0x1b1d20), Stroke::new(1_f32, rgb(0x2b2d32)), rgb(0x5d6068))
    } else if active {
        (rgb(0x292b30), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
    } else if hovered {
        (rgb(0x2e3036), Stroke::new(1_f32, rgb(0x4e5057)), Color32::WHITE)
    } else {
        (rgb(0x232529), Stroke::new(1_f32, rgb(0x3a3c41)), rgb(0xcfd1d5))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 12., fg);
    res
}

/// Quiet secondary action button (`Other folder…` / `← Sketchbook`).
fn quiet_button(ui: &mut Ui, label: &str, hint: &str, tinted: bool) -> Response {
    let font = FontId::monospace(11.);
    let text_w = ui.painter().layout_no_wrap(label.into(), font, INK).size().x;
    let (rect, res) = ui.allocate_exact_size(vec2((text_w + 16.).ceil(), 22.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let hot = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = match (tinted, hot) {
        (true, true) => (rgb(0x2c364d), Stroke::new(1_f32, SIM), Color32::WHITE),
        (true, false) => (rgb(0x242c3f), Stroke::new(1_f32, rgb(0x3c4a6b)), SIM),
        (false, true) => (rgb(0x27292e), Stroke::new(1_f32, rgb(0x45474d)), INK),
        (false, false) => (rgb(0x1d1f23), Stroke::new(1_f32, rgb(0x2e3035)), rgb(0x9b9fa6)),
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11., fg);
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint)
}

impl Sketches {
    fn new(all: Vec<Listed>) -> Self {
        let mut sketches = Self { all, ..Default::default() };
        sketches.sort();
        sketches
    }

    fn sort(&mut self) {
        // Names come first in both cases, so that equal dates have a fixed order.
        self.all.sort_by_cached_key(|sketch| (sketch.name.to_ascii_lowercase(), sketch.name.clone()));
        if !self.by_name {
            self.all.sort_by_key(|sketch| Reverse(sketch.edited));
        }
    }

    /// The places in `all` of what the search and the filter leave.
    fn found(&self) -> Vec<usize> {
        let query = self.query.trim().to_ascii_lowercase();
        let shown = |sketch: &Listed| {
            self.circuit.is_none_or(|circuit| circuit == sketch.circuit)
                && sketch.name.to_ascii_lowercase().contains(&query)
        };
        (0..self.all.len()).filter(|&index| shown(&self.all[index])).collect()
    }

    fn count(&self) -> String {
        let all = self.all.len();
        if self.circuit.is_some() || !self.query.trim().is_empty() {
            format!("{} of {all}", self.found().len())
        } else if all == 1 {
            "1 sketch".into()
        } else {
            format!("{all} sketches")
        }
    }

    fn show(&mut self, ui: &mut Ui, current: Option<&str>, focus: bool, copy: bool) -> (Choice, bool) {
        let id = ui.make_persistent_id(("sketch-search", copy));
        if focus {
            ui.memory_mut(|m| m.request_focus(id));
        }
        // Keep the caret in place while moving the list selection.
        let mut open = false;
        let mut step = 0;
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                step = i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
                open = i.consume_key(Modifiers::NONE, Key::Enter);
            });
        }
        let (header_bar, search, close, cleared) = self.search_header(ui, id, copy);
        let back_from_banner = if copy { copy_banner(ui) } else { false };
        let filter_changed = self.filter_bar(ui);
        if filter_changed || cleared {
            search.request_focus();
        }
        // Paint the match count after search and filters update so it never lags by a frame.
        let count_galley = ui.painter().layout_no_wrap(self.count(), FontId::monospace(11.), rgb(0x7c7f86));
        let count_right = header_bar.right() - 46.;
        ui.painter().galley(
            pos2(count_right - count_galley.size().x, header_bar.center().y - count_galley.size().y / 2.),
            count_galley,
            rgb(0x7c7f86),
        );
        let changed = filter_changed || cleared || search.changed();
        let found = self.found();
        let old = self.selected;
        if changed {
            self.selected = 0;
        }
        self.selected = self.selected.saturating_add_signed(step).min(found.len().saturating_sub(1));
        let reveal = focus || changed || old != self.selected;
        if !self.all.is_empty() && (changed || old != self.selected) {
            self.error.clear();
        }
        // egui counts clicks across widgets. Only two clicks on the same row should open it.
        let previous = self.clicked_at;
        if reveal || ui.input(|i| i.pointer.primary_clicked()) {
            self.clicked_at = None;
        }
        // Keep the controls in place while filtering, even with zero matches.
        let room = ((ui.ctx().content_rect().height() - AROUND) / ROW_HEIGHT).floor().clamp(3., 8.);
        let height = (self.all.len() as f32).clamp(3., room) * ROW_HEIGHT;
        Frame::NONE.fill(PANEL).inner_margin(Margin::symmetric(0, 4)).show(ui, |ui| {
            ui.set_width(WIDTH);
            if found.is_empty() {
                let message = if !self.all.is_empty() {
                    "No matching sketches"
                } else if self.error.is_empty() {
                    "No saved sketches here yet"
                } else {
                    "Sketchbook unavailable"
                };
                let (r, _) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::hover());
                text(ui.painter(), r.center(), Align2::CENTER_CENTER, message, 12.5, DETAIL);
                return;
            }
            thin_scroll(ui);
            ScrollArea::vertical()
                .id_salt(("sketches", copy))
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    let now = SystemTime::now();
                    for (index, &place) in found.iter().enumerate() {
                        let sketch = &self.all[place];
                        let selected = index == self.selected;
                        let row = sketch_row(ui, sketch, now, selected, current == Some(&sketch.name));
                        if selected && reveal {
                            row.scroll_to_me_animation(None, style::ScrollAnimation::none());
                        }
                        if row.clicked() {
                            self.selected = index;
                            self.error.clear();
                            search.request_focus();
                            let now = ui.input(|i| i.time);
                            let delay = ui.ctx().options(|o| o.input_options.max_double_click_delay);
                            open |= selected && previous.is_some_and(|last| now - last < delay);
                            self.clicked_at = Some(now);
                        }
                    }
                });
        });
        (
            Choice { name: found.get(self.selected).map(|&place| self.all[place].name.clone()), open, close },
            back_from_banner,
        )
    }

    /// Top search bar: search icon, borderless input, and clear/close ×.
    fn search_header(&mut self, ui: &mut Ui, id: Id, copy: bool) -> (Rect, Response, bool, bool) {
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, 46.), Sense::hover());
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
            pos2(bar.left() + TEXT_X, bar.top() + 8.),
            pos2((action_rect.left() - 22. - count_reserve).max(bar.left() + TEXT_X + 60.), bar.bottom() - 8.),
        );
        let hint = if copy { "Search sketches…" } else { "Open sketch…" };
        let edit = pane(ui, field_rect, "picker-search").add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .char_limit(256)
                .font(FontId::monospace(13.5))
                .hint_text(RichText::new(hint).color(rgb(0x7c7f86)))
                .frame(false)
                .desired_width(field_rect.width())
                .min_size(field_rect.size())
                .vertical_align(Align::Center),
        );

        let icon_hit = ui
            .interact(
                Rect::from_min_max(bar.min, pos2(bar.left() + TEXT_X, bar.bottom())),
                id.with("icon"),
                Sense::click(),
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

        let action_hot = action_res.hovered() || action_res.has_focus();
        if action_hot {
            p.rect_filled(action_rect, 2., rgb(0x2b2d31));
        }
        text(&p, action_rect.center(), Align2::CENTER_CENTER, "×", 15., if action_hot { INK } else { ICON });

        let mut close = false;
        let mut cleared = false;
        if action_res.clicked() {
            if has_query {
                self.query.clear();
                cleared = true;
            } else {
                close = true;
            }
        }
        (bar, edit, close, cleared)
    }

    /// Quiet underline tabs for filtering and a clickable sort button on the right.
    fn filter_bar(&mut self, ui: &mut Ui) -> bool {
        let (circuit, by_name) = (self.circuit, self.by_name);
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, 32.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar, 0., PANEL);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x292b2f)));

        let mut x = bar.left() + 16.;
        for (kind, label) in [(None, "All"), (Some(true), "Circuit"), (Some(false), "Code only")] {
            let active = self.circuit == kind;
            let text_w = p.layout_no_wrap(label.into(), FontId::monospace(11.5), INK).size().x;
            let rect = Rect::from_min_max(pos2(x, bar.top()), pos2(x + text_w, bar.bottom()));
            let res = ui
                .interact(rect.expand2(vec2(4., 0.)), ui.id().with(("filter-tab", label)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, active, label));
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
                self.circuit = kind;
            }
            x += text_w + 16.;
        }

        let (sort_label, sort_hint) =
            if self.by_name { ("Name", "Show the last edited first") } else { ("Recent", "Sort by name") };
        let sort_w = p.layout_no_wrap(sort_label.into(), FontId::monospace(11.5), INK).size().x + 28.;
        let sort_rect =
            Align2::RIGHT_CENTER.anchor_size(pos2(bar.right() - 12., bar.center().y), vec2(sort_w, 22.));
        let sort_res = ui
            .interact(sort_rect, ui.id().with("picker-sort"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(sort_hint);
        sort_res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, format!("Sort: {sort_label}")));
        let sort_hot = sort_res.hovered() || sort_res.has_focus();
        if sort_hot {
            p.rect(sort_rect, 2., rgb(0x25272b), Stroke::new(1_f32, BORDER), StrokeKind::Inside);
        }
        let sort_fg = if sort_hot { INK } else { DETAIL };
        sort_icon(p, pos2(sort_rect.left() + 12., sort_rect.center().y), sort_fg);
        text(
            p,
            pos2(sort_rect.left() + 22., sort_rect.center().y),
            Align2::LEFT_CENTER,
            sort_label,
            11.5,
            sort_fg,
        );
        if sort_res.clicked() {
            self.by_name = !self.by_name;
        }
        if by_name != self.by_name {
            self.sort();
        }
        (circuit, by_name) != (self.circuit, self.by_name)
    }
}

fn sketch_row(ui: &mut Ui, sketch: &Listed, now: SystemTime, selected: bool, current: bool) -> Response {
    let (r, row) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click() - Sense::FOCUSABLE);
    if !ui.is_rect_visible(r) {
        return row;
    }
    let kind = if sketch.circuit { "Circuit and code" } else { "Code only" };
    row.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, format!("{}, {kind}", sketch.name))
    });
    let p = ui.painter();
    if selected || row.hovered() {
        p.rect_filled(r, 0., if selected { HOT } else { rgb(0x23252a) });
    }
    let icon = if sketch.circuit { wiring_icon } else { code_icon };
    icon(p, pos2(r.left() + ICON_X, r.center().y), Stroke::new(1.35_f32, if selected { SIM } else { ICON }));

    if selected {
        return_icon(p, pos2(r.right() - 20., r.center().y), SIM);
    }
    let time_str = sketch.edited.map(|edited| ago(edited, now)).unwrap_or_default();
    let time_color = if selected { rgb(0xb7c8e6) } else { rgb(0x7f848c) };
    let time_rect = p.text(
        pos2(r.right() - 36., r.center().y),
        Align2::RIGHT_CENTER,
        time_str,
        FontId::monospace(11.5),
        time_color,
    );

    let pill_text = p.layout_no_wrap("Current".into(), FontId::monospace(10.5), TEAL);
    let pill_w = pill_text.size().x + 22.;
    let taken = if current { pill_w + 9. } else { 0. };
    let start = pos2(r.left() + TEXT_X, r.center().y);
    let font = FontId::monospace(13.);
    let label = fit_label(p, &sketch.name, &font, (time_rect.left() - 12. - taken - start.x).max(20.));
    let cut = label != sketch.name;
    let name_rect = p.text(start, Align2::LEFT_CENTER, label, font, if selected { Color32::WHITE } else { INK });
    if current {
        let place = Align2::LEFT_CENTER.anchor_size(pos2(name_rect.right() + 9., r.center().y), vec2(pill_w, 18.));
        let (bg, fg) = if selected {
            (Color32::from_white_alpha(23), rgb(0xcde3ff))
        } else {
            (Color32::from_rgba_unmultiplied(0x48, 0xd4, 0xbe, 26), TEAL)
        };
        p.rect_filled(place, 2., bg);
        p.circle_filled(pos2(place.left() + 8.5, place.center().y), 2.5, TEAL);
        p.galley(pos2(place.left() + 15., place.center().y - pill_text.size().y / 2.), pill_text, fg);
    }
    row.on_hover_cursor(CursorIcon::PointingHand).on_hover_ui(|ui| {
        if cut {
            ui.label(&sketch.name);
        }
        let edited = sketch.edited.and_then(local).map(|[year, month, day, hour, minute]| {
            format!(" · Edited {} {year} at {hour:02}:{minute:02}", day_of(month, day))
        });
        ui.label(RichText::new(format!("{kind}{}", edited.unwrap_or_default())).color(MUTED));
    })
}

/// Year, month, day, hour and minute for the user.
fn local(time: SystemTime) -> Option<[i32; 5]> {
    embedded_lab::platform::local_time(time.duration_since(UNIX_EPOCH).ok()?.as_secs().try_into().ok()?)
}

fn day_of(month: i32, day: i32) -> String {
    format!("{day} {}", MONTHS[month as usize - 1])
}

/// How long ago this was, or the day if that is more than a week or in the future.
fn ago(time: SystemTime, now: SystemTime) -> String {
    let day = |time| local(time).map(|[year, month, day, ..]| (year, month, day));
    if let Ok(passed) = now.duration_since(time)
        && passed < 7 * DAY
    {
        let minutes = passed.as_secs() / 60;
        return match (minutes, minutes / 60) {
            (0, _) => "Just now".into(),
            (_, 0) => format!("{minutes}m ago"),
            (_, hours @ ..24) => format!("{hours}h ago"),
            (_, ..48) if day(time).is_some() && day(time) == now.checked_sub(DAY).and_then(day) => {
                "Yesterday".into()
            }
            // Less than two days can still be the day before yesterday.
            (_, hours) => format!("{}d ago", (hours / 24).max(2)),
        };
    }
    match (day(time), day(now)) {
        (Some((year, month, day)), Some((this, ..))) if year == this => day_of(month, day),
        (Some((year, month, day)), _) => format!("{} {year}", day_of(month, day)),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_are_short_and_old_ones_are_dates() {
        // The middle of a day here, whatever the time zone of this computer is.
        let noon = (0..24)
            .map(|hour| UNIX_EPOCH + Duration::from_secs(1_798_329_600 + hour * 3600))
            .find(|&time| local(time).unwrap()[3] == 12)
            .unwrap();
        let hours = |hours: u64| ago(noon - Duration::from_secs(hours * 3600), noon);
        assert_eq!(ago(noon - Duration::from_secs(59), noon), "Just now");
        assert_eq!(ago(noon - Duration::from_secs(3599), noon), "59m ago");
        assert_eq!([hours(1), hours(23), hours(24), hours(34)], ["1h ago", "23h ago", "Yesterday", "Yesterday"]);
        assert_eq!([hours(47), hours(48), hours(167)], ["2d ago", "2d ago", "6d ago"]);
        let today = local(noon).unwrap()[2];
        assert_eq!(ago(noon - 10 * DAY, noon), format!("{} Dec", today - 10));
        assert_eq!(ago(noon - 365 * DAY, noon), format!("{today} Dec 2025"));
        // Clocks can be wrong.
        assert_eq!(ago(noon + 365 * DAY, noon), format!("{today} Dec 2027"));
    }
}
