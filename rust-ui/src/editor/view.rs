//! Draws the visible lines of a file and turns keys and the pointer into edits.
//!
//! Submodules: `input` (actions, keys and completion) and `paint` (viewport, hunks and menus).
mod input;
mod paint;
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
use input::Keys;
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
