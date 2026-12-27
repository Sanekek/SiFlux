//! Find and replace in code: one list of matches through every file of the sketch, and "go to line".
use super::text::{Lines, Splice, is_word};
use crate::{
    App, Project,
    libraries::{self, Files},
    shortcuts::Shortcut,
    theme::*,
};
use eframe::egui::{
    text::{CCursor, CCursorRange, LayoutJob, TextFormat},
    text_edit::TextEditState,
    *,
};
use std::{collections::BTreeMap, ops::Range};

/// More matches than this do not help anyone, and a list of them would be slow.
const LIMIT: usize = 2000;
const ROW: f32 = 24.;
const FIELD_ID: &str = "editor-find";
const REPLACE_ID: &str = "editor-replace";
/// Behind every match in the code, and behind the one that is shown.
const FOUND: Color32 = rgb(0x2e3753);
const CURRENT: Color32 = rgb(0x4a5c96);

/// The length of `query` at the start of `text`, in any case.
fn starts_with(text: &str, query: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for wanted in query.chars() {
        let (_, c) = chars.next()?;
        let same = c.eq_ignore_ascii_case(&wanted)
            || !(c.is_ascii() && wanted.is_ascii()) && c.to_lowercase().eq(wanted.to_lowercase());
        if !same {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(i, _)| i))
}

#[derive(Clone, Default, PartialEq)]
struct Query {
    text: String,
    case: bool,
    word: bool,
    libraries: bool,
}

impl Query {
    fn next(&self, text: &str, mut from: usize) -> Option<Range<usize>> {
        loop {
            let rest = &text[from..];
            let (at, len) = if self.case {
                (rest.find(&self.text)?, self.text.len())
            } else {
                rest.char_indices().find_map(|(i, _)| Some((i, starts_with(&rest[i..], &self.text)?)))?
            };
            let found = from + at..from + at + len;
            // A name must not go on past an end of the match that is part of a name itself.
            let joined = |a: Option<char>, b: Option<char>| a.is_some_and(is_word) && b.is_some_and(is_word);
            let hit = &text[found.clone()];
            if !self.word
                || !joined(text[..found.start].chars().next_back(), hit.chars().next())
                    && !joined(hit.chars().next_back(), text[found.end..].chars().next())
            {
                return Some(found);
            }
            from = found.start + hit.chars().next().map_or(1, char::len_utf8);
        }
    }
    /// Every match in a text, also those that are too many for the list.
    fn all(&self, text: &str) -> Vec<Range<usize>> {
        let mut from = 0;
        let next = || {
            let found = self.next(text, from).filter(|_| !self.text.is_empty())?;
            from = found.end;
            Some(found)
        };
        std::iter::from_fn(next).collect()
    }
}

struct Match {
    /// Index in `Found::names`.
    file: usize,
    /// From 0.
    line: usize,
    /// Bytes in the file.
    bytes: Range<usize>,
    line_start: usize,
}

enum Row {
    File(usize, usize),
    Match(usize),
}

/// The matches of a query, with the texts they were found in.
#[derive(Default)]
struct Found {
    query: Query,
    active: String,
    files: BTreeMap<String, String>,
    libraries: Vec<(String, Files)>,
    names: Vec<String>,
    matches: Vec<Match>,
    rows: Vec<Row>,
    /// The places come from the code helper, which knows more about a name than its letters.
    uses: bool,
}

impl Found {
    fn is_current(&self, query: &Query, project: &Project, active: &str) -> bool {
        // An open library file is searched even when the other library files are not.
        let same_scope = self.active == active || libraries::split_key(active).is_none() && !self.in_library();
        let mut found = self.libraries.iter();
        self.query == *query
            && (same_scope || self.uses)
            && self.files == project.files
            && project
                .libraries
                .iter()
                .filter_map(|library| Some((&library.dir, library.files()?)))
                .all(|(dir, files)| found.next().is_some_and(|(old, texts)| old == dir && texts == files))
            && found.next().is_none()
    }
    fn in_library(&self) -> bool {
        libraries::split_key(&self.active).is_some()
    }
    fn new(query: &Query, project: &Project, active: &str) -> Self {
        let mut found = Self {
            query: query.clone(),
            active: active.into(),
            files: project.files.clone(),
            libraries: project
                .libraries
                .iter()
                .filter_map(|library| Some((library.dir.clone(), library.files()?.clone())))
                .collect(),
            ..Default::default()
        };
        if query.text.is_empty() {
            return found;
        }
        let main = project.main();
        let own = project.files.keys().filter(|name| **name != main).cloned();
        let mut names: Vec<_> = std::iter::once(main.clone()).chain(own).collect();
        for (dir, files) in &found.libraries {
            let keys = files.keys().map(|path| libraries::key(dir, path));
            names.extend(keys.filter(|key| query.libraries || key == active));
        }
        for name in names {
            let Some(text) = project.text(&name) else { continue };
            let first = found.matches.len();
            let (mut line, mut line_start, mut from) = (0, 0, 0);
            while found.matches.len() < LIMIT
                && let Some(bytes) = query.next(text, from)
            {
                let before = &text[from..bytes.start];
                line += before.matches('\n').count();
                line_start = before.rfind('\n').map_or(line_start, |i| from + i + 1);
                from = bytes.end;
                found.matches.push(Match { file: found.names.len(), line, bytes, line_start });
            }
            found.close(name, first);
        }
        found
    }
    /// The matches from `first` on are all of a file.
    fn close(&mut self, name: String, first: usize) {
        let count = self.matches.len() - first;
        if count > 0 {
            self.rows.push(Row::File(self.names.len(), count));
            self.rows.extend((first..first + count).map(Row::Match));
            self.names.push(name);
        }
    }
}

/// What the search asks the editor to do.
enum Action {
    Line(usize),
    Code,
    /// Show the current match, and leave the search for the code if true.
    Show(bool),
    Missing,
    /// Replace the current match, or all of them if true.
    Replace(bool),
}

#[derive(Default)]
pub struct Search {
    query: Query,
    /// What takes the place of the matches, if the panel offers that.
    with: String,
    replacing: bool,
    line: String,
    /// The field asks for a line.
    go: bool,
    /// Take the keyboard, and select the old text if true.
    focus: Option<bool>,
    open: bool,
    /// Find again, backwards if true.
    pub again: Option<bool>,
    /// Where the cursor was in the shown file, in bytes. Typing finds the first match from there.
    from: usize,
    at: Option<usize>,
    /// Bring the current match into view in the list.
    scroll: bool,
    /// A file that is open only because the search went through it.
    visiting: Option<String>,
    found: Found,
}

impl Search {
    pub fn start(&mut self, go: bool) {
        self.go = go;
        self.focus = Some(true);
        if go {
            self.open = false;
        }
    }
    pub fn start_replacing(&mut self) {
        self.start(false);
        self.replacing = true;
    }
    /// List the places where a name is used.
    pub fn show_uses(&mut self, project: &Project, active: &str, name: &str, uses: &[(String, Range<usize>)]) {
        self.query = Query { text: name.into(), case: true, word: true, libraries: true };
        let empty = Query::default();
        self.found = Found { query: self.query.clone(), uses: true, ..Found::new(&empty, project, active) };
        let mut from = 0;
        while from < uses.len() {
            let tab = &uses[from].0;
            let count = uses[from..].iter().take_while(|(other, _)| other == tab).count();
            let first = self.found.matches.len();
            if let Some(text) = project.text(tab) {
                let lines = Lines::new(text);
                for (_, bytes) in &uses[from..from + count] {
                    let line = lines.of(bytes.start);
                    let line_start = lines.start(line);
                    let file = self.found.names.len();
                    self.found.matches.push(Match { file, line, bytes: bytes.clone(), line_start });
                }
            }
            self.found.close(tab.clone(), first);
            from += count;
        }
        (self.open, self.go, self.replacing, self.at) = (true, false, false, None);
        self.focus = Some(false);
    }
    pub fn close(&mut self) {
        (self.open, self.go, self.focus, self.visiting) = (false, false, None, None);
    }
    /// Escape leaves the search first.
    pub fn takes_escape(&self) -> bool {
        self.open || self.go
    }
    /// The matches to show in a file: line, bytes and color.
    pub fn marks(&self, name: &str) -> impl Iterator<Item = (usize, Range<usize>, Color32)> {
        let file = self.found.names.iter().position(|n| self.open && n == name);
        self.found
            .matches
            .iter()
            .enumerate()
            .filter(move |(_, m)| Some(m.file) == file)
            .map(|(i, m)| (m.line, m.bytes.clone(), if self.at == Some(i) { CURRENT } else { FOUND }))
    }
    fn refresh(&mut self, project: &Project, active: &str) -> bool {
        if self.found.is_current(&self.query, project, active) {
            return false;
        }
        self.found = Found::new(&self.query, project, active);
        let here = |m: &Match| self.found.names[m.file] == active;
        let matches = &self.found.matches;
        // Typing never leaves the shown file. Enter does.
        self.at = matches
            .iter()
            .position(|m| here(m) && m.bytes.start >= self.from)
            .or_else(|| matches.iter().position(here));
        self.scroll = true;
        true
    }
    /// Move to the next match in the list, or from a place in the shown file if none is current.
    fn step(&mut self, active: &str, back: bool) -> bool {
        let count = self.found.matches.len();
        if count == 0 {
            return false;
        }
        let next = match self.at {
            Some(at) if back => at + count - 1,
            Some(at) => at + 1,
            None => {
                let key = |m: &Match| (self.found.names[m.file].as_str(), m.bytes.start);
                let mut matches = self.found.matches.iter();
                if back {
                    matches.rposition(|m| key(m).0 == active && key(m).1 < self.from).unwrap_or(count - 1)
                } else {
                    matches.position(|m| key(m).0 == active && key(m).1 >= self.from).unwrap_or(0)
                }
            }
        };
        self.at = Some(next % count);
        self.scroll = true;
        true
    }
    fn show(
        &mut self,
        ui: &mut Ui,
        bar: Rect,
        project: &Project,
        active: &str,
        selected: Range<usize>,
    ) -> (Rect, Option<Action>) {
        let id = Id::new(FIELD_ID);
        let press = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if press(Modifiers::CTRL, Key::G) {
            self.start(true);
        }
        if press(Modifiers::CTRL, Key::F) {
            self.start(false);
        }
        if press(Modifiers::CTRL, Key::H) {
            self.start_replacing();
        }
        let mut action = None;
        let text = project.text(active).map_or("", |text| text);
        let focused = ui.memory(|m| m.has_focus(id));
        if !self.go && !self.open && (focused || self.focus.is_some()) {
            self.open = true;
            self.from = selected.start;
            let words = text.get(selected.clone()).unwrap_or_default();
            if self.focus.is_some() && !words.is_empty() && !words.contains('\n') && words.len() <= 256 {
                self.query.text = words.into();
            }
            // The old matches may belong to another place.
            self.found = Found::default();
        }
        if self.takes_escape() && press(Modifiers::NONE, Key::Escape) {
            action = Some(if self.open && self.at.is_some() { Action::Show(true) } else { Action::Code });
            self.close();
        }
        // Modifiers that are held but not asked for do not stop a match, so ask for Shift first.
        let again =
            [(Modifiers::SHIFT, true), (Modifiers::NONE, false)].into_iter().find_map(|(modifiers, back)| {
                let enter = self.open && focused && press(modifiers, Key::Enter);
                (enter || press(modifiers, Key::F3)).then_some(back)
            });
        let again = self.again.take().or(again);
        let list = [(Key::ArrowUp, true), (Key::ArrowDown, false)];
        let again = again.or_else(|| {
            list.into_iter()
                .find_map(|(key, back)| (self.open && focused && press(Modifiers::NONE, key)).then_some(back))
        });

        // At rest it is only an icon. In use it extends to the left, over tabs if it has to.
        let used = focused || self.open || self.focus.is_some();
        let width = if used { (bar.width() - 160.).clamp(90., 240.) } else { 20. };
        let r = Rect::from_center_size(bar.right_center() - vec2(12. + width / 2., 0.), vec2(width, 30.));
        if !used {
            let area = r.expand2(vec2(5., 0.));
            let button = ui.interact(area, Id::new("find-in-sketch"), Sense::click());
            button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), "Find in sketch"));
            let lit = button.hovered() || button.has_focus();
            if lit {
                ui.painter().rect(area, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
            }
            paint_search_icon(ui.painter(), r.center(), if lit { INK } else { MUTED });
            if button.on_hover_text(Shortcut::Find.hint(ui.ctx(), "Find in sketch")).clicked() {
                self.start(false);
                ui.ctx().request_repaint();
            }
        } else {
            let (edit, hint) = if self.go {
                (TextEdit::singleline(&mut self.line).char_limit(6), "Go to line…")
            } else {
                (TextEdit::singleline(&mut self.query.text).char_limit(256), "Search code…")
            };
            let field = search_line(ui, r, id, edit, hint);
            if let Some(all) = self.focus.take() {
                field.request_focus();
                if all && let Some(mut state) = TextEditState::load(ui.ctx(), id) {
                    let end = if self.go { &self.line } else { &self.query.text }.chars().count();
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
                    state.store(ui.ctx(), id);
                }
                ui.ctx().request_repaint();
            }
            if field.lost_focus() && std::mem::take(&mut self.go) && ui.input(|i| i.key_pressed(Key::Enter)) {
                action = self.line.parse().ok().map(Action::Line);
            }
        }
        if self.open {
            if self.refresh(project, active)
                && self.at.is_some()
                && !ui.memory(|m| m.has_focus(Id::new(REPLACE_ID)))
            {
                action = Some(Action::Show(false));
            }
            if again.is_some_and(|back| self.step(active, back)) {
                action = Some(Action::Show(false));
            }
            action = self.panel(ui, r, bar, project, active).or(action);
        } else if let Some(back) = again {
            self.from = if back { selected.start } else { selected.end };
            self.refresh(project, active);
            self.at = None;
            if self.step(active, back) {
                action = Some(Action::Show(true));
            } else if !self.query.text.is_empty() {
                action = Some(Action::Missing);
            }
        }
        (r, action)
    }
    /// The options and the list of matches below the field.
    fn panel(&mut self, ui: &Ui, field: Rect, bar: Rect, project: &Project, active: &str) -> Option<Action> {
        let mut action = None;
        let width = (bar.width() * 0.6).clamp(280.0_f32.min(bar.width()), 460.);
        let height = (ui.max_rect().bottom() - bar.bottom() - 70.).clamp(ROW * 3., ROW * 14.);
        let place = pos2(field.right() - width, bar.bottom() + 4.);
        let frame = Frame::menu(ui.style()).inner_margin(6);
        let shown = Area::new(Id::new("editor-find-panel"))
            .fade_in(false)
            .order(Order::Foreground)
            .fixed_pos(place)
            .show(ui.ctx(), |ui| {
                frame.show(ui, |ui| {
                    ui.set_width(width - 14.);
                    ui.spacing_mut().item_spacing.y = 0.;
                    action = self.options(ui, project, active);
                    if self.replacing {
                        action = self.replacement(ui).or(action.take());
                    }
                    ui.add_space(5.);
                    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), SEP);
                    ui.add_space(5.);
                    if self.found.rows.is_empty() {
                        let note = if self.query.text.is_empty() {
                            "Searches the whole sketch"
                        } else if !self.query.libraries && !project.libraries.is_empty() {
                            "Nothing here. Try Libraries"
                        } else {
                            "Nothing found"
                        };
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                        let note = fit_label(ui.painter(), note, &FontId::monospace(12.), rect.width() - 12.);
                        let at = rect.left_center() + vec2(6., 0.);
                        text(ui.painter(), at, Align2::LEFT_CENTER, &note, 12., MUTED);
                    } else if let Some(index) = self.list(ui, height, project) {
                        self.at = Some(index);
                        action = Some(Action::Show(true));
                    }
                });
            });
        let area = shown.response.rect;
        let left = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos().is_some_and(|pos| !area.contains(pos) && !field.contains(pos))
        });
        if left {
            self.close();
        }
        if self.focus.is_some() {
            ui.ctx().request_repaint();
        }
        action
    }
    fn options(&mut self, ui: &mut Ui, project: &Project, active: &str) -> Option<Action> {
        let mut action = None;
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.), Sense::hover());
        let mut x = row.left();
        let query = &mut self.query;
        let replace = Shortcut::Replace.hint(ui.ctx(), "Replace");
        let choices = [
            ("Aa", 34., "Match case", &mut query.case, true),
            ("Word", 48., "Whole words only", &mut query.word, true),
            ("Libraries", 84., "Search libraries too", &mut query.libraries, !project.libraries.is_empty()),
            ("→", 30., &replace, &mut self.replacing, true),
        ];
        for (label, width, hover, on, shown) in choices {
            if !shown {
                continue;
            }
            let r = Rect::from_min_size(pos2(x, row.top()), vec2(width, row.height()));
            let button = toggle(ui, r, label, *on).on_hover_text(hover);
            button.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *on, hover));
            if button.clicked() {
                *on = !*on;
                self.focus = Some(false);
            }
            x += width + 4.;
        }
        let count = self.found.matches.len();
        let mut right = row.right();
        for (label, hover, back) in [("↓", "Next · Enter", false), ("↑", "Previous · Shift+Enter", true)] {
            let r = Rect::from_min_max(pos2(right - 26., row.top()), pos2(right, row.bottom()));
            let button = ui.add_enabled_ui(count > 0, |ui| flat(ui, r, label, false)).inner.on_hover_text(hover);
            if button.clicked() {
                self.focus = Some(false);
                if self.step(active, back) {
                    action = Some(Action::Show(false));
                }
            }
            right = r.left() - 4.;
        }
        if count > 0 {
            let more = if count == LIMIT { "+" } else { "" };
            let total = match self.at {
                Some(at) => format!("{} of {count}{more}", at + 1),
                None => format!("{count}{more} found"),
            };
            let label = fit_label(ui.painter(), &total, &FontId::monospace(12.), right - 6. - x);
            text(ui.painter(), pos2(right - 4., row.center().y), Align2::RIGHT_CENTER, &label, 12., MUTED);
        }
        action
    }
    /// The text to put in place of the matches.
    fn replacement(&mut self, ui: &mut Ui) -> Option<Action> {
        ui.add_space(4.);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
        let mut action = None;
        let mut right = row.right();
        let id = Id::new(REPLACE_ID);
        let enter = ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        for (label, width, tip, all) in
            [("All", 40., "Replace every match", true), ("Replace", 70., "Replace this match · Enter", false)]
        {
            let r = Rect::from_min_max(pos2(right - width, row.top() + 1.), pos2(right, row.bottom() - 1.));
            let enabled = if all { !self.found.matches.is_empty() } else { self.at.is_some() };
            let id = ui.id().with(("replace", all));
            let button = ui.add_enabled_ui(enabled, |ui| {
                ui.push_id(id, |ui| flat(ui, r, label, false)).inner.on_hover_text(tip)
            });
            if button.inner.clicked() || enter && !all && enabled {
                action = Some(Action::Replace(all));
            }
            right = r.left() - 4.;
        }
        let field = Rect::from_min_max(row.min, pos2(right - 2., row.bottom()));
        ui.painter().rect(field, 2., FIELD, BUTTON_BORDER, StrokeKind::Inside);
        let edit = TextEdit::singleline(&mut self.with).id(id).char_limit(256).frame(false);
        let hint = RichText::new("Replace with…").color(MUTED);
        let edit = edit.hint_text(hint).desired_width(field.width() - 16.).vertical_align(Align::Center);
        let edit = pane(ui, field.shrink2(vec2(8., 4.)), "replace-field").add(edit);
        field_hover(ui.painter(), field, &edit);
        action
    }
    /// Draws the matches by file and returns the one that was clicked.
    fn list(&mut self, ui: &mut Ui, height: f32, project: &Project) -> Option<usize> {
        let mut clicked = None;
        let Found { rows, matches, names, .. } = &self.found;
        let height = height.min(rows.len() as f32 * ROW);
        // The popup only offers the height that it had before, so ask for more when the list grows.
        let mut area = ScrollArea::vertical().id_salt("found").max_height(height).min_scrolled_height(height);
        if std::mem::take(&mut self.scroll) {
            let row = rows.iter().position(|row| matches!(row, Row::Match(i) if Some(*i) == self.at));
            let top = row.map_or(0., |row| (row as f32 + 0.5) * ROW - height / 2.);
            area = area.vertical_scroll_offset(top.max(0.));
        }
        scroll_style(ui);
        area.show_rows(ui, ROW, rows.len(), |ui, visible| {
            for row in &rows[visible] {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let index = match row {
                    Row::File(file, count) => {
                        let count = count.to_string();
                        let right = rect.right_center() - vec2(8., 0.);
                        let p = ui.painter();
                        let name = libraries::tab_label(&names[*file]).to_string();
                        let name = fit_label(p, &name, &FontId::monospace(12.), rect.width() - 50.);
                        text(p, rect.left_center() + vec2(6., 0.), Align2::LEFT_CENTER, &name, 12., TEAL);
                        text(p, right, Align2::RIGHT_CENTER, &count, 11., MUTED);
                        continue;
                    }
                    Row::Match(index) => *index,
                };
                let found = &matches[index];
                let Some(code) = project.text(&names[found.file]) else { continue };
                let res = ui.interact(rect, ui.id().with(("match", index)), Sense::click());
                let (before, hit, after) = excerpt(code, found);
                let number = (found.line + 1).to_string();
                res.widget_info(|| {
                    let label = format!("Line {number}: {before}{hit}{after}");
                    WidgetInfo::selected(WidgetType::SelectableLabel, true, self.at == Some(index), label)
                });
                let p = ui.painter().with_clip_rect(rect.shrink2(vec2(4., 0.)).intersect(ui.clip_rect()));
                if self.at == Some(index) {
                    p.rect_filled(rect, 2., rgb(0x2b2f3d));
                } else if res.hovered() || res.has_focus() {
                    p.rect_filled(rect, 2., rgb(0x292a2d));
                }
                let gutter = rect.left_center() + vec2(44., 0.);
                text(&p, gutter, Align2::RIGHT_CENTER, &number, 11., rgb(0x85898e));
                let mut job = LayoutJob::default();
                let font_id = FontId::monospace(12.);
                let plain = TextFormat { font_id: font_id.clone(), color: MUTED, ..Default::default() };
                let background = if self.at == Some(index) { CURRENT } else { FOUND };
                let marked = TextFormat { font_id, color: Color32::WHITE, background, ..Default::default() };
                job.append(&before, 0., plain.clone());
                job.append(hit, 0., marked);
                job.append(after, 0., plain);
                let line = p.layout_job(job);
                p.galley(gutter + vec2(12., -line.size().y / 2.), line, INK);
                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    clicked = Some(index);
                }
            }
        });
        clicked
    }
}

/// The line of a match in three parts, cut so that the match can be seen.
fn excerpt<'a>(code: &'a str, found: &Match) -> (String, &'a str, &'a str) {
    let before = code[found.line_start..found.bytes.start].trim_start();
    let skip = before.chars().count().saturating_sub(24);
    let before =
        if skip > 0 { format!("…{}", before.chars().skip(skip).collect::<String>()) } else { before.into() };
    let after = &code[found.bytes.end..];
    let end = after.char_indices().take(80).find(|(_, c)| matches!(c, '\r' | '\n')).map(|(i, _)| i);
    let end = end.or_else(|| after.char_indices().nth(80).map(|(i, _)| i)).unwrap_or(after.len());
    (before, &code[found.bytes.clone()], &after[..end])
}

impl App {
    /// Draws the search at the end of the bar and returns its place.
    pub(crate) fn code_search(&mut self, ui: &mut Ui, bar: Rect) -> Rect {
        let selected = self.editor.selection(&self.active);
        let (r, action) = self.editor.search.show(ui, bar, &self.project, &self.active, selected);
        match action {
            Some(Action::Line(line)) => self.editor.goto(line),
            Some(Action::Code) => self.editor.focus(),
            Some(Action::Show(leave)) => self.show_match(ui.ctx(), leave),
            Some(Action::Missing) => self.notice = "No match in this sketch".into(),
            Some(Action::Replace(all)) => self.replace_matches(all),
            None => {}
        }
        r
    }
    fn replace_matches(&mut self, all: bool) {
        let search = &mut self.editor.search;
        let mut places: BTreeMap<String, Vec<Range<usize>>> = BTreeMap::new();
        for (i, found) in search.found.matches.iter().enumerate() {
            if all || search.at == Some(i) {
                places.entry(search.found.names[found.file].clone()).or_default().push(found.bytes.clone());
                if !all {
                    // Go on behind the new text.
                    search.from = found.bytes.start + search.with.len();
                }
            }
        }
        if all && search.found.matches.len() == LIMIT {
            let names = self.project.files.keys().cloned().collect::<Vec<_>>();
            let names = names.into_iter().chain(std::mem::take(&mut places).into_keys()).collect::<Vec<_>>();
            for name in names {
                if let Some(text) = self.project.text(&name) {
                    places.insert(name, search.query.all(text));
                }
            }
            places.retain(|_, ranges| !ranges.is_empty());
        }
        let with = search.with.clone();
        let (mut count, mut files, mut kept) = (0, 0, 0);
        for (name, ranges) in places {
            let editable = libraries::split_key(&name)
                .is_none_or(|(dir, _)| self.project.library(dir).is_some_and(|l| l.edited.is_some()));
            let Some(text) = self.project.text(&name).filter(|_| editable) else {
                kept += ranges.len();
                continue;
            };
            (count, files) = (count + ranges.len(), files + 1);
            let splices = ranges.into_iter().map(|range| Splice::new(range, with.clone())).collect();
            let typed = self.editor.change(&name, text, splices);
            self.typed(&name, typed);
        }
        let plural =
            |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        self.notice =
            format!("Replaced {} in {}", plural(count, "match", "matches"), plural(files, "file", "files"));
        if kept > 0 {
            self.notice
                .push_str(&format!(" · {} in original libraries left alone", plural(kept, "match", "matches")));
        }
    }
    fn show_match(&mut self, ctx: &Context, leave: bool) {
        let search = &mut self.editor.search;
        let Some(found) = search.at.and_then(|at| search.found.matches.get(at)) else { return };
        let name = &search.found.names[found.file];
        let bytes = found.bytes.clone();
        search.from = found.bytes.start;
        if *name != self.active {
            // Going through many files must not leave a tab for each.
            let passed = search.visiting.take();
            self.panes.tabs.retain(|tab| Some(tab) != passed.as_ref() || tab == name);
            if !self.panes.tabs.contains(name) {
                search.visiting = Some(name.clone());
            }
            self.active = name.clone();
        }
        if leave {
            search.close();
        }
        self.editor.select(bytes, leave);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, query: &str, case: bool, word: bool) -> Vec<(usize, Range<usize>)> {
        let mut project = Project::new("Sketch");
        project.files = [(project.main(), text.to_owned())].into();
        let query = Query { text: query.into(), case, word, libraries: false };
        let found = Found::new(&query, &project, &project.main());
        for m in &found.matches {
            let (_, hit, after) = excerpt(text, m);
            assert_eq!(hit, &text[m.bytes.clone()]);
            assert!(!after.contains(['\r', '\n']));
        }
        let ranges = found.matches.iter().map(|m| m.bytes.clone()).collect::<Vec<_>>();
        assert!(ranges.len() == LIMIT || ranges == query.all(text));
        let column = |m: &Match, at: usize| text[m.line_start..at].chars().count();
        let place = |m: &Match| (m.line, column(m, m.bytes.start)..column(m, m.bytes.end));
        found.matches.iter().map(place).collect()
    }

    #[test]
    fn matches_follow_case_words_and_unicode() {
        let text = "int LED = 1;\r\n// µ led_2 café\r\nled(LED, CAFÉ);";
        assert_eq!(found(text, "led", false, false), [(0, 4..7), (1, 5..8), (2, 0..3), (2, 4..7)]);
        assert_eq!(found(text, "led", true, false), [(1, 5..8), (2, 0..3)]);
        assert_eq!(found(text, "led", false, true), [(0, 4..7), (2, 0..3), (2, 4..7)]);
        assert_eq!(found(text, "café", false, false), [(1, 11..15), (2, 9..13)]);
        assert_eq!(found(text, "µ", false, true), [(1, 3..4)]);
        // Signs beside a name do not make it part of a word.
        assert_eq!(found(text, "(led", false, true), [(2, 3..7)]);
        assert_eq!(found("aaaa", "aa", false, false), [(0, 0..2), (0, 2..4)]);
        assert!(found(text, "", false, false).is_empty() && found(text, "missing", false, false).is_empty());
        assert!(found("é", "éé", false, false).is_empty());
    }

    #[test]
    fn many_matches_and_long_lines_stay_bounded() {
        assert_eq!(found(&"x".repeat(LIMIT + 10), "x", false, false).len(), LIMIT);
        let text = format!("{}needle{}", "é ".repeat(100), " é".repeat(100));
        let mut project = Project::new("Sketch");
        project.files = [(project.main(), text.clone())].into();
        let query = Query { text: "NEEDLE".into(), ..Default::default() };
        let found = Found::new(&query, &project, &project.main());
        let (before, hit, after) = excerpt(&text, &found.matches[0]);
        assert_eq!(hit, "needle");
        assert!(before.starts_with('…') && before.chars().count() == 25 && after.chars().count() == 80);
    }
}
