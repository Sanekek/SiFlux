//! The keys of the commands, with click-to-rebind in the dialog and an overrides file for power users.
use super::Dialog;
use crate::{
    App,
    app::config,
    shortcuts::{self, FILE, Keys, Shortcut, Shortcuts},
    theme::{self, AMBER, HEADER, ICON, INK, MUTED, SIM, TEAL, dialog_button, paint_search_icon, pane},
};
use eframe::egui::*;
use std::{path::PathBuf, sync::mpsc};

const WIDTH: f32 = 700.;
const TOPBAR: f32 = 46.;
const ICON_X: f32 = 24.;
const TEXT_X: f32 = 44.;
const GROUP_TITLE: f32 = 30.;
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
                Own("Serial monitor", &[S::SerialMonitor]),
                Own("Run or resume", &[S::Run]),
                Own("Pause", &[S::Pause]),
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
    /// Shortcut currently waiting for a key press to rebind.
    capturing: Option<Shortcut>,
    /// Pending conflict confirmation: (target command, new keys, existing owner).
    conflict: Option<(Shortcut, Keys, Shortcut)>,
    /// Search filter matching command names or key combos.
    filter: String,
    /// Preferences, shown again afterwards.
    pub back: Option<Box<Dialog>>,
}

impl Window {
    pub fn over(dialog: Dialog) -> Self {
        Self { back: Some(Box::new(dialog)), ..Default::default() }
    }
    pub fn capturing(&self) -> bool {
        self.capturing.is_some()
    }
}

enum RowAction {
    None,
    Capture(Shortcut),
    ResetOne(Shortcut),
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

fn row_matches(row: &Row, shortcuts: &Shortcuts, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let contains = |s: &str| s.to_ascii_lowercase().contains(query);
    match row {
        Own(name, list) => {
            contains(name)
                || list
                    .iter()
                    .any(|&s| contains(s.name()) || shortcuts.keys(s).is_some_and(|k| contains(&k.to_string())))
        }
        Fixed(name, list) => contains(name) || list.iter().any(|cap| contains(cap)),
    }
}

fn default_body_height() -> f32 {
    COLUMNS
        .iter()
        .map(|groups| {
            let content: f32 = groups.iter().map(|(_, rows)| GROUP_TITLE + rows.len() as f32 * ROW).sum();
            6. + content + 10.
        })
        .fold(0_f32, f32::max)
}

fn unfiltered_max_lines() -> usize {
    COLUMNS.iter().map(|groups| groups.iter().map(|(_, rows)| 1 + rows.len()).sum::<usize>()).max().unwrap_or(0)
}

fn row(
    ui: &mut Ui,
    striped: bool,
    row: &Row,
    group_tag: Option<&str>,
    shortcuts: &Shortcuts,
    capturing: Option<Shortcut>,
) -> RowAction {
    let single = match row {
        Own(_, [only]) => Some(*only),
        _ => None,
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ROW),
        if single.is_some() { Sense::click() } else { Sense::hover() },
    );
    let (name, cap_texts, own_list) = match row {
        Own(name, list) => {
            (*name, caps(&list.iter().map(|shortcut| shortcuts.keys(*shortcut)).collect::<Vec<_>>()), Some(*list))
        }
        Fixed(name, caps) => (*name, caps.iter().map(|cap| (*cap).into()).collect(), None),
    };
    let mut action = RowAction::None;
    let p = ui.painter();
    let row_hovered = single.is_some() && response.hovered();
    if row_hovered {
        p.rect_filled(rect, 0., theme::rgb(0x252830));
    } else if striped {
        p.rect_filled(rect, 0., STRIPE);
    }
    let name_galley = p.layout_no_wrap(name.into(), FontId::monospace(12.5), INK);
    let name_pos = pos2(rect.left() + 14., rect.center().y - name_galley.size().y / 2.);
    let name_right = name_pos.x + name_galley.size().x;
    p.galley(name_pos, name_galley, INK);
    let mut right = rect.right() - 14.;
    for (n, cap) in cap_texts.iter().enumerate().rev() {
        let shortcut = own_list.map(|list| list[n]);
        let active = shortcut.is_some() && shortcut == capturing;
        let custom = shortcut.is_some_and(|s| shortcuts.is_custom(s));
        let empty = !active && cap.is_empty();
        let text = if active {
            "Press keys…"
        } else if empty {
            "none"
        } else {
            cap.as_str()
        };
        let color = if active {
            SIM
        } else if empty {
            MUTED
        } else {
            INK
        };
        let galley = p.layout_no_wrap(text.into(), FontId::monospace(11.), color);
        let pad = if empty { 4. } else { 6. };
        let size = vec2(galley.size().x + 2. * pad, 18.);
        let place = Rect::from_min_size(pos2(right - size.x, rect.center().y - 9.), size);

        let mut cap_hovered = row_hovered;
        if let Some(s) = shortcut {
            let cap_resp = ui.interact(place, ui.id().with(("shortcut_cap", s as usize)), Sense::click());
            let tip = if active {
                format!("Press new keys for {} · Esc cancels · Backspace clears", s.name())
            } else if custom {
                format!("Click to rebind {} · Right-click to reset", s.name())
            } else {
                format!("Click to rebind {}", s.name())
            };
            let cap_resp = cap_resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
            cap_hovered |= cap_resp.hovered();
            if cap_resp.clicked() {
                action = RowAction::Capture(s);
            } else if cap_resp.secondary_clicked() && custom {
                action = RowAction::ResetOne(s);
            }
        }

        if active {
            p.rect(place, 2., theme::rgb(0x1f2836), Stroke::new(1.2_f32, SIM), StrokeKind::Inside);
        } else if !empty || cap_hovered || custom {
            let fill = if cap_hovered { theme::rgb(0x2d3038) } else { theme::rgb(0x26272b) };
            let stroke = if cap_hovered {
                SIM
            } else if custom {
                TEAL
            } else {
                theme::rgb(0x454649)
            };
            p.rect(place, 2., fill, Stroke::new(1_f32, stroke), StrokeKind::Inside);
        }
        p.galley(place.center() - galley.size() / 2., galley, color);
        right = place.left() - 4.;
        if n > 0 {
            theme::text(p, pos2(right, rect.center().y), Align2::RIGHT_CENTER, "/", 11., MUTED);
            right -= 11.;
        }
    }
    if let Some(tag) = group_tag {
        let tag_color = theme::rgb(0x6b6f78);
        let tag_galley = p.layout_no_wrap(tag.into(), FontId::monospace(10.5), tag_color);
        let tag_x = name_right + 8.;
        if tag_x + tag_galley.size().x + 8. <= right {
            p.galley(pos2(tag_x, rect.center().y - tag_galley.size().y / 2.), tag_galley, tag_color);
        }
    }
    if let Some(s) = single {
        let row_resp = response.on_hover_cursor(CursorIcon::PointingHand);
        if matches!(action, RowAction::None) {
            if row_resp.clicked() {
                action = RowAction::Capture(s);
            } else if row_resp.secondary_clicked() && shortcuts.is_custom(s) {
                action = RowAction::ResetOne(s);
            }
        }
        row_resp.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Label, true, format!("{name}: {}", cap_texts.join(", ")))
        });
    } else {
        response.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Label, true, format!("{name}: {}", cap_texts.join(", ")))
        });
    }
    action
}

impl App {
    fn load_shortcuts_text(&self) -> crate::Result<Option<String>> {
        if let Some(path) = config::shortcuts_path()
            && let Some(text) = config::load_shortcuts_from(&path)?
        {
            return Ok(Some(text));
        }
        self.book.shortcuts()
    }

    fn save_shortcuts_text(&self, text: &str) -> crate::Result<()> {
        if let Some(path) = config::shortcuts_path() {
            config::save_shortcuts_to(&path, text)
        } else {
            self.book.save_shortcuts(text)
        }
    }

    fn shortcuts_file_to_edit(&self, current: &Shortcuts) -> crate::Result<PathBuf> {
        if let Some(path) = config::shortcuts_path() {
            if !path.exists() {
                config::save_shortcuts_to(&path, &current.overrides_file())?;
            }
            return Ok(path);
        }
        self.book.shortcuts_to_edit()
    }

    /// Takes the keys from their file.
    pub fn read_shortcuts(&mut self, ctx: &Context) {
        let read = match self.load_shortcuts_text() {
            Ok(text) => text.as_deref().map(Shortcuts::read).unwrap_or_default(),
            Err(e) => Shortcuts::unread(format!("SiFlux can't read {FILE} and uses the standard keys. {e}.")),
        };
        let wrong = !read.problems.is_empty();
        let free = self.dialog.is_none() && matches!(self.notice.as_str(), "Ready" | "Saved");
        if shortcuts::use_now(ctx, read) && wrong && free {
            self.notice = format!("{FILE} has a mistake. See Help → Keyboard shortcuts.");
        }
    }

    fn apply_binding(
        &mut self,
        ctx: &Context,
        window: &mut Window,
        current: &Shortcuts,
        target: Shortcut,
        keys: Option<Keys>,
    ) {
        let updated = current.with_binding(target, keys);
        let text = updated.overrides_file();
        match self.save_shortcuts_text(&text) {
            Ok(()) => {
                window.before = None;
                window.error.clear();
                window.capturing = None;
                window.conflict = None;
                shortcuts::use_now(ctx, updated);
            }
            Err(e) => {
                window.error = format!("Could not save {FILE}. {e}.");
                window.capturing = None;
            }
        }
    }

    pub(super) fn shortcuts_dialog(&mut self, ui: &mut Ui, window: &mut Window) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if window.opening.as_ref().is_some_and(|opening| opening.try_recv().is_ok()) {
            window.opening = None;
            window.error = format!("No program opened {FILE}.");
        }

        let shortcuts = shortcuts::current(ui.ctx());
        let mut escaped_capture = false;
        if let Some(target) = window.capturing {
            let events = ui.input(|i| i.events.clone());
            for event in events {
                let Event::Key { key, pressed: true, repeat: false, modifiers, .. } = event else { continue };
                if key == Key::Escape && modifiers.is_none() {
                    window.capturing = None;
                    window.error.clear();
                    escaped_capture = true;
                    break;
                }
                if matches!(key, Key::Backspace | Key::Delete) && modifiers.is_none() {
                    self.apply_binding(ui.ctx(), window, &shortcuts, target, None);
                    break;
                }
                let keys = Keys::from_event(key, modifiers);
                if let Err(problem) = keys.validate_for(target) {
                    window.error = format!("{problem}.");
                    break;
                }
                if let Some(other) = shortcuts.conflict(target, keys) {
                    window.conflict = Some((target, keys, other));
                    window.capturing = None;
                    window.error.clear();
                } else {
                    self.apply_binding(ui.ctx(), window, &shortcuts, target, Some(keys));
                }
                break;
            }
        }

        // Unified Open-sketch-style search topbar.
        let search_id = ui.id().with("shortcuts-search");
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, TOPBAR), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(bar, CornerRadius { nw: 3, ne: 3, ..Default::default() }, HEADER);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, theme::rgb(0x2e3034)));

        let action_rect = Rect::from_center_size(pos2(bar.right() - 24., bar.center().y), Vec2::splat(24.));
        let has_query = !window.filter.is_empty();
        let action_hint = if has_query {
            "Clear search"
        } else if window.back.is_some() {
            "Back to Preferences"
        } else {
            "Close (Esc)"
        };
        let action_res = ui
            .interact(action_rect, search_id.with(if has_query { "clear" } else { "close" }), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(action_hint);
        action_res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, action_hint));

        let field_rect = Rect::from_min_max(
            pos2(bar.left() + TEXT_X, bar.top() + 8.),
            pos2((action_rect.left() - 196.).max(bar.left() + TEXT_X + 120.), bar.bottom() - 8.),
        );
        let edit = pane(ui, field_rect, "shortcuts-search")
            .add_enabled_ui(window.capturing.is_none(), |ui| {
                ui.add(
                    TextEdit::singleline(&mut window.filter)
                        .id(search_id)
                        .char_limit(128)
                        .font(FontId::monospace(13.5))
                        .hint_text(RichText::new("Keyboard shortcuts…").color(theme::rgb(0x7c7f86)))
                        .frame(false)
                        .desired_width(field_rect.width())
                        .min_size(field_rect.size())
                        .vertical_align(Align::Center),
                )
            })
            .inner;

        let icon_hit = ui
            .interact(
                Rect::from_min_max(bar.min, pos2(bar.left() + TEXT_X, bar.bottom())),
                search_id.with("icon"),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::Text);
        if icon_hit.clicked() && window.capturing.is_none() {
            edit.request_focus();
        }
        paint_search_icon(
            &p,
            pos2(bar.left() + ICON_X, bar.center().y),
            if edit.has_focus() { SIM } else { ICON },
        );

        let action_hot = action_res.hovered() || action_res.has_focus();
        if action_hot {
            p.rect_filled(action_rect, 2., theme::rgb(0x2b2d31));
        }
        theme::text(
            &p,
            action_rect.center(),
            Align2::CENTER_CENTER,
            "×",
            15.,
            if action_hot { INK } else { ICON },
        );

        let mut closed = false;
        if action_res.clicked() {
            if has_query {
                window.filter.clear();
                edit.request_focus();
            } else {
                closed = true;
            }
        }

        let shortcuts = shortcuts::current(ui.ctx());
        let trimmed = window.filter.trim();
        let query = trimmed.to_ascii_lowercase();
        let matches: Vec<(&'static str, &'static Row)> = if query.is_empty() {
            Vec::new()
        } else {
            COLUMNS
                .iter()
                .flat_map(|groups| groups.iter())
                .flat_map(|(group, rows)| {
                    rows.iter().filter(|r| row_matches(r, &shortcuts, &query)).map(move |r| (*group, r))
                })
                .collect()
        };

        // Paint the right-aligned count after the search input updates so it never lags by a frame.
        let count_right = bar.right() - 46.;
        let count_color = theme::rgb(0x7c7f86);
        if !query.is_empty() {
            let label = format!("{} {}", matches.len(), if matches.len() == 1 { "match" } else { "matches" });
            let galley = p.layout_no_wrap(label, FontId::monospace(11.), count_color);
            p.galley(
                pos2(count_right - galley.size().x, bar.center().y - galley.size().y / 2.),
                galley,
                count_color,
            );
        } else {
            let total_rows: usize =
                COLUMNS.iter().flat_map(|groups| groups.iter()).map(|(_, rows)| rows.len()).sum();
            let custom_count: usize = COLUMNS
                .iter()
                .flat_map(|groups| groups.iter())
                .flat_map(|(_, rows)| rows.iter())
                .filter(|r| matches!(r, Own(_, list) if list.iter().any(|&s| shortcuts.is_custom(s))))
                .count();
            if custom_count > 0 {
                let tail = format!(" · {total_rows} shortcuts");
                let tail_galley = p.layout_no_wrap(tail, FontId::monospace(11.), count_color);
                let tail_x = count_right - tail_galley.size().x;
                p.galley(pos2(tail_x, bar.center().y - tail_galley.size().y / 2.), tail_galley, count_color);
                let custom_galley =
                    p.layout_no_wrap(format!("{custom_count} custom"), FontId::monospace(11.), TEAL);
                p.galley(
                    pos2(tail_x - custom_galley.size().x, bar.center().y - custom_galley.size().y / 2.),
                    custom_galley,
                    TEAL,
                );
            } else {
                let galley =
                    p.layout_no_wrap(format!("{total_rows} shortcuts"), FontId::monospace(11.), count_color);
                p.galley(
                    pos2(count_right - galley.size().x, bar.center().y - galley.size().y / 2.),
                    galley,
                    count_color,
                );
            }
        }

        let mut problems: Vec<_> = shortcuts.problems.iter().take(PROBLEMS).cloned().collect();
        if shortcuts.problems.len() > PROBLEMS {
            problems.push(format!("{} more.", shortcuts.problems.len() - PROBLEMS));
        }
        problems.extend((!window.error.is_empty()).then(|| window.error.clone()));
        let problems = (!problems.is_empty())
            .then(|| ui.painter().layout(problems.join("\n"), FontId::monospace(12.), AMBER, WIDTH - 28.));

        let conflict_h = if window.conflict.is_some() { 42. } else { 0. };
        let below = 53. + conflict_h + problems.as_ref().map_or(0., |text| text.size().y + 20.);
        let room = (ui.ctx().content_rect().height() - TOPBAR - below - 24.).max(160.);
        // Lock the body height to the unfiltered 2-column height so typing never resizes the modal.
        let body_height = default_body_height().min(room);
        let max_single_lines = unfiltered_max_lines();

        let mut pending_action = RowAction::None;
        ScrollArea::vertical().max_height(body_height).min_scrolled_height(body_height).show(ui, |ui| {
            let left = ui.cursor().min;
            let half = WIDTH / 2.;
            if !query.is_empty() {
                if matches.is_empty() {
                    let center = pos2(left.x + WIDTH / 2., left.y + body_height / 2.);
                    theme::text(
                        ui.painter(),
                        center,
                        Align2::CENTER_CENTER,
                        &format!("No shortcuts matching “{trimmed}”"),
                        12.5,
                        MUTED,
                    );
                    ui.allocate_space(vec2(WIDTH, body_height));
                } else if matches.len() < max_single_lines {
                    // Strictly fewer vertical lines than the unfiltered 2-column layout -> clean 1-column list.
                    let area = Rect::from_min_size(left + vec2(0., 6.), vec2(WIDTH, f32::INFINITY));
                    let mut col_ui =
                        ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
                    for (idx, (group, shown)) in matches.iter().enumerate() {
                        let action =
                            row(&mut col_ui, idx % 2 == 0, shown, Some(group), &shortcuts, window.capturing);
                        if !matches!(action, RowAction::None) {
                            pending_action = action;
                        }
                    }
                    let content_h = (col_ui.min_rect().bottom() - left.y + 10.).max(body_height);
                    ui.allocate_space(vec2(WIDTH, content_h));
                } else {
                    // Balanced 2-column split so large result sets stay compact inside the same height.
                    let mid = matches.len().div_ceil(2);
                    let halves = [&matches[..mid], &matches[mid..]];
                    let bottom = halves.iter().enumerate().map(|(col_idx, items)| {
                        let area =
                            Rect::from_min_size(left + vec2(half * col_idx as f32, 6.), vec2(half, f32::INFINITY));
                        let mut col_ui =
                            ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
                        for (idx, (group, shown)) in items.iter().enumerate() {
                            let action =
                                row(&mut col_ui, idx % 2 == 0, shown, Some(group), &shortcuts, window.capturing);
                            if !matches!(action, RowAction::None) {
                                pending_action = action;
                            }
                        }
                        col_ui.min_rect().bottom()
                    });
                    let content_h = (bottom.fold(left.y, f32::max) + 10. - left.y).max(body_height);
                    ui.painter().vline(left.x + half, left.y..=left.y + content_h, theme::SEP);
                    ui.allocate_space(vec2(WIDTH, content_h));
                }
            } else {
                let bottom = COLUMNS.iter().enumerate().map(|(n, groups)| {
                    let area = Rect::from_min_size(left + vec2(half * n as f32, 6.), vec2(half, f32::INFINITY));
                    let mut col_ui =
                        ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
                    for (name, rows) in groups {
                        let (title, _) = col_ui.allocate_exact_size(vec2(half, GROUP_TITLE), Sense::hover());
                        let at = title.left_bottom() + vec2(14., -7.);
                        theme::text(col_ui.painter(), at, Align2::LEFT_BOTTOM, name, 11., MUTED);
                        for (idx, shown) in rows.iter().enumerate() {
                            let action = row(&mut col_ui, idx % 2 == 0, shown, None, &shortcuts, window.capturing);
                            if !matches!(action, RowAction::None) {
                                pending_action = action;
                            }
                        }
                    }
                    col_ui.min_rect().bottom()
                });
                let content_h = (bottom.fold(left.y, f32::max) + 10. - left.y).max(body_height);
                ui.painter().vline(left.x + half, left.y..=left.y + content_h, theme::SEP);
                ui.allocate_space(vec2(WIDTH, content_h));
            }
        });
        match pending_action {
            RowAction::Capture(s) => {
                window.capturing = if window.capturing == Some(s) { None } else { Some(s) };
                window.conflict = None;
                window.error.clear();
            }
            RowAction::ResetOne(s) => {
                self.apply_binding(ui.ctx(), window, &shortcuts, s, Some(s.standard()));
            }
            RowAction::None => {}
        }

        let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), Sense::hover());
        ui.painter().hline(line.x_range(), line.center().y, theme::SEP);

        if let Some((target, keys, other)) = window.conflict {
            Frame::NONE.fill(theme::rgb(0x26221c)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.set_width(WIDTH - 28.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.label(
                        RichText::new(format!("{keys} is already used by “{}”.", other.name()))
                            .size(12.)
                            .color(AMBER),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        if dialog_button(ui, "Cancel", 68., false, INK).clicked() {
                            window.conflict = None;
                        }
                        if dialog_button(ui, "Replace", 76., true, INK).clicked() {
                            self.apply_binding(ui.ctx(), window, &shortcuts, target, Some(keys));
                        }
                    });
                });
            });
            let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), Sense::hover());
            ui.painter().hline(line.x_range(), line.center().y, theme::SEP);
        }

        if let Some(text) = problems {
            let (place, response) = ui.allocate_exact_size(vec2(WIDTH, text.size().y + 20.), Sense::hover());
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, text.text()));
            ui.painter().galley(place.min + vec2(14., 14.), text.clone(), AMBER);
        }
        Frame::NONE.inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
            ui.set_width(WIDTH - 28.);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let hint = format!("Opens {FILE}. Only changed shortcuts are saved there.");
                if dialog_button(ui, "Open file…", 104., false, INK).on_hover_text(hint).clicked() {
                    self.change_shortcuts(ui.ctx(), window, &shortcuts);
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
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let tip = if window.capturing.is_some() {
                        "Press new keys · Esc cancels · Backspace clears"
                    } else {
                        "Click a key to rebind · Right-click resets"
                    };
                    ui.label(RichText::new(tip).size(11.5).color(MUTED));
                });
            });
        });
        !closed && (escaped_capture || window.capturing.is_some() || !ui.input(|i| i.key_pressed(Key::Escape)))
    }

    /// Resets the file, or puts back what it was before.
    fn write_shortcuts(&mut self, ctx: &Context, window: &mut Window, undo: bool) {
        let (text, before) = match window.before.clone() {
            Some(before) if undo => (before, None),
            // Not even an unreadable file keeps Reset from working.
            _ => (Shortcuts::default().overrides_file(), self.load_shortcuts_text().ok().flatten()),
        };
        match self.save_shortcuts_text(&text) {
            Ok(()) => {
                window.before = before;
                window.error.clear();
                window.capturing = None;
                window.conflict = None;
            }
            Err(e) => window.error = format!("Could not save {FILE}. {e}."),
        }
        self.read_shortcuts(ctx);
    }

    fn change_shortcuts(&mut self, ctx: &Context, window: &mut Window, current: &Shortcuts) {
        window.error.clear();
        match self.shortcuts_file_to_edit(current) {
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
