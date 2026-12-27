//! The keys of the commands, with buttons that change them in their file or take the changes back.
use super::Dialog;
use crate::{
    App,
    shortcuts::{self, FILE, Keys, Shortcut, Shortcuts},
    theme::{self, AMBER, INK, MUTED, dialog_button, dialog_close, dialog_header},
};
use eframe::egui::*;
use std::sync::mpsc;

const WIDTH: f32 = 700.;
const ROW: f32 = 26.;
const STRIPE: Color32 = Color32::from_rgb(0x1f, 0x20, 0x24);
/// Mistakes that are listed at once.
const PROBLEMS: usize = 3;

enum Row {
    Own(&'static str, &'static [Shortcut]),
    /// These are part of how the mouse and the typing work.
    Fixed(&'static str, &'static [&'static str]),
}
use {Row::*, Shortcut as S};

type Group = (&'static str, &'static [Row]);
const COLUMNS: [[Group; 2]; 2] = [
    [
        (
            "General",
            &[
                Own("New sketch", &[S::NewSketch]),
                Own("New circuit", &[S::NewCircuit]),
                Own("Open", &[S::Open]),
                Own("Save", &[S::Save]),
                Own("Go to a file", &[S::GoToFile]),
                Own("Find a command", &[S::FindCommand]),
                Own("Files", &[S::Files]),
                Own("Code, wiring, both", &[S::ShowCode, S::ShowWiring, S::ShowBoth]),
                Own("Next tab", &[S::NextTab]),
                Own("Back, forward", &[S::GoBack, S::GoForward]),
            ],
        ),
        (
            "Run",
            &[
                Own("Build", &[S::Build]),
                Own("Upload to a board", &[S::Upload]),
                Own("Run or resume", &[S::Run]),
                Own("Pause", &[S::Pause]),
                Own("Run & Check", &[S::Check]),
                Own("Breakpoint", &[S::Breakpoint]),
                Own("Step over", &[S::StepOver]),
                Own("Step into, out", &[S::StepInto, S::StepOut]),
                Fixed("Cancel", &["Esc"]),
            ],
        ),
    ],
    [
        (
            "Code",
            &[
                Own("Find, replace", &[S::Find, S::Replace]),
                Own("Next match", &[S::NextMatch]),
                Own("Go to a line", &[S::GoToLine]),
                Own("Next error", &[S::NextError]),
                Own("Definition, uses", &[S::Definition, S::Uses]),
                Own("Rename", &[S::Rename]),
                Own("Fix a problem", &[S::Fix]),
                Own("Complete", &[S::Complete]),
                Own("Format", &[S::Format]),
                Own("Comment", &[S::Comment]),
                Fixed("Indent, outdent", &["Tab", "Shift+Tab"]),
                Own("Move lines", &[S::MoveUp, S::MoveDown]),
                Own("Delete lines", &[S::DeleteLines]),
                Own("Select next occurrence", &[S::NextOccurrence]),
                Own("Another caret", &[S::CaretAbove, S::CaretBelow]),
                Fixed("Text size", &[if cfg!(target_os = "macos") { "Cmd+wheel" } else { "Ctrl+wheel" }]),
            ],
        ),
        (
            "Wiring",
            &[
                Own("Search parts", &[S::FindPart]),
                Own("Rotate a part", &[S::Rotate]),
                Fixed("Pan", &["Space+drag"]),
            ],
        ),
    ],
];

#[derive(Default)]
pub struct Window {
    /// The file before Reset, until this window closes.
    before: Option<String>,
    /// Says something if no program opened the file.
    opening: Option<mpsc::Receiver<()>>,
    error: String,
    /// Preferences, shown again afterwards.
    pub back: Option<Box<Dialog>>,
}

impl Window {
    pub fn over(dialog: Dialog) -> Self {
        Self { back: Some(Box::new(dialog)), ..Default::default() }
    }
}

/// What stands on each key cap. Keys that are held for both are only on the first.
fn caps(keys: &[Option<Keys>]) -> Vec<String> {
    let first = keys.first().copied().flatten().map(|keys| keys.modifiers);
    let cap = |(n, keys): (usize, &Option<Keys>)| {
        let Some(keys) = keys else { return String::new() };
        let (mut held, key) = keys.caps();
        if n > 0 && first == Some(keys.modifiers) {
            held.clear();
        }
        held.push(match key {
            "Up" => "↑",
            "Down" => "↓",
            "Left" => "←",
            "Right" => "→",
            key => key,
        });
        held.join("+")
    };
    keys.iter().enumerate().map(cap).collect()
}

fn row(ui: &mut Ui, striped: bool, row: &Row, shortcuts: &Shortcuts) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let (name, caps) = match row {
        Own(name, list) => {
            (name, caps(&list.iter().map(|shortcut| shortcuts.keys(*shortcut)).collect::<Vec<_>>()))
        }
        Fixed(name, caps) => (name, caps.iter().map(|cap| (*cap).into()).collect()),
    };
    let p = ui.painter();
    if striped {
        p.rect_filled(rect, 0., STRIPE);
    }
    theme::text(p, rect.left_center() + vec2(14., 0.), Align2::LEFT_CENTER, name, 12.5, INK);
    let mut right = rect.right() - 14.;
    for (n, cap) in caps.iter().enumerate().rev() {
        let empty = cap.is_empty();
        let text = if empty { "none" } else { cap };
        let galley = p.layout_no_wrap(text.into(), FontId::monospace(11.), if empty { MUTED } else { INK });
        let pad = if empty { 0. } else { 6. };
        let size = vec2(galley.size().x + 2. * pad, 18.);
        let place = Rect::from_min_size(pos2(right - size.x, rect.center().y - 9.), size);
        if !empty {
            p.rect(place, 2., theme::rgb(0x26272b), Stroke::new(1_f32, theme::rgb(0x454649)), StrokeKind::Inside);
        }
        p.galley(place.center() - galley.size() / 2., galley, INK);
        right = place.left() - 4.;
        if n > 0 {
            theme::text(p, pos2(right, rect.center().y), Align2::RIGHT_CENTER, "/", 11., MUTED);
            right -= 11.;
        }
    }
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, format!("{name}: {}", caps.join(", "))));
}

impl App {
    /// Takes the keys from their file.
    pub fn read_shortcuts(&mut self, ctx: &Context) {
        let read = match self.book.shortcuts() {
            Ok(text) => text.as_deref().map(Shortcuts::read).unwrap_or_default(),
            Err(e) => Shortcuts::unread(format!("SiFlux can't read {FILE} and uses the standard keys. {e}.")),
        };
        let wrong = !read.problems.is_empty();
        let free = self.dialog.is_none() && matches!(self.notice.as_str(), "Ready" | "Saved");
        if shortcuts::use_now(ctx, read) && wrong && free {
            self.notice = format!("{FILE} has a mistake. See Help → Keyboard shortcuts.");
        }
    }

    pub(super) fn shortcuts_dialog(&mut self, ui: &mut Ui, window: &mut Window) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let header = dialog_header(ui, WIDTH, 39.);
        let title = header.left_center() + vec2(14., 0.);
        theme::text(ui.painter(), title, Align2::LEFT_CENTER, "Keyboard shortcuts", 13., INK);
        let closed = dialog_close(ui, header, if window.back.is_some() { "Back to Preferences" } else { "Close" })
            .clicked();
        if window.opening.as_ref().is_some_and(|opening| opening.try_recv().is_ok()) {
            window.opening = None;
            window.error = format!("No program opened the file. It is {FILE} in your SiFlux folder.");
        }

        let shortcuts = shortcuts::current(ui.ctx());
        let mut problems: Vec<_> = shortcuts.problems.iter().take(PROBLEMS).cloned().collect();
        if shortcuts.problems.len() > PROBLEMS {
            problems.push(format!("{} more.", shortcuts.problems.len() - PROBLEMS));
        }
        problems.extend((!window.error.is_empty()).then(|| window.error.clone()));
        let problems = (!problems.is_empty())
            .then(|| ui.painter().layout(problems.join("\n"), FontId::monospace(12.), AMBER, WIDTH - 28.));

        let below = 53. + problems.as_ref().map_or(0., |text| text.size().y + 20.);
        let room = ui.ctx().content_rect().height() - header.height() - below - 24.;
        ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
            let left = ui.cursor().min;
            let half = WIDTH / 2.;
            let bottom = COLUMNS.iter().enumerate().map(|(n, groups)| {
                let area = Rect::from_min_size(left + vec2(half * n as f32, 6.), vec2(half, f32::INFINITY));
                let mut ui = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
                for (name, rows) in groups {
                    let (title, _) = ui.allocate_exact_size(vec2(half, 30.), Sense::hover());
                    let at = title.left_bottom() + vec2(14., -7.);
                    theme::text(ui.painter(), at, Align2::LEFT_BOTTOM, name, 11., MUTED);
                    for (n, shown) in rows.iter().enumerate() {
                        row(&mut ui, n % 2 == 0, shown, &shortcuts);
                    }
                }
                ui.min_rect().bottom()
            });
            let bottom = bottom.fold(left.y, f32::max) + 10.;
            ui.painter().vline(left.x + half, left.y..=bottom, theme::SEP);
            ui.allocate_space(vec2(WIDTH, bottom - left.y));
        });
        let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), Sense::hover());
        ui.painter().hline(line.x_range(), line.center().y, theme::SEP);
        if let Some(text) = problems {
            let (place, response) = ui.allocate_exact_size(vec2(WIDTH, text.size().y + 20.), Sense::hover());
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, text.text()));
            ui.painter().galley(place.min + vec2(14., 14.), text.clone(), AMBER);
        }
        Frame::NONE.inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
            ui.set_width(WIDTH - 28.);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let hint = format!("Opens {FILE}. Save it there, then come back to SiFlux.");
                if dialog_button(ui, "Change keys…", 124., false, INK).on_hover_text(hint).clicked() {
                    self.change_shortcuts(ui.ctx(), window);
                }
                if !shortcuts.is_standard() {
                    // Changed since the reset.
                    window.before = None;
                }
                if window.before.is_some() {
                    if dialog_button(ui, "Undo reset", 96., false, INK).clicked() {
                        self.write_shortcuts(ui.ctx(), window, true);
                    }
                } else {
                    let changed = !shortcuts.is_standard();
                    ui.add_enabled_ui(changed, |ui| {
                        let reset = dialog_button(ui, "Reset", 72., false, INK);
                        if reset.on_hover_text("Gives every command its standard keys").clicked() {
                            self.write_shortcuts(ui.ctx(), window, false);
                        }
                    });
                }
            });
        });
        !closed && !ui.input(|i| i.key_pressed(Key::Escape))
    }

    /// Resets the file, or puts back what it was before.
    fn write_shortcuts(&mut self, ctx: &Context, window: &mut Window, undo: bool) {
        let (text, before) = match window.before.clone() {
            Some(before) if undo => (before, None),
            // Not even an unreadable file keeps Reset from working.
            _ => (shortcuts::standard_file(), self.book.shortcuts().ok().flatten()),
        };
        match self.book.save_shortcuts(&text) {
            Ok(()) => (window.before, window.error) = (before, String::new()),
            Err(e) => window.error = format!("Could not save {FILE}. {e}."),
        }
        self.read_shortcuts(ctx);
    }

    fn change_shortcuts(&mut self, ctx: &Context, window: &mut Window) {
        window.error.clear();
        match self.book.shortcuts_to_edit() {
            Ok(path) => {
                let (failed, opening) = mpsc::channel();
                window.opening = Some(opening);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    if embedded_lab::platform::open_text(&path).is_err() && failed.send(()).is_ok() {
                        ctx.request_repaint();
                    }
                });
            }
            Err(e) => window.error = format!("Could not prepare {FILE}. {e}."),
        }
    }
}
