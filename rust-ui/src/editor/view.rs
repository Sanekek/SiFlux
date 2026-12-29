//! Draws the visible lines of a file and turns keys and the pointer into edits.
//!
//! Sections: marks, syntax colors and squiggles (`Marks`, `Clicks`, `job`, `squiggle`); keymap
//! and actions (`Act`, `Keys`); `impl Editor` rendering and input (`edit`, `edit_page`, `lines`,
//! `finish`, `follow_typing`, `event`, `key`, `paint`, `hunk_buttons`, `tips`, `menu`).
use super::{
    Ask, Editor, FONT_SIZES, Typed,
    assist::{Taken, name_at},
    command::{Change, Style, View},
    page::{By, Kind, Page, Problem, Row, Severity},
    syntax::{self, Token},
    text::{Caret, Carets, Lines, Move, Splice, at_column, column, go, indent, is_word, word},
    whole,
};
use crate::{
    debugger::{Debugger, panel},
    shell::{item, separator},
    shortcuts::Shortcut,
    theme::*,
};
use eframe::egui::{
    text::{CCursor, LayoutJob, TextFormat},
    text_selection::visuals::paint_text_cursor,
    *,
};
use std::{ops::Range, sync::Arc};

const SELECTED: Color32 = rgb(0x2f4470);
const SAME: Color32 = rgb(0x2a2d36);
const ERROR: Color32 = rgb(0xff7b85);
const ADDED: Color32 = rgb(0x15281f);
const REMOVED: Color32 = rgb(0x331d21);
const WHITE_HAZE: Color32 = Color32::from_rgba_premultiplied(14, 14, 14, 14);
/// Seconds that the pointer rests on a name before anyone looks it up.
const REST: f64 = 0.35;

/// What the rest of the window adds to a file.
pub struct Marks<'a> {
    pub debugger: &'a Debugger,
    /// The file as the debugger names it, if the sketch can stop in it.
    pub file: Option<String>,
    /// Other files of the sketch, whose names are offered too.
    pub others: Vec<&'a str>,
    /// Places that mean a pin which is pointed at, here or in the wiring.
    pub pins: Vec<Range<usize>>,
}

/// Presses at one place that follow each other select characters, words or lines.
#[derive(Default)]
pub struct Clicks {
    count: usize,
    time: f64,
    pos: Pos2,
    /// What the first press selected. Dragging goes on from there.
    from: Range<usize>,
}

fn color(kind: syntax::Kind) -> Color32 {
    match kind {
        syntax::Kind::Comment => rgb(0x98a2ac),
        syntax::Kind::Text => rgb(0xb7d1aa),
        syntax::Kind::Number | syntax::Kind::Constant => rgb(0xe0bc91),
        syntax::Kind::Keyword => rgb(0xc6afe3),
        syntax::Kind::Type => rgb(0x8fd0c6),
        syntax::Kind::Directive => rgb(0xb2bfdf),
        syntax::Kind::Call => rgb(0xa7cde7),
        syntax::Kind::Name => INK,
    }
}

/// A line with its colors. Tabs become blanks, so that a column on screen is a character here.
fn job(
    line: &str,
    start: usize,
    tokens: &[Token],
    font: &FontId,
    tab: usize,
    composing: Option<(usize, &str)>,
) -> LayoutJob {
    let mut job = LayoutJob { break_on_newline: false, ..Default::default() };
    job.wrap.max_width = f32::INFINITY;
    let mut at = 0;
    let mut cells = 0;
    let mut push = |job: &mut LayoutJob, range: Range<usize>, color| {
        let mut text = String::with_capacity(range.len());
        for c in line[range].chars() {
            let blanks = tab - cells % tab;
            match c {
                '\t' => text.extend(std::iter::repeat_n(' ', blanks)),
                c if c.is_control() => text.push('·'),
                c => text.push(c),
            }
            cells += if c == '\t' { blanks } else { 1 };
        }
        job.append(&text, 0., TextFormat::simple(font.clone(), color));
    };
    let mut parts: Vec<(Range<usize>, Color32)> = Vec::new();
    for token in tokens {
        let range =
            token.range.start.saturating_sub(start).min(line.len())..(token.range.end - start).min(line.len());
        if range.start > at {
            parts.push((at..range.start, INK));
        }
        at = range.end.max(at);
        parts.push((range, color(token.kind)));
    }
    parts.push((at..line.len(), INK));
    for (range, color) in parts {
        match composing
            .filter(|(place, _)| range.contains(place) || *place == line.len() && range.end == line.len())
        {
            Some((place, new)) if !job.text.contains(new) || new.is_empty() => {
                push(&mut job, range.start..place, color);
                let line = Stroke::new(1_f32, INK);
                job.append(new, 0., TextFormat { underline: line, ..TextFormat::simple(font.clone(), INK) });
                push(&mut job, place..range.end, color);
            }
            _ => push(&mut job, range, color),
        }
    }
    job
}

/// The line below a problem.
fn squiggle(from: Pos2, to: f32, color: Color32) -> Shape {
    let count = ((to - from.x) / 2.5).ceil().max(3.) as usize;
    let points = (0..=count).map(|i| from + vec2(i as f32 * 2.5, if i % 2 == 0 { 1.2 } else { -1.2 }));
    Shape::line(points.collect(), Stroke::new(1.2_f32, color))
}

pub fn severity_color(severity: Severity) -> Color32 {
    match severity {
        Severity::Error => ERROR,
        Severity::Warning => AMBER,
        Severity::Hint => MUTED,
    }
}

/// What a key asks for.
enum Act {
    Change(Change, Kind),
    Select(Carets),
    Undo(bool),
    Scroll(f32),
    Fold(bool),
    FoldAll(bool),
    Ask(Ask),
    Suggest,
    Name(Range<usize>),
    None,
}

/// How far a page is, and how the platform names its keys.
struct Keys {
    page_rows: isize,
    tab: usize,
    mac: bool,
}

impl Keys {
    fn movement(&self, key: Key, m: Modifiers) -> Option<Move> {
        let word = if self.mac { m.alt } else { m.command };
        let far = self.mac && m.command;
        if m.alt && !self.mac {
            return None;
        }
        Some(match key {
            Key::ArrowLeft if far => Move::LineStart,
            Key::ArrowRight if far => Move::LineEnd,
            Key::ArrowUp if far && !m.alt => Move::Start,
            Key::ArrowDown if far && !m.alt => Move::End,
            Key::ArrowLeft if word => Move::WordLeft,
            Key::ArrowRight if word => Move::WordRight,
            Key::ArrowLeft => Move::Left,
            Key::ArrowRight => Move::Right,
            Key::ArrowUp if !m.command && !m.alt => Move::Rows(-1),
            Key::ArrowDown if !m.command && !m.alt => Move::Rows(1),
            Key::PageUp if !m.command => Move::Rows(-self.page_rows),
            Key::PageDown if !m.command => Move::Rows(self.page_rows),
            Key::Home if m.command => Move::Start,
            Key::End if m.command => Move::End,
            Key::Home => Move::LineStart,
            Key::End => Move::LineEnd,
            _ => return None,
        })
    }

    fn act(&self, page: &Page, key: Key, m: Modifiers) -> Act {
        let command = |act: &dyn Fn(&View) -> Option<Change>| {
            page.view(self.tab, act).map_or(Act::None, |change| Act::Change(change, Kind::Command))
        };
        let select = |carets: Option<Carets>| carets.map_or(Act::None, Act::Select);
        let (cmd, alt, shift) = (m.command, m.alt, m.shift);
        let head = page.carets.main().head;
        if let Some(step) = self.movement(key, m) {
            let row = |line, by| page.line_from(line, by);
            let carets = page.carets.map(|c| go(&page.text, &page.lines, c, step, shift, self.tab, row));
            return Act::Select(carets);
        }
        match (key, cmd, alt, shift) {
            (Key::ArrowUp | Key::ArrowDown, false, true, false) => command(&|v| v.move_lines(key == Key::ArrowUp)),
            (Key::ArrowUp | Key::ArrowDown, false, true, true) => {
                command(&|v| Some(v.copy_lines(key == Key::ArrowUp)))
            }
            (Key::ArrowUp | Key::ArrowDown, true, true, _) => {
                let edge = if key == Key::ArrowUp { page.carets.all().first() } else { page.carets.all().last() };
                let Some(edge) = edge else { return Act::None };
                let by = if key == Key::ArrowUp { -1 } else { 1 };
                let Some(line) = page.line_from(page.lines.of(edge.head), by) else { return Act::None };
                let caret = go(&page.text, &page.lines, edge, Move::Rows(by), false, self.tab, |_, _| Some(line));
                Act::Select(page.carets.with(caret))
            }
            (Key::ArrowUp, true, ..) => Act::Scroll(1.),
            (Key::ArrowDown, true, ..) => Act::Scroll(-1.),
            (Key::Enter, false, ..) => command(&|v| Some(v.enter())),
            (Key::Enter, true, ..) => command(&|v| Some(v.open_line(shift))),
            (Key::Tab, false, false, false) => command(&|v| Some(v.tab())),
            (Key::Tab, false, false, true) => command(&|v| Some(v.outdent())),
            (Key::OpenBracket | Key::CloseBracket, true, false, true) => Act::Fold(key == Key::OpenBracket),
            (Key::OpenBracket, true, false, false) => command(&|v| Some(v.outdent())),
            (Key::CloseBracket, true, false, false) => command(&|v| Some(v.indent())),
            (Key::Backslash | Key::Pipe, true, false, true) => {
                select(page.view(self.tab, |v| v.other_bracket()).map(|at| Carets::one(Caret::at(at))))
            }
            (Key::Num0, true, true, _) => Act::FoldAll(true),
            (Key::J, true, true, _) => Act::FoldAll(false),
            (Key::Backspace | Key::Delete, ..) => {
                let word = if self.mac { alt } else { cmd };
                let change = if self.mac && cmd {
                    // To the start or end of the line.
                    let carets = page.carets.map(|c| {
                        let line = page.lines.range(&page.text, page.lines.of(c.head));
                        let to = if key == Key::Backspace { line.start } else { line.end };
                        if c.is_empty() { Caret::new(to, c.head) } else { *c }
                    });
                    let ranges = carets.all().iter().map(|c| Splice::new(c.range(), "")).collect::<Vec<_>>();
                    let back = carets.map(|c| Caret::at(super::text::moved(c.range().end, &ranges, true)));
                    Change { splices: ranges, carets: back }
                } else {
                    page.view(self.tab, |v| v.delete(key == Key::Backspace, word))
                };
                Act::Change(change, Kind::Deleting)
            }
            (Key::Slash | Key::Questionmark, true, false, _) => command(&|v| v.comment()),
            (Key::K, true, false, true) => command(&|v| Some(v.delete_lines())),
            (Key::D, true, false, false) => select(page.view(self.tab, |v| v.next_same())),
            (Key::L, true, false, true) => select(page.view(self.tab, |v| v.all_same())),
            (Key::L, true, false, false) => {
                let end = |line: usize| {
                    if line + 1 < page.lines.count() { page.lines.start(line + 1) } else { page.text.len() }
                };
                select(Some(page.carets.map(|c| {
                    let range = c.range();
                    Caret::new(page.lines.start(page.lines.of(range.start)), end(page.lines.of(range.end)))
                })))
            }
            (Key::A, true, false, false) => Act::Select(whole(&page.text)),
            (Key::Z, true, false, _) => Act::Undo(!shift),
            (Key::Y, true, false, false) => Act::Undo(false),
            (Key::Space, _, false, false) if cmd || m.ctrl => Act::Suggest,
            (Key::Space, _, false, true) if cmd || m.ctrl => Act::Ask(Ask::Signature { at: head }),
            (Key::F12, false, false, false) => Act::Ask(Ask::Define { at: head }),
            (Key::F12, false, false, true) => Act::Ask(Ask::Uses { at: head }),
            (Key::F2, false, false, false) => name_at(page, head).map_or(Act::None, Act::Name),
            (Key::Period, true, false, false) => Act::Ask(Ask::Fix { at: head }),
            (Key::F, false, true, true) => Act::Ask(Ask::Format),
            _ => Act::None,
        }
    }
}

/// One line on screen.
struct Shown {
    line: usize,
    range: Range<usize>,
    y: f32,
    galley: Arc<Galley>,
}

impl Shown {
    fn x(&self, cell: usize) -> f32 {
        self.galley.pos_from_cursor(CCursor::new(cell)).min.x
    }
}

impl Editor {
    /// Show a file and return its new text when the user changed it.
    pub fn edit(&mut self, ui: &mut Ui, name: &str, text: &str, marks: &Marks) -> Option<Typed> {
        let now = ui.input(|i| i.time);
        let mut page = self.pages.remove(name).unwrap_or_else(|| Page::new(name, text));
        page.sync(text, now);
        let typed = self.edit_page(ui, name, &mut page, marks, now);
        self.pages.insert(name.into(), page);
        typed
    }

    fn edit_page(&mut self, ui: &mut Ui, name: &str, page: &mut Page, marks: &Marks, now: f64) -> Option<Typed> {
        let area = ui.max_rect();
        let digits = page.lines.count().to_string().len().max(4) as f32;
        let gutter =
            Rect::from_min_max(area.min + vec2(0., 8.), pos2(area.left() + 22. + digits * 8., area.bottom() - 4.));
        ui.painter().rect_filled(gutter, 0., PANEL);
        let margin = marks.file.as_ref().map(|_| {
            let res = ui.interact(gutter, Id::new("breakpoints"), Sense::click());
            res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Breakpoints"));
            res.on_hover_cursor(CursorIcon::PointingHand)
        });
        let strip = Rect::from_min_max(gutter.right_top(), pos2(gutter.right() + 12., gutter.bottom()));
        let folder = ui.interact(strip, Id::new("folds"), Sense::click());
        let near = ui.rect_contains_pointer(gutter.union(strip));
        // Ctrl and the wheel change the size of the text, one step for each notch.
        let wheel = ui.input(|i| i.zoom_delta());
        if wheel != 1. && ui.rect_contains_pointer(area) && ui.is_enabled() {
            self.wheel += wheel.ln() * 5.;
            let steps = self.wheel.trunc();
            self.wheel -= steps;
            self.font_size = (self.font_size + steps).clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
        }
        let font = FontId::monospace(self.font_size);
        let (row_height, cell) = ui.fonts_mut(|f| (f.row_height(&font).round(), f.glyph_width(&font, '0')));
        let id = Id::new(("source", self.session, name));
        let inner = Rect::from_min_max(pos2(strip.right(), area.top() + 12.), area.max - vec2(6., 4.));
        let mut body = pane(ui, inner, "body");
        let margins = Margins {
            gutter,
            strip,
            numbers: ui.painter().with_clip_rect(gutter.union(strip)),
            margin,
            folder,
            near,
        };
        ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false])
            .show_viewport(&mut body, |ui, viewport| {
                self.lines(ui, name, page, marks, now, &margins, viewport, (font, row_height, cell), id)
            })
            .inner
    }

    #[expect(clippy::too_many_arguments)]
    fn lines(
        &mut self,
        ui: &mut Ui,
        name: &str,
        page: &mut Page,
        marks: &Marks,
        now: f64,
        margins: &Margins,
        viewport: Rect,
        (font, height, cell): (FontId, f32, f32),
        id: Id,
    ) -> Option<Typed> {
        let origin = ui.max_rect().min;
        let tab = self.tab_width;
        let size = |page: &Page| {
            let rows = page.rows.len() as f32 * height;
            // The last line can go up, but a short file does not scroll.
            let more = if rows > viewport.height() { viewport.height() * 0.4 } else { 0. };
            vec2((page.widest + 4) as f32 * cell, rows + more).max(viewport.size())
        };
        let response = ui.interact(Rect::from_min_size(origin, size(page)), id, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::text_edit(ui.is_enabled(), "", &page.text, name));
        let mut follow = false;
        let mut center = None;
        if let Some(line) = self.line_jump.take() {
            let at = page.lines.start(line.saturating_sub(1));
            self.jump = Some((at..at, true));
        }
        if let Some((range, focus)) = self.jump.take() {
            let edge = |mut at: usize| {
                at = at.min(page.text.len());
                while !page.text.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            page.select(Carets::one(Caret::new(edge(range.start), edge(range.end))));
            center = Some(page.lines.of(page.carets.main().range().start));
            self.moved_at = now;
            if focus {
                response.request_focus();
            }
        }
        if let Some(line) = self.reveal.take() {
            let y = origin.y + page.row(line - 1) as f32 * height;
            if !ui.clip_rect().shrink(height).y_range().contains(y + height / 2.) {
                center = Some(line - 1);
            }
        }

        // The pointer.
        let place = |ui: &Ui, page: &Page, pos: Pos2| -> usize {
            let row = ((pos.y - origin.y) / height).floor().clamp(0., page.rows.len() as f32 - 1.) as usize;
            let line = page.rows[..=row].iter().rev().chain(&page.rows).find_map(|row| match row {
                Row::Line(line) => Some(*line),
                Row::Gone(_) => None,
            });
            let range = page.lines.range(&page.text, line.unwrap_or_default());
            let code = &page.text[range.clone()];
            let job = job(code, range.start, page.syntax.within(&range), &font, tab, None);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let cell = galley.cursor_from_pos(vec2(pos.x - origin.x, height / 2.)).index;
            range.start + at_column(code, cell, tab)
        };
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let modifiers = ui.input(|i| i.modifiers);
        if (response.is_pointer_button_down_on() || response.clicked())
            && let Some(pos) = pointer
            && ui.input(|i| i.pointer.primary_down() || i.pointer.primary_pressed())
        {
            let at = place(ui, page, pos);
            if ui.input(|i| i.pointer.primary_pressed()) {
                response.request_focus();
                self.assist.close();
                let again = now - self.clicks.time < 0.4 && self.clicks.pos.distance(pos) < 5.;
                self.clicks.count = if again { self.clicks.count % 3 + 1 } else { 1 };
                (self.clicks.time, self.clicks.pos) = (now, pos);
                self.clicks.from = unit(page, at, self.clicks.count);
                let from = self.clicks.from.clone();
                let caret = Caret::new(from.start, from.end);
                let carets = if modifiers.command && self.clicks.count == 1 {
                    self.asks.push(Ask::Define { at });
                    Carets::one(caret)
                } else if modifiers.alt {
                    page.carets
                        .without(at)
                        .filter(|_| self.clicks.count == 1)
                        .unwrap_or_else(|| page.carets.with(caret))
                } else if modifiers.shift {
                    let anchor = page.carets.main().anchor;
                    self.clicks.from = anchor..anchor;
                    Carets::one(Caret::new(anchor, at))
                } else {
                    Carets::one(caret)
                };
                page.select(carets);
                self.moved_at = now;
            } else if ui.input(|i| i.pointer.is_moving()) || !ui.clip_rect().contains(pos) {
                let (from, to) = (self.clicks.from.clone(), unit(page, at, self.clicks.count));
                let caret = if to.start < from.start {
                    Caret::new(from.end, to.start)
                } else {
                    Caret::new(from.start, to.end.max(from.end))
                };
                if caret.range() != page.carets.main().range() && self.clicks.pos.distance(pos) > 2. {
                    let carets = if modifiers.alt && page.carets.len() > 1 {
                        page.carets.with(caret)
                    } else {
                        Carets::one(caret)
                    };
                    page.select(carets);
                    self.moved_at = now;
                    follow = true;
                }
                if !ui.clip_rect().contains(pos) {
                    // Outside of the view the text goes on moving.
                    ui.scroll_to_rect(Rect::from_center_size(pos, Vec2::splat(1.)), None);
                    ui.ctx().request_repaint();
                }
            }
        }
        if response.secondary_clicked()
            && let Some(pos) = pointer
        {
            let at = place(ui, page, pos);
            if !page.carets.all().iter().any(|c| c.range().contains(&at)) {
                page.select(Carets::one(Caret::at(at)));
            }
            response.request_focus();
        }

        // The keyboard.
        let mut typed: Option<Typed> = None;
        if std::mem::take(&mut self.grab) {
            response.request_focus();
        }
        if ui.is_enabled() && response.has_focus() {
            let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
            let keys = Keys {
                page_rows: ((ui.clip_rect().height() / height) as isize - 2).max(1),
                tab,
                mac: ui.ctx().os().is_mac(),
            };
            let queued = std::mem::take(&mut self.queued);
            for event in queued.into_iter().chain(ui.input(|i| i.filtered_events(&filter))) {
                let done = self.event(ui, page, marks, &keys, event, height);
                if let Some(new) = self.finish(page, marks, done, now) {
                    let own = typed.as_ref().is_none_or(|t| t.own) && new.own;
                    typed = Some(Typed { own, ..new });
                }
                follow |= self.moved_at == now;
            }
        } else if !self.assist.has_pointer(ui) {
            self.composing.clear();
            self.queued.clear();
            self.assist.close();
        }

        ui.expand_to_include_rect(Rect::from_min_size(origin, size(page)));
        let caret = self.paint(ui, name, page, marks, margins, &response, origin, &font, height, cell);
        if let Some(line) = center {
            let y = origin.y + page.row(line) as f32 * height;
            // A match far to the right has to be seen too.
            let x = if self.moved_at == now { caret.left() } else { origin.x };
            let rect = Rect::from_min_size(pos2(x, y), vec2(cell, height));
            ui.scroll_to_rect(rect, Some(Align::Center));
        } else if follow {
            ui.scroll_to_rect(caret.expand2(vec2(cell * 3., 2.)), None);
        }

        if let Some((hunk, keep)) = self.hunk_buttons(ui, page, origin, height) {
            let own = page.decide(Some(hunk), keep, now);
            if !keep {
                typed = Some(Typed { text: page.text.clone(), own, removed: page.removed() });
            }
            ui.ctx().request_repaint();
        }
        self.tips(ui, page, marks, &response, origin, height, &font, now);
        self.menu(ui, page, &response);
        if self.assist.show(ui, caret, id)
            && let Some(done) = self.accept(page)
        {
            let new = self.finish(page, marks, done, now);
            response.request_focus();
            typed = new.or(typed);
        }
        if let Some((at, name)) = self.assist.ask_name(ui, caret, id) {
            self.asks.push(Ask::Rename { at, name });
            response.request_focus();
        }
        self.line = page.lines.of(page.carets.main().head);
        self.column = page.text[page.lines.start(self.line)..page.carets.main().head].chars().count();
        typed
    }

    /// Do what an event asked for.
    fn finish(&mut self, page: &mut Page, marks: &Marks, done: Done, now: f64) -> Option<Typed> {
        let (change, kind, closers) = match done {
            Done::Nothing => return None,
            Done::Undone(own) => {
                self.moved_at = now;
                return Some(Typed { text: page.text.clone(), own, removed: page.removed() });
            }
            Done::Change(change, kind, closers) => (change, kind, closers),
        };
        if change.splices.iter().any(|s| s.text.contains('\0')) {
            self.notice = "Files cannot contain NUL characters".into();
            return None;
        }
        self.moved_at = now;
        let changed = !change.splices.is_empty();
        page.commit(change, kind, By::User, now);
        page.set_closers(closers);
        self.follow_typing(page, marks, changed.then_some(kind));
        if !changed {
            return None;
        }
        self.notice.clear();
        Some(Typed { text: page.text.clone(), own: true, removed: false })
    }

    /// Open, narrow or close the lists of names and parameters.
    fn follow_typing(&mut self, page: &Page, marks: &Marks, changed: Option<Kind>) {
        let at = page.carets.main().head;
        if self.assist.has_signature() {
            self.asks.push(Ask::Signature { at });
        }
        self.assist.filter(page);
        if changed.is_some()
            && let Some(start) = self.assist.wants_more(page)
        {
            self.asks.push(Ask::Complete { at, start });
        }
        if changed != Some(Kind::Typing) || !page.code || page.syntax.is_prose(&page.text, at) {
            return;
        }
        let before = &page.text[..at];
        let start = word(&page.text, at).start;
        let member = before.ends_with('.') || before.ends_with("->") || before.ends_with("::");
        // A number such as 1.5 has no members.
        let number = before[..start].trim_end_matches('.').ends_with(|c: char| c.is_ascii_digit())
            && !before.contains(')')
            && word(&page.text, start.saturating_sub(1)).start < start
            && before[word(&page.text, start.saturating_sub(1)).start..].starts_with(|c: char| c.is_ascii_digit());
        let named = before[start..].starts_with(|c: char| is_word(c) && !c.is_ascii_digit());
        if (named || member) && !number && !self.assist.is_for(start) {
            self.suggest(page, marks);
        }
        if before.ends_with(['(', ',']) {
            self.asks.push(Ask::Signature { at });
        }
    }

    fn suggest(&mut self, page: &Page, marks: &Marks) {
        let at = page.carets.main().head;
        let start = word(&page.text[..at], at).start;
        self.assist.open(page, &marks.others, at);
        self.asks.push(Ask::Complete { at, start });
    }

    /// Put in the entry that is selected in the list.
    fn accept(&mut self, page: &Page) -> Option<Done> {
        let (item, range) = match self.assist.take(page)? {
            Taken::Name(item, range) => (item, range),
            Taken::Fix(fix) => {
                self.chosen = Some(fix);
                return None;
            }
        };
        let typed = &page.text[range.clone()];
        let call = item.detail.starts_with('(')
            && !page.text[range.end..].starts_with('(')
            && !item.insert.ends_with(')');
        let into = call && !item.detail.starts_with("()");
        let text = if call { format!("{}()", item.insert) } else { item.insert.clone() };
        // Other carets behind the same letters get it too.
        let words = page.carets.all().iter().filter(|c| c.is_empty() && page.text[..c.head].ends_with(typed));
        let splices: Vec<_> = words.map(|c| Splice::new(c.head - typed.len()..c.head, text.clone())).collect();
        let carets =
            page.carets.map(|c| Caret::at(super::text::moved(c.head, &splices, true) - usize::from(into)));
        let closers = if into { carets.all().iter().map(|c| c.head).collect() } else { Vec::new() };
        if into {
            self.asks.push(Ask::Signature { at: carets.main().head });
        }
        Some(Done::Change(Change { splices, carets }, Kind::Command, closers))
    }

    fn event(&mut self, ui: &Ui, page: &mut Page, marks: &Marks, keys: &Keys, event: Event, height: f32) -> Done {
        let tab = keys.tab;
        let command = |change| Done::Change(change, Kind::Command, Vec::new());
        match event {
            Event::Copy | Event::Cut => {
                let (text, lines) = page.view(tab, |v| v.copied());
                self.copied_lines = lines.then(|| text.replace('\r', ""));
                ui.ctx().copy_text(text);
                if event == Event::Copy {
                    return Done::Nothing;
                }
                command(page.view(tab, |v| if lines { v.delete_lines() } else { v.delete(true, false) }))
            }
            Event::Paste(text) if !text.is_empty() => {
                let lines = self.copied_lines.as_ref().is_some_and(|copied| *copied == text.replace('\r', ""));
                let lines = lines && page.carets.all().iter().all(Caret::is_empty);
                command(page.view(tab, |v| if lines { v.insert_lines(&text) } else { v.insert(&text) }))
            }
            Event::Text(text) if !matches!(text.as_str(), "" | "\n" | "\r") => {
                self.composing.clear();
                let mut chars = text.chars();
                let (change, closers) = match (chars.next(), chars.next()) {
                    (Some(c), None) => page.view(tab, |v| v.type_char(c, page.closers())),
                    _ => (page.view(tab, |v| v.insert(&text)), Vec::new()),
                };
                Done::Change(change, Kind::Typing, closers)
            }
            Event::Ime(ime) => match ime {
                ImeEvent::Preedit(text) if !matches!(text.as_str(), "\n" | "\r") => {
                    self.composing = text;
                    let selected = page.carets.all().iter().any(|c| !c.is_empty()) && !self.composing.is_empty();
                    if selected { command(page.view(tab, |v| v.delete(true, false))) } else { Done::Nothing }
                }
                ImeEvent::Commit(text) if !matches!(text.as_str(), "" | "\n" | "\r") => {
                    self.composing.clear();
                    Done::Change(page.view(tab, |v| v.insert(&text)), Kind::Typing, Vec::new())
                }
                ImeEvent::Disabled => {
                    self.composing.clear();
                    Done::Nothing
                }
                _ => Done::Nothing,
            },
            // While something is composed, these keys belong to it.
            Event::Key { .. } if !self.composing.is_empty() => Done::Nothing,
            Event::Key { key, pressed: true, modifiers, .. } => {
                self.key(ui, page, marks, keys, key, modifiers, height)
            }
            _ => Done::Nothing,
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn key(
        &mut self,
        ui: &Ui,
        page: &mut Page,
        marks: &Marks,
        keys: &Keys,
        key: Key,
        modifiers: Modifiers,
        height: f32,
    ) -> Done {
        if self.assist.has_list() && modifiers.is_none() {
            let step = match key {
                Key::ArrowUp => -1,
                Key::ArrowDown => 1,
                Key::PageUp => -9,
                Key::PageDown => 9,
                Key::Enter | Key::Tab => return self.accept(page).unwrap_or(Done::Nothing),
                _ => 0,
            };
            if step != 0 && self.assist.step(step) {
                return Done::Nothing;
            }
        }
        if key == Key::Escape {
            if self.assist.is_open() {
                self.assist.close();
            } else if page.carets.len() > 1 {
                page.select(Carets::one(page.carets.main()));
            }
            return Done::Nothing;
        }
        match keys.act(page, key, modifiers) {
            Act::Change(change, kind) => Done::Change(change, kind, Vec::new()),
            Act::Select(carets) => Done::Change(Change { splices: Vec::new(), carets }, Kind::Command, Vec::new()),
            Act::Undo(back) => {
                self.assist.close();
                page.undo(back).map_or(Done::Nothing, Done::Undone)
            }
            Act::Scroll(rows) => {
                ui.scroll_with_delta_animation(vec2(0., rows * height), style::ScrollAnimation::none());
                Done::Nothing
            }
            Act::Fold(close) => {
                page.fold_here(close);
                Done::Nothing
            }
            Act::FoldAll(close) => {
                page.fold_all(close);
                Done::Nothing
            }
            Act::Ask(ask) => {
                self.asks.push(ask);
                Done::Nothing
            }
            Act::Suggest => {
                self.suggest(page, marks);
                Done::Nothing
            }
            Act::Name(at) => {
                let name = page.text[at.clone()].to_owned();
                self.assist.rename = Some(super::assist::Rename { at, name, focus: true });
                Done::Nothing
            }
            Act::None => Done::Nothing,
        }
    }

    /// Draw everything in view. Returns where the main caret is.
    #[expect(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        ui: &Ui,
        name: &str,
        page: &mut Page,
        marks: &Marks,
        margins: &Margins,
        response: &Response,
        origin: Pos2,
        font: &FontId,
        height: f32,
        cell: f32,
    ) -> Rect {
        let tab = self.tab_width;
        let clip = ui.clip_rect();
        let painter = ui.painter();
        let first = ((clip.top() - origin.y) / height).floor().max(0.) as usize;
        let last = (((clip.bottom() - origin.y) / height).ceil().max(0.) as usize).min(page.rows.len());
        let main = page.carets.main();
        let main_line = page.lines.of(main.head);
        let band = |y: f32| Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + height));
        let (mut back, mut front) = (Vec::new(), Vec::new());
        let mut shown = Vec::new();
        for row in first.min(last)..last {
            let y = origin.y + row as f32 * height;
            match page.rows[row] {
                Row::Line(line) => {
                    let range = page.lines.range(&page.text, line);
                    let code = &page.text[range.clone()];
                    let composing = (line == main_line && !self.composing.is_empty())
                        .then(|| (main.head - range.start, self.composing.as_str()));
                    let job = job(code, range.start, page.syntax.within(&range), font, tab, composing);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    shown.push(Shown { line, range, y, galley });
                }
                Row::Gone(index) => {
                    back.push(Shape::rect_filled(band(y), 0., REMOVED));
                    let old = page.gone[index].replace('\t', &" ".repeat(tab));
                    let galley = painter.layout_no_wrap(old, font.clone(), rgb(0xc99a9d));
                    front.push(Shape::galley(pos2(origin.x, y), galley, INK));
                    text(
                        &margins.numbers,
                        pos2(margins.gutter.right() - 8., y + height / 2.),
                        Align2::RIGHT_CENTER,
                        "−",
                        13.,
                        ERROR,
                    );
                }
            }
        }
        let pointed = margins.margin.as_ref().and_then(|res| Some((res.hover_pos()?.y, res.clicked())));
        let current = marks.file.as_deref().and_then(|file| marks.debugger.line(file));
        let style = Style::of(&page.text, tab);
        let mut hint = None;
        let stop_here = Shortcut::Breakpoint.hint(ui.ctx(), "Stop here");
        let selections: Vec<_> = page.carets.all().iter().filter(|c| !c.is_empty()).map(Caret::range).collect();
        let selected_word = Some(main.range()).filter(|r| !r.is_empty() && word(&page.text, r.start) == *r);
        let pair = page.view(tab, |v| v.other_bracket()).map(|other| {
            let at = main.head;
            let own = if page.syntax.pair_at(at).is_some() { at } else { at - 1 };
            [own, other]
        });
        let mut guide = 0;
        for part in &shown {
            let (line, y) = (part.line, part.y);
            let code = &page.text[part.range.clone()];
            let to_cell =
                |at: usize| column(code, at.clamp(part.range.start, part.range.end) - part.range.start, tab);
            let area = |range: &Range<usize>| {
                let (from, to) = (part.x(to_cell(range.start)), part.x(to_cell(range.end)));
                Rect::from_min_max(pos2(origin.x + from, y), pos2(origin.x + to, y + height))
            };
            if page.hunks.iter().any(|h| h.lines.contains(&line)) {
                back.push(Shape::rect_filled(band(y), 0., ADDED));
                text(
                    &margins.numbers,
                    pos2(margins.strip.right() - 4., y + height / 2.),
                    Align2::RIGHT_CENTER,
                    "+",
                    12.,
                    GREEN,
                );
            }
            if line == main_line {
                back.push(Shape::rect_filled(
                    band(y),
                    0.,
                    if page.reviewing() { WHITE_HAZE } else { rgb(0x242629) },
                ));
            }
            let here = current.filter(|(at, _)| *at == line + 1).map(|(_, here)| here);
            if let Some(here) = here {
                back.push(Shape::rect_filled(band(y), 0., if here { rgb(0x453a22) } else { rgb(0x2b3428) }));
            }
            // Thin lines at each step of the indentation. An empty line goes on with those above.
            if !code.trim().is_empty() {
                let blank = indent(code);
                guide = column(blank, blank.len(), tab).div_ceil(style.width.max(1));
            }
            for step in 1..guide {
                let x = origin.x + (step * style.width) as f32 * cell;
                back.push(Shape::vline(x, y..=y + height, Stroke::new(1_f32, rgb(0x25272a))));
            }
            for range in &selections {
                if range.start <= part.range.end && range.end >= part.range.start {
                    let mut rect = area(range);
                    // The line ending is selected too.
                    if range.end > part.range.end {
                        rect.max.x += cell / 2.;
                    }
                    back.push(Shape::rect_filled(rect, 0., SELECTED));
                }
            }
            if let Some(chosen) = &selected_word {
                for (i, hit) in code.match_indices(&page.text[chosen.clone()]) {
                    let range = part.range.start + i..part.range.start + i + hit.len();
                    if range != *chosen && word(&page.text, range.start) == range {
                        back.push(Shape::rect_filled(area(&range), 2., SAME));
                    }
                }
            }
            // A key in this frame can have moved them.
            let whole = |range: &&Range<usize>| page.text.get((*range).clone()).is_some();
            let inside = |r: &&Range<usize>| part.range.start <= r.start && r.end <= part.range.end;
            for range in marks.pins.iter().filter(inside).filter(whole) {
                let edge = Stroke::new(1_f32, TEAL.gamma_multiply(0.55));
                back.push(Shape::rect_filled(area(range), 2., TEAL.gamma_multiply(0.16)));
                back.push(Shape::rect_stroke(area(range), 2., edge, StrokeKind::Outside));
            }
            for (_, range, color) in self.search.marks(name).filter(|(at, ..)| *at == line) {
                back.push(Shape::rect_filled(area(&range), 2., color));
            }
            for at in pair.into_iter().flatten().filter(|at| part.range.contains(at)) {
                let edge = Stroke::new(1_f32, rgb(0x70747b));
                back.push(Shape::rect_stroke(area(&(at..at + 1)), 1., edge, StrokeKind::Inside));
            }
            front.push(Shape::galley(pos2(origin.x, y), part.galley.clone(), INK));
            let mut worst = None;
            for problem in &page.problems {
                if problem.range.start > part.range.end || problem.range.end < part.range.start {
                    continue;
                }
                // Something at the end of a line still needs a place to point at.
                let mut rect = area(&problem.range);
                if rect.width() < cell {
                    rect.max.x = rect.min.x + cell;
                }
                if problem.range.end > part.range.start || problem.range.is_empty() {
                    let from = pos2(rect.left(), rect.bottom() - 2.);
                    front.push(squiggle(from, rect.right(), severity_color(problem.severity)));
                    worst = worst.max(Some(problem.severity));
                }
            }
            if page.is_folded(line) && page.fold_at(line).is_some() {
                let at = pos2(origin.x + part.galley.size().x + 8., y + 3.);
                let dots = Rect::from_min_size(at, vec2(26., height - 6.));
                front.push(Shape::rect_filled(dots, 2., rgb(0x303236)));
                for i in 0..3 {
                    front.push(Shape::circle_filled(dots.center() + vec2((i as f32 - 1.) * 5., 0.), 1.4, MUTED));
                }
            }

            // The margin.
            let middle = y + height / 2.;
            let numbers = &margins.numbers;
            let left = pos2(margins.gutter.left() + 9., middle);
            let over = |at: f32| (at - middle).abs() <= height / 2.;
            if let Some(reachable) = marks.file.as_ref().and_then(|f| marks.debugger.breakpoint(f, line + 1)) {
                panel::dot(numbers, left, reachable);
                if !reachable && pointed.is_some_and(|(at, _)| over(at)) {
                    hint = Some(panel::NO_CODE);
                }
            } else if pointed.is_some_and(|(at, _)| over(at)) {
                numbers.circle_filled(left, 4.6, rgb(0x6b3a40));
                hint = Some(stop_here.as_str());
            }
            if pointed.is_some_and(|(at, clicked)| clicked && over(at)) {
                self.toggled = Some(line + 1);
                self.grab = true;
            }
            let folded = page.is_folded(line);
            if page.fold_at(line).is_some() && (folded || margins.near) && here.is_none() {
                let c = pos2(margins.strip.center().x, middle);
                let hot = margins.folder.hover_pos().is_some_and(|pos| over(pos.y));
                let v = if folded { vec2(2.4, 0.) } else { vec2(0., 2.4) };
                let points = vec![c - v + v.rot90() * 1.6, c + v, c - v - v.rot90() * 1.6];
                numbers.add(Shape::line(points, Stroke::new(1.4_f32, if hot { INK } else { rgb(0x85898e) })));
            }
            let color = match worst {
                Some(Severity::Error) => ERROR,
                Some(Severity::Warning) => AMBER,
                _ if line == main_line => Color32::WHITE,
                _ => rgb(0x85898e),
            };
            let at = pos2(margins.gutter.right() - 8., middle);
            text(numbers, at, Align2::RIGHT_CENTER, &(line + 1).to_string(), 13., color);
            if let Some(here) = here {
                // Beside a breakpoint, the arrow covers the end of the margin.
                let tip = pos2(margins.gutter.right() + 7., middle);
                let arrow = [tip - vec2(8., 5.), tip, tip - vec2(8., -5.)];
                let color = if here { AMBER } else { GREEN };
                numbers.add(Shape::convex_polygon(arrow.to_vec(), color, Stroke::NONE));
            }
        }
        if margins.folder.clicked()
            && let Some(pos) = margins.folder.interact_pointer_pos()
            && let Some(part) = shown.iter().find(|part| part.y <= pos.y && pos.y < part.y + height)
        {
            page.toggle_fold(part.line);
            self.grab = true;
            ui.ctx().request_repaint();
        }
        if let (Some(res), Some(hint)) = (&margins.margin, hint) {
            res.clone().on_hover_text_at_pointer(hint);
        }
        painter.extend(back);
        painter.extend(front);

        // The carets, also of lines that are not in view.
        let typing = self.composing.chars().count();
        let place = |caret: &Caret| {
            let line = page.lines.of(caret.head);
            let y = origin.y + page.row(line) as f32 * height;
            let range = page.lines.range(&page.text, line);
            let cells = column(&page.text[range.clone()], caret.head - range.start, tab);
            let part = shown.iter().find(|part| part.line == line);
            let cells = cells + if line == main_line { typing } else { 0 };
            let x = part.map_or(cells as f32 * cell, |part| part.x(cells));
            Rect::from_min_size(pos2(origin.x + x, y), vec2(1., height))
        };
        let caret = place(&main);
        if response.has_focus() && ui.is_enabled() {
            let since = ui.input(|i| i.time) - self.moved_at;
            if ui.input(|i| i.focused) {
                for other in page.carets.all() {
                    paint_text_cursor(ui, painter, place(other), since);
                }
            }
            let global = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or_default();
            let ime = output::IMEOutput { rect: global * clip, cursor_rect: global * caret };
            ui.ctx().output_mut(|o| o.ime = Some(ime));
        }
        caret
    }

    /// Buttons to decide about the changes that are in view.
    fn hunk_buttons(&self, ui: &Ui, page: &Page, origin: Pos2, height: f32) -> Option<(usize, bool)> {
        let clip = ui.clip_rect();
        let mut decided = None;
        for (index, row) in page.hunk_rows.iter().enumerate() {
            let y = origin.y + *row as f32 * height;
            if y + height < clip.top() || y > clip.bottom() {
                continue;
            }
            // The line fades out below the words.
            let color = match page.rows.get(*row) {
                Some(Row::Gone(_)) => REMOVED,
                Some(Row::Line(line)) if *line == page.lines.of(page.carets.main().head) => {
                    ADDED.blend(WHITE_HAZE)
                }
                _ => ADDED,
            };
            let (end, solid) = (clip.right() - 14., clip.right() - 122.);
            let band = |from: f32, to: f32| Rect::from_x_y_ranges(from..=to, y..=y + height);
            let mut fade = Mesh::default();
            for (x, color) in [(solid - 28., Color32::TRANSPARENT), (solid, color)] {
                fade.colored_vertex(pos2(x, y), color);
                fade.colored_vertex(pos2(x, y + height), color);
            }
            fade.add_triangle(0, 1, 2);
            fade.add_triangle(1, 2, 3);
            ui.painter().add(fade);
            ui.painter().rect_filled(band(solid, clip.right()), 0., color);
            let undo_tip = if page.created && page.hunks.len() == 1 {
                "Remove this new file"
            } else {
                "Bring the old lines back"
            };
            for (label, tip, keep, rect) in [
                ("Keep", "Accept this change", true, band(end - 100., end - 50.)),
                ("Undo", undo_tip, false, band(end - 50., end)),
            ] {
                let res = ui.interact(rect, ui.id().with(("hunk", index, keep)), Sense::click());
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
                let hot = res.hovered() || res.has_focus();
                if hot {
                    ui.painter().rect_filled(rect.shrink2(vec2(2., 1.)), 2., Color32::from_white_alpha(22));
                }
                let color = if hot { INK } else { MUTED };
                text(ui.painter(), rect.center(), Align2::CENTER_CENTER, label, 12., color);
                if res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                    decided = Some((index, keep));
                }
            }
        }
        decided
    }

    /// What the pointer is on: a problem, a value of the stopped sketch, or a name.
    #[expect(clippy::too_many_arguments)]
    fn tips(
        &mut self,
        ui: &Ui,
        page: &Page,
        marks: &Marks,
        response: &Response,
        origin: Pos2,
        height: f32,
        font: &FontId,
        now: f64,
    ) {
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let over = response.hover_pos().filter(|_| !ui.input(|i| i.pointer.any_down())).and_then(|pos| {
            let row = ((pos.y - origin.y) / height).floor();
            let Some(Row::Line(line)) = page.rows.get(if row < 0. { usize::MAX } else { row as usize }) else {
                return None;
            };
            let range = page.lines.range(&page.text, *line);
            let code = &page.text[range.clone()];
            let job = job(code, range.start, &[], font, self.tab_width, None);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let x = pos.x - origin.x;
            (x <= galley.size().x + 12.).then(|| {
                let index = (0..galley.job.text.chars().count())
                    .find(|i| galley.pos_from_cursor(CCursor::new(i + 1)).min.x > x)
                    .unwrap_or(galley.job.text.chars().count());
                let at = range.start + at_column(code, index, self.tab_width);
                (at, pos2(origin.x, origin.y + row * height), range, galley)
            })
        });
        self.over = over.as_ref().map(|(at, ..)| *at);
        let Some((at, corner, range, galley)) = over else {
            (self.assist.resting, self.assist.hover) = (None, None);
            return;
        };
        let mut tips: Vec<(String, Color32)> = Vec::new();
        let fix_key = Some(Shortcut::Fix.label(ui.ctx())).filter(|key| !key.is_empty());
        let fix_key = fix_key.map(|key| key + "  ").unwrap_or_default();
        for problem in &page.problems {
            if problem.range.start <= at && at < problem.range.end.max(problem.range.start + 1) {
                tips.push((problem.message.clone(), severity_color(problem.severity)));
                tips.extend(problem.fix.as_ref().map(|fix| (format!("{fix_key}{fix}"), MUTED)));
            }
        }
        if marks.debugger.is_stopped()
            && let Some(value) = super::variable_at(&page.text, at).and_then(|name| marks.debugger.value(name))
        {
            tips.push((value, INK));
        }
        let named = name_at(page, at).filter(|range| page.code && range.contains(&at));
        if self.assist.resting.as_ref().map(|(range, ..)| range) != named.as_ref() {
            self.assist.hover = None;
            self.assist.resting = named.clone().map(|range| (range, now, false));
        }
        if let Some((_, since, asked)) = &mut self.assist.resting
            && !*asked
        {
            if now - *since >= REST {
                *asked = true;
                self.asks.push(Ask::Hover { at });
            } else {
                ui.ctx().request_repaint_after_secs((REST - (now - *since)) as f32 + 0.01);
            }
        }
        if let Some(name) = named.filter(|_| ui.input(|i| i.modifiers.command)) {
            // It is a link now.
            let line = &page.text[range.clone()];
            let x = |at: usize| {
                galley.pos_from_cursor(CCursor::new(column(line, at - range.start, self.tab_width))).min.x
            };
            let y = corner.y + height - 2.;
            ui.painter().hline(corner.x + x(name.start)..=corner.x + x(name.end), y, Stroke::new(1_f32, INK));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if let Some((_, about)) = &self.assist.hover {
            tips.push((about.clone(), INK));
        }
        if tips.is_empty() || self.assist.has_list() || response.context_menu_opened() {
            return;
        }
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(620.);
            for (index, (tip, color)) in tips.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
                let tip: String = tip.lines().take(24).collect::<Vec<_>>().join("\n");
                ui.add(Label::new(RichText::new(tip).monospace().size(12.5).color(*color)).wrap());
            }
        });
    }

    fn menu(&mut self, ui: &Ui, page: &Page, response: &Response) {
        let head = page.carets.main().head;
        context_menu(response, |ui| {
            let clipboard = [
                ("Cut", "Ctrl+X", ViewportCommand::RequestCut),
                ("Copy", "Ctrl+C", ViewportCommand::RequestCopy),
                ("Paste", "Ctrl+V", ViewportCommand::RequestPaste),
            ];
            for (label, key, request) in clipboard {
                if item(ui, label, key, true) {
                    self.grab = true;
                    ui.ctx().send_viewport_cmd(request);
                }
            }
            if item(ui, "Select all", "Ctrl+A", true) {
                self.press(Key::A, Modifiers::COMMAND);
            }
            if !page.code {
                return;
            }
            separator(ui);
            let named = name_at(page, head);
            let asks = [
                ("Go to definition", Shortcut::Definition, Ask::Define { at: head }),
                ("Find uses", Shortcut::Uses, Ask::Uses { at: head }),
            ];
            for (label, key, ask) in asks {
                if item(ui, label, &key.label(ui.ctx()), named.is_some()) {
                    self.asks.push(ask);
                }
            }
            if item(ui, "Rename…", &Shortcut::Rename.label(ui.ctx()), named.is_some()) {
                self.press(Key::F2, Modifiers::NONE);
            }
            let line = page.lines.range(&page.text, page.lines.of(head));
            let here = |p: &Problem| p.range.start <= line.end && line.start <= p.range.end;
            let fixable = page.problems.iter().any(|p| p.fix.is_some() && here(p));
            if item(ui, "Fix problem…", &Shortcut::Fix.label(ui.ctx()), fixable) {
                self.press(Key::Period, Modifiers::COMMAND);
            }
            separator(ui);
            if item(ui, "Toggle comment", &Shortcut::Comment.label(ui.ctx()), true) {
                self.press(Key::Slash, Modifiers::COMMAND);
            }
            if item(ui, "Format file", &Shortcut::Format.label(ui.ctx()), true) {
                self.asks.push(Ask::Format);
            }
        });
        let _ = ui;
    }
}

/// What a press selects: nothing yet, the word or the line there.
fn unit(page: &Page, at: usize, clicks: usize) -> Range<usize> {
    match clicks {
        2 => {
            let range = word(&page.text, at);
            if range.is_empty() {
                at..super::text::after(&page.text, at, false).min(line_end(&page.text, &page.lines, at)).max(at)
            } else {
                range
            }
        }
        3 => {
            let line = page.lines.of(at);
            let end = if line + 1 < page.lines.count() { page.lines.start(line + 1) } else { page.text.len() };
            page.lines.start(line)..end
        }
        _ => at..at,
    }
}

fn line_end(text: &str, lines: &Lines, at: usize) -> usize {
    lines.range(text, lines.of(at)).end
}

/// The parts of the margin beside the code.
struct Margins {
    gutter: Rect,
    strip: Rect,
    numbers: Painter,
    margin: Option<Response>,
    folder: Response,
    near: bool,
}

/// What came of an event.
enum Done {
    Change(Change, Kind, Vec<usize>),
    /// Undone or done again, and whether nothing in it is from another program.
    Undone(bool),
    Nothing,
}
