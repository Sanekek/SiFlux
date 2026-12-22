//! Browse names only. Read a project through the locked book on explicit activation.
use crate::{App, Book, Dialog, project::folder, shell, theme::*};
use eframe::egui::*;

const ROW_HEIGHT: f32 = 42.;

pub struct Picker {
    location: String,
    local: Sketches,
    other: Option<OtherFolder>,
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
    names: Vec<String>,
    query: String,
    selected: usize,
    clicked_at: Option<f64>,
    error: String,
}

impl App {
    pub fn open_menu(&mut self) {
        let mut picker = Picker {
            location: self.book.location().map(|p| p.display().to_string()).unwrap_or_else(|e| e.to_string()),
            local: Sketches::default(),
            other: None,
            pending: None,
            focus: true,
        };
        match self.book.names() {
            Ok(names) => picker.local.names = names,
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
        match Book::existing(&path).and_then(|book| {
            let names = book.names()?;
            Ok(OtherFolder {
                book,
                sketches: Sketches { names, ..Default::default() },
                location: path.display().to_string(),
            })
        }) {
            Ok(other) => {
                self.local.error.clear();
                self.other = Some(other);
            }
            Err(e) => self.local.error = format!("Cannot read this sketchbook. {e}"),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        if let Some(request) = &self.pending {
            match request.result.try_recv() {
                Ok(result) => self.selected_folder(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.set_width(340.);
                    ui.label("Choose a sketchbook in the system dialog.");
                    ui.add_space(6.);
                    if ui.button("Cancel").clicked() || escape {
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
        ui.set_width(540.);
        ui.spacing_mut().item_spacing = vec2(10., 12.);
        ui.spacing_mut().button_padding = vec2(13., 6.);
        let copy = self.other.is_some();
        let switch = ui
            .horizontal(|ui| {
                ui.label(
                    RichText::new(if copy { "Open a copy" } else { "Open sketch" })
                        .font(FontId::proportional(22.))
                        .strong(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if copy {
                        ui.button("← Sketchbook").clicked()
                    } else {
                        ui.button("Other folder…").on_hover_text("Open a copy from another sketchbook").clicked()
                    }
                })
                .inner
            })
            .inner;
        if switch {
            if copy {
                self.other = None;
            } else {
                match folder::choose(ui.ctx().clone(), "Choose a sketchbook folder") {
                    Ok(request) => self.pending = Some(request),
                    Err(e) => self.local.error = format!("Cannot start folder chooser. {e}"),
                }
            }
            self.focus = true;
            ui.ctx().request_discard("Changed sketchbook");
            return true;
        }

        let focus = std::mem::replace(&mut self.focus, ui.is_sizing_pass());
        let (book, sketches, location) = if let Some(other) = &mut self.other {
            (&other.book, &mut other.sketches, &other.location)
        } else {
            (&app.book, &mut self.local, &self.location)
        };
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
            shell::folder_icon(ui.painter(), icon.center(), true);
            ui.add(Label::new(RichText::new(location).color(MUTED)).truncate());
        });
        if copy {
            ui.colored_label(MUTED, "Ctrl+S saves a copy in your sketchbook. The original stays here.");
        }
        let current = (app.saved && !copy).then_some(app.project.name.as_str());
        let (selection, activate, count) = sketches.show(ui, current, focus, copy);
        let label = if copy { "Open copy" } else { "Open" };
        let (cancel, open) = footer(ui, &sketches.error, &count, label, selection.is_some());
        if cancel {
            return false;
        }
        if (activate || open)
            && let Some(name) = selection
        {
            match book.open(&name) {
                Ok(project) => {
                    app.choose(project, !copy);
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

fn footer(ui: &mut Ui, error: &str, count: &str, action: &str, enabled: bool) -> (bool, bool) {
    if !error.is_empty() {
        ui.add(Label::new(RichText::new(error).color(Color32::LIGHT_RED)).truncate());
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.colored_label(MUTED, count);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = Button::new(RichText::new(action).strong()).fill(rgb(0x383a3d)).min_size(vec2(96., 34.));
            let open = ui.add_enabled(enabled, button).on_hover_text("Open selected sketch (Enter)").clicked();
            let cancel = ui.add_sized([84., 34.], Button::new("Cancel")).clicked();
            (cancel, open)
        })
        .inner
    })
    .inner
}

impl Sketches {
    fn show(
        &mut self,
        ui: &mut Ui,
        current: Option<&str>,
        focus: bool,
        copy: bool,
    ) -> (Option<String>, bool, String) {
        let size = vec2(ui.available_width(), 36.);
        let id = ui.make_persistent_id(("sketch-search", copy));
        if focus {
            ui.memory_mut(|m| m.request_focus(id));
        }
        // Keep the caret in place while moving the list selection.
        let mut activate = false;
        let mut step = 0;
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                step = i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
                activate = i.consume_key(Modifiers::NONE, Key::Enter);
            });
        }
        let search = search_field(ui, id, &mut self.query, "Search sketches", size, MUTED);
        let query = self.query.trim().to_ascii_lowercase();
        let names: Vec<_> = self
            .names
            .iter()
            .filter(|name| query.is_empty() || name.to_ascii_lowercase().contains(&query))
            .collect();
        let count = names.len();
        let mut summary = if !query.is_empty() {
            format!("{count} of {}", self.names.len())
        } else if count == 1 {
            "1 sketch".into()
        } else {
            format!("{count} sketches")
        };
        if count > 1 {
            summary.push_str("   ·   ↑ ↓ Select   ↵ Open");
        }
        let old = self.selected;
        if search.changed() {
            self.selected = 0;
        }
        self.selected = self.selected.saturating_add_signed(step).min(count.saturating_sub(1));
        let reveal = focus || search.changed() || old != self.selected;
        if !self.names.is_empty() && (search.changed() || old != self.selected) {
            self.error.clear();
        }
        // egui counts clicks across widgets. Only two clicks on the same row should open it.
        let previous = self.clicked_at;
        if reveal || ui.input(|i| i.pointer.primary_clicked()) {
            self.clicked_at = None;
        }
        // Keep the controls in place while filtering, even with zero matches.
        let height = self.names.len().clamp(1, if copy { 4 } else { 6 }) as f32 * ROW_HEIGHT;
        Frame::new().fill(PAPER).stroke(SEP).corner_radius(3).inner_margin(4).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            if names.is_empty() {
                let message = if !self.names.is_empty() {
                    "No matching sketches"
                } else if self.error.is_empty() {
                    "No saved sketches here yet"
                } else {
                    "Sketchbook unavailable"
                };
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                text(ui.painter(), r.center(), Align2::CENTER_CENTER, message, 13., MUTED);
                return;
            }
            ui.spacing_mut().scroll = style::ScrollStyle::solid();
            ui.visuals_mut().widgets.inactive.bg_fill = rgb(0x54575b);
            ScrollArea::vertical()
                .id_salt(("sketches", copy))
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (index, name) in names.iter().enumerate() {
                        let selected = index == self.selected;
                        let row = sketch_row(ui, name, selected, current == Some(name.as_str()));
                        if selected && reveal {
                            row.scroll_to_me_animation(None, style::ScrollAnimation::none());
                        }
                        if row.clicked() {
                            self.selected = index;
                            self.error.clear();
                            search.request_focus();
                            let now = ui.input(|i| i.time);
                            let delay = ui.ctx().options(|o| o.input_options.max_double_click_delay);
                            activate |= selected && previous.is_some_and(|last| now - last < delay);
                            self.clicked_at = Some(now);
                        }
                    }
                });
        });
        (names.get(self.selected).copied().cloned(), activate, summary)
    }
}

fn sketch_row(ui: &mut Ui, name: &str, selected: bool, current: bool) -> Response {
    let (r, row) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click() - Sense::FOCUSABLE);
    if !ui.is_rect_visible(r) {
        return row;
    }
    row.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, name));
    let p = ui.painter();
    if selected || row.hovered() {
        p.rect_filled(r.shrink(1.), 3., if selected { rgb(0x35373b) } else { rgb(0x26282b) });
    }
    let at = r.left_center();
    let color = if selected { INK } else { MUTED };
    text(p, at + vec2(23., 0.), Align2::CENTER_CENTER, "</>", 13., color);
    text(p, at + vec2(48., 0.), Align2::LEFT_CENTER, name, 14., if selected { Color32::WHITE } else { INK });
    if current {
        text(p, r.right_center() - vec2(44., 0.), Align2::RIGHT_CENTER, "Current", 12., MUTED);
    }
    if selected {
        let at = r.right_center() - vec2(21., 0.);
        p.add(Shape::line(
            vec![at + vec2(-6., 0.), at + vec2(-2., 4.), at + vec2(6., -4.)],
            Stroke::new(2_f32, INK),
        ));
    }
    row.on_hover_cursor(CursorIcon::PointingHand)
}
