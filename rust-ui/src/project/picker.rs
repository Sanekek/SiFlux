//! Browse names, dates and whether there is a circuit. Read a project through the locked book on explicit
//! activation.
use crate::{
    App, Book, Dialog,
    libraries::catalog::MONTHS,
    project::{folder, store::Listed},
    shell::view_switch::{code_icon, wiring_icon},
    theme::*,
};
use eframe::egui::*;
use std::{
    cmp::Reverse,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const WIDTH: f32 = 560.;
const ROW_HEIGHT: f32 = 36.;
/// Everything but the rows, with room around the window.
const AROUND: f32 = 300.;
const DAY: Duration = Duration::from_secs(86_400);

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
        match Book::existing(&path).and_then(|book| {
            let sketches = Sketches::new(book.list()?);
            Ok(OtherFolder { book, sketches, location: path.display().to_string() })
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
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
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
        let copy = self.other.is_some();
        let (header, title_end) = title(ui, if copy { "Open a copy" } else { "Open sketch" });
        if dialog_close(ui, header, "Close (Esc)").clicked() {
            return false;
        }
        if switch_button(ui, header, copy) {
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
        if copy {
            Frame::NONE.inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 0 }).show(ui, |ui| {
                let note = "Save puts a copy in your sketchbook. The original stays here.";
                ui.label(RichText::new(note).size(12.).color(MUTED));
            });
        }

        let focus = std::mem::replace(&mut self.focus, ui.is_sizing_pass());
        let (book, sketches, location) = if let Some(other) = &mut self.other {
            (&other.book, &mut other.sketches, &other.location)
        } else {
            (&app.book, &mut self.local, &self.location)
        };
        let current = (app.saved && !copy).then_some(app.project.name.as_str());
        let choice = sketches.show(ui, current, focus, copy);
        let count = format!("· {}", sketches.count());
        text(ui.painter(), title_end + vec2(8., 0.), Align2::LEFT_CENTER, &count, 12., DETAIL);
        let label = if copy { "Open copy" } else { "Open" };
        let (cancel, open) = footer(ui, &sketches.error, location, label, choice.name.is_some());
        if cancel {
            return false;
        }
        if (choice.open || open)
            && let Some(name) = choice.name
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

/// A folder in thin lines, like the other icons here.
fn folder_icon(p: &Painter, c: Pos2, color: Color32) {
    let outline =
        [vec2(-6.5, 5.), vec2(-6.5, -5.), vec2(-2., -5.), vec2(-0.5, -3.), vec2(6.5, -3.), vec2(6.5, 5.)];
    p.add(Shape::closed_line(outline.map(|d| c + d).into(), Stroke::new(1.3_f32, color)));
}

/// Draws the title bar. Returns its area and where the title ends.
fn title(ui: &mut Ui, title: &str) -> (Rect, Pos2) {
    let header = dialog_header(ui, WIDTH, 42.);
    let p = ui.painter();
    let c = header.left_center();
    folder_icon(p, c + vec2(22., 0.), MUTED);
    let title = p.text(c + vec2(38., 0.), Align2::LEFT_CENTER, title, FontId::monospace(13.), INK);
    (header, pos2(title.right(), c.y))
}

/// Goes to another sketchbook or back, left of the ×.
fn switch_button(ui: &mut Ui, header: Rect, copy: bool) -> bool {
    let (label, hint, width) = if copy {
        ("← Sketchbook", "Back to your own sketches", 112.)
    } else {
        ("Other folder…", "Open a copy from another sketchbook", 116.)
    };
    let place = Align2::RIGHT_CENTER.anchor_size(header.right_center() - vec2(38., 0.), vec2(width, 26.));
    let button = Button::new(RichText::new(label).size(12.).color(MUTED)).corner_radius(2);
    let mut ui = pane(ui, place, "other-folder");
    ui.spacing_mut().button_padding.y = 2.;
    ui.spacing_mut().interact_size.y = place.height();
    ui.add_sized(place.size(), button).on_hover_text(hint).clicked()
}

/// Shown while the system asks for a folder. Returns whether the user cancelled that.
fn waiting(ui: &mut Ui) -> bool {
    title(ui, "Open a copy");
    Frame::NONE
        .inner_margin(14)
        .show(ui, |ui| {
            ui.label("Choose a sketchbook in the system dialog.");
            ui.add_space(14.);
            dialog_footer(ui, |ui| dialog_button(ui, "Cancel", 74., false, MUTED).clicked())
        })
        .inner
}

fn footer(ui: &mut Ui, error: &str, location: &str, action: &str, enabled: bool) -> (bool, bool) {
    let top = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), top + 0.5, SEP);
    Frame::NONE
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            if !error.is_empty() {
                ui.add(Label::new(RichText::new(error).size(12.).color(Color32::LIGHT_RED)).wrap());
                ui.add_space(10.);
            }
            dialog_footer(ui, |ui| {
                let open =
                    ui.add_enabled_ui(enabled, |ui| dialog_button(ui, action, 92., true, INK).clicked()).inner;
                let cancel = dialog_button(ui, "Cancel", 74., false, MUTED).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let (icon, _) = ui.allocate_exact_size(vec2(14., 14.), Sense::hover());
                    folder_icon(ui.painter(), icon.center(), DETAIL);
                    ui.add(Label::new(RichText::new(location).size(12.).color(DETAIL)).truncate());
                });
                (cancel, open)
            })
        })
        .inner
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

    fn show(&mut self, ui: &mut Ui, current: Option<&str>, focus: bool, copy: bool) -> Choice {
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
        let (search, changed) = Frame::NONE
            .inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 10 })
            .show(ui, |ui| {
                let size = vec2(ui.available_width(), 34.);
                let search = search_field(ui, id, &mut self.query, "Search sketches…", size);
                ui.add_space(10.);
                let changed = self.controls(ui);
                if changed {
                    search.request_focus();
                }
                let changed = changed || search.changed();
                (search, changed)
            })
            .inner;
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
        let top = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), top + 0.5, SEP);
        ui.add_space(1.);
        Frame::NONE.fill(rgb(0x161719)).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
            if found.is_empty() {
                let message = if !self.all.is_empty() {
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
            thin_scroll(ui);
            ScrollArea::vertical()
                .id_salt(("sketches", copy))
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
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
        Choice { name: found.get(self.selected).map(|&place| self.all[place].name.clone()), open }
    }

    /// What the list shows and in which order. Returns whether that changed.
    fn controls(&mut self, ui: &mut Ui) -> bool {
        let (circuit, by_name) = (self.circuit, self.by_name);
        ui.horizontal(|ui| {
            Frame::NONE.fill(PAPER).corner_radius(2).inner_margin(3).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                for (kind, label) in [(None, "All"), (Some(true), "Circuit"), (Some(false), "Code only")] {
                    if small_button(ui, label, 8., Some(self.circuit == kind)).clicked() {
                        self.circuit = kind;
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (label, hint) = if self.by_name {
                    ("Sort: Name", "Show the last edited first")
                } else {
                    ("Sort: Recent", "Sort by name")
                };
                self.by_name ^= small_button(ui, label, 6., None).on_hover_text(hint).clicked();
            });
        });
        if by_name != self.by_name {
            self.sort();
        }
        (circuit, by_name) != (self.circuit, self.by_name)
    }
}

/// A button without an outline. `chosen` is for one of several options.
fn small_button(ui: &mut Ui, label: &str, padding: f32, chosen: Option<bool>) -> Response {
    let on = chosen == Some(true);
    let label_size = ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.5), INK).size();
    let (r, button) = ui.allocate_exact_size(vec2(label_size.x + 2. * padding, 24.), Sense::click());
    button.widget_info(|| match chosen {
        Some(on) => WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), on, label),
        None => WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label),
    });
    let p = ui.painter();
    if on {
        p.rect_filled(r, 2., rgb(0x343539));
    } else if button.has_focus() || button.hovered() && chosen.is_none() {
        p.rect_filled(r, 2., rgb(0x26282b));
    }
    let color = if on || button.hovered() || button.has_focus() { INK } else { MUTED };
    text(p, r.center(), Align2::CENTER_CENTER, label, 11.5, color);
    button.on_hover_cursor(CursorIcon::PointingHand)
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
        p.rect_filled(r, 2., rgb(if selected { 0x313337 } else { 0x26282b }));
    }
    if selected {
        let mark = Rect::from_center_size(r.left_center() + vec2(1., 0.), vec2(2., r.height()));
        p.rect_filled(mark, 1., rgb(0xc9cbd0));
    }
    let icon = if sketch.circuit { wiring_icon } else { code_icon };
    icon(p, r.left_center() + vec2(21., 0.), Stroke::new(1.3_f32, if selected { INK } else { MUTED }));

    let time = sketch.edited.map(|edited| ago(edited, now)).unwrap_or_default();
    let color = if selected { MUTED } else { DETAIL };
    let time = p.text(r.right_center() - vec2(10., 0.), Align2::RIGHT_CENTER, time, FontId::monospace(12.), color);
    let pill = p.layout_no_wrap("Current".into(), FontId::monospace(11.), MUTED);
    let taken = if current { pill.size().x + 20. } else { 0. };
    let start = r.left_center() + vec2(40., 0.);
    let font = FontId::monospace(13.);
    let label = fit_label(p, &sketch.name, &font, time.left() - 12. - taken - start.x);
    let cut = label != sketch.name;
    let name = p.text(start, Align2::LEFT_CENTER, label, font, if selected { Color32::WHITE } else { INK });
    if current {
        let size = pill.size() + vec2(10., 4.);
        let place = Align2::LEFT_CENTER.anchor_size(pos2(name.right() + 10., r.center().y), size);
        p.rect(place, 2., rgb(0x202227), SEP, StrokeKind::Inside);
        p.galley(place.min + vec2(5., 2.), pill, MUTED);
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
