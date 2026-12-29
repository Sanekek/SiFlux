//! Editor keyboard/pointer actions, completion triggers and input handling.
use super::*;

/// What a key asks for.
pub(super) enum Act {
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
pub(super) struct Keys {
    pub(super) page_rows: isize,
    pub(super) tab: usize,
    pub(super) mac: bool,
}

impl Keys {
    pub(super) fn movement(&self, key: Key, m: Modifiers) -> Option<Move> {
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

    pub(super) fn act(&self, page: &Page, key: Key, m: Modifiers) -> Act {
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
                    let back = carets.map(|c| Caret::at(super::super::text::moved(c.range().end, &ranges, true)));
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

impl Editor {
    /// Open, narrow or close the lists of names and parameters.
    pub(super) fn follow_typing(&mut self, page: &Page, marks: &Marks, changed: Option<Kind>) {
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

    pub(super) fn suggest(&mut self, page: &Page, marks: &Marks) {
        let at = page.carets.main().head;
        let start = word(&page.text[..at], at).start;
        self.assist.open(page, &marks.others, at);
        self.asks.push(Ask::Complete { at, start });
    }

    /// Put in the entry that is selected in the list.
    pub(super) fn accept(&mut self, page: &Page) -> Option<Done> {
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
            page.carets.map(|c| Caret::at(super::super::text::moved(c.head, &splices, true) - usize::from(into)));
        let closers = if into { carets.all().iter().map(|c| c.head).collect() } else { Vec::new() };
        if into {
            self.asks.push(Ask::Signature { at: carets.main().head });
        }
        Some(Done::Change(Change { splices, carets }, Kind::Command, closers))
    }

    pub(super) fn event(
        &mut self,
        ui: &Ui,
        page: &mut Page,
        marks: &Marks,
        keys: &Keys,
        event: Event,
        height: f32,
    ) -> Done {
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
    pub(super) fn key(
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
                self.assist.rename = Some(super::super::assist::Rename { at, name, focus: true });
                Done::Nothing
            }
            Act::None => Done::Nothing,
        }
    }
}
