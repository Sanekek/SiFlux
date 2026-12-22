//! What typing and editing keys do to a text with carets. Every command is a function of its input.
use super::{
    syntax::{Kind, Syntax},
    text::{Caret, Carets, Lines, Splice, after, apply, at_column, before, column, indent, is_word, moved, word},
};
use std::ops::Range;

/// How a file is indented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub width: usize,
    pub tabs: bool,
}

impl Style {
    /// Follow the file if it is already indented with tabs.
    pub fn of(text: &str, width: usize) -> Self {
        let mut lines = text.lines().filter(|line| line.starts_with([' ', '\t'])).take(200);
        let (tabs, spaces) = lines.by_ref().fold((0, 0), |(tabs, spaces), line| {
            if line.starts_with('\t') { (tabs + 1, spaces) } else { (tabs, spaces + 1) }
        });
        Self { width, tabs: tabs > spaces }
    }
    fn unit(self) -> String {
        if self.tabs { "\t".into() } else { " ".repeat(self.width) }
    }
}

/// A text as the commands see it.
pub struct View<'a> {
    pub text: &'a str,
    pub lines: &'a Lines,
    pub syntax: &'a Syntax,
    pub carets: &'a Carets,
    pub style: Style,
    /// Only code has brackets that close themselves and comments.
    pub code: bool,
}

/// Splices for the old text and the carets in the new one.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub splices: Vec<Splice>,
    pub carets: Carets,
}

impl Change {
    /// Every caret goes behind what took its place.
    fn typed(view: &View, splices: Vec<Splice>) -> Self {
        let carets = view.carets.map(|c| Caret::at(moved(c.range().end, &splices, true)));
        Self { splices, carets }
    }
}

fn closing(c: char) -> Option<char> {
    Some(match c {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' | '\'' => c,
        _ => return None,
    })
}

impl View<'_> {
    fn eol(&self) -> &'static str {
        if self.text.contains("\r\n") { "\r\n" } else { "\n" }
    }
    /// Text from elsewhere with the line endings of this file.
    fn adapted(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n");
        if self.eol() == "\n" { text } else { text.replace('\n', "\r\n") }
    }
    /// Lines with a caret or a part of a selection. A selection that ends before a line leaves it out.
    fn touched(&self) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        for caret in self.carets.all() {
            let range = caret.range();
            let first = self.lines.of(range.start);
            let mut last = self.lines.of(range.end);
            if last > first && self.lines.start(last) == range.end {
                last -= 1;
            }
            out.extend((first..=last).filter(|line| !out.contains(line)).collect::<Vec<_>>());
        }
        out.sort_unstable();
        out
    }
    /// Runs of touched lines that follow each other.
    fn blocks(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for line in self.touched() {
            match out.last_mut() {
                Some(last) if last.end == line => last.end += 1,
                _ => out.push(line..line + 1),
            }
        }
        out
    }
    fn line(&self, line: usize) -> &str {
        self.lines.text(self.text, line)
    }
    /// The bytes of some lines with the ending of the last one.
    fn whole(&self, lines: &Range<usize>) -> Range<usize> {
        let end = if lines.end < self.lines.count() { self.lines.start(lines.end) } else { self.text.len() };
        self.lines.start(lines.start)..end
    }

    /// Put text at every caret. As many lines as carets go to one caret each.
    pub fn insert(&self, text: &str) -> Change {
        let text = self.adapted(text);
        let parts: Vec<&str> = text.lines().collect();
        let each = self.carets.len() > 1 && parts.len() == self.carets.len();
        let splices = self.carets.all().iter().enumerate();
        let splices = splices.map(|(i, c)| Splice::new(c.range(), if each { parts[i] } else { &text })).collect();
        Change::typed(self, splices)
    }

    /// Put whole lines above the lines with carets, which stay where they are in their line.
    pub fn insert_lines(&self, text: &str) -> Change {
        let mut text = self.adapted(text);
        if !text.ends_with('\n') {
            text.push_str(self.eol());
        }
        let blocks = self.blocks();
        let splices: Vec<_> = blocks
            .iter()
            .map(|block| {
                let start = self.lines.start(block.start);
                Splice::new(start..start, text.clone())
            })
            .collect();
        Change::typed(self, splices)
    }

    /// Type one character. `closers` are brackets that were added for the user and are not typed yet.
    pub fn type_char(&self, c: char, closers: &[usize]) -> (Change, Vec<usize>) {
        let plain = || (self.insert(c.encode_utf8(&mut [0; 4])), Vec::new());
        if !self.code {
            return plain();
        }
        let all = self.carets.all();
        let next = |caret: &Caret| self.text[caret.range().end..].chars().next();
        // Typing a closing character that is already there goes over it.
        if matches!(c, ')' | ']' | '}' | '"' | '\'')
            && all.iter().all(|k| k.is_empty() && next(k) == Some(c) && closers.contains(&k.head))
        {
            let carets = self.carets.map(|k| Caret::at(k.head + c.len_utf8()));
            return (Change { splices: Vec::new(), carets }, Vec::new());
        }
        let Some(close) = closing(c) else {
            if c == '}' && all.iter().all(|k| k.is_empty() && self.line(self.lines.of(k.head)).trim().is_empty()) {
                return (self.close_block(), Vec::new());
            }
            return plain();
        };
        if all.iter().all(|k| !k.is_empty()) {
            // Around the selections, which stay selected.
            let mut splices = Vec::new();
            for caret in all {
                let range = caret.range();
                splices.push(Splice::new(range.start..range.start, c));
                splices.push(Splice::new(range.end..range.end, close));
            }
            let len = c.len_utf8();
            let carets = self.carets.map(|k| {
                let before = all.iter().filter(|o| o.range().end <= k.range().start && *o != k).count();
                let shift = before * (len + close.len_utf8()) + len;
                Caret::new(k.anchor + shift, k.head + shift)
            });
            return (Change { splices, carets }, Vec::new());
        }
        let quote = matches!(c, '"' | '\'');
        let fits = all.iter().all(|k| {
            let behind = next(k).is_none_or(|n| n.is_whitespace() || matches!(n, ')' | ']' | '}' | ',' | ';'));
            let before = self.text[..k.range().start].chars().next_back();
            // An apostrophe in a word, a number or a string is just that.
            let joined = quote && before.is_some_and(|b| is_word(b) || b == c || b == '\\');
            k.is_empty() && behind && !joined && !self.syntax.is_prose(self.text, k.head)
        });
        if !fits {
            return plain();
        }
        let pair = format!("{c}{close}");
        let change = Change::typed(self, all.iter().map(|k| Splice::new(k.range(), pair.clone())).collect());
        let carets = change.carets.map(|k| Caret::at(k.head - close.len_utf8()));
        let closers = carets.all().iter().map(|k| k.head).collect();
        (Change { splices: change.splices, carets }, closers)
    }

    /// A closing brace on an empty line goes below the line with its partner.
    fn close_block(&self) -> Change {
        let splices = self
            .carets
            .all()
            .iter()
            .map(|caret| {
                let line = self.lines.range(self.text, self.lines.of(caret.head));
                // The partner is the last brace before this line that is still open.
                let mut depth = 0;
                let open = self.text[..line.start].char_indices().rev().find(|&(i, c)| {
                    if !matches!(c, '{' | '}') || self.syntax.inside(i + 1).is_some() {
                        return false;
                    }
                    depth += if c == '}' { 1 } else { -1 };
                    depth < 0
                });
                let blank = open.map_or("", |(i, _)| indent(self.line(self.lines.of(i))));
                Splice::new(line, format!("{blank}}}"))
            })
            .collect();
        Change::typed(self, splices)
    }

    /// A new line that is indented like this one, and more behind an opening bracket.
    pub fn enter(&self) -> Change {
        let eol = self.eol();
        let mut back = Vec::new();
        let splices: Vec<_> = self
            .carets
            .all()
            .iter()
            .map(|caret| {
                let range = caret.range();
                let line = self.lines.range(self.text, self.lines.of(range.start));
                let blank = indent(&self.text[line.start..range.start.max(line.start)]);
                let left = self.text[line.start..range.start].trim_end();
                let end = self.lines.range(self.text, self.lines.of(range.end)).end;
                let right = &self.text[range.end..end];
                let open = self.code && !self.syntax.is_prose(self.text, range.start);
                let opens = open && left.ends_with(['{', '(', '[']);
                let label = open && left.ends_with(':') && {
                    let left = left.trim_start();
                    ["case ", "default", "public", "private", "protected"].iter().any(|w| left.starts_with(w))
                };
                // What was behind the caret starts the new line without its old blanks.
                let skip = right.len() - right.trim_start_matches([' ', '\t']).len();
                let deeper = if opens || label { self.style.unit() } else { String::new() };
                let mut text = format!("{eol}{blank}{deeper}");
                let closes = opens && right.trim_start().starts_with(['}', ')', ']']);
                let tail = if closes { format!("{eol}{blank}") } else { String::new() };
                back.push(tail.len());
                text.push_str(&tail);
                // An empty line keeps no blanks.
                let start = if left.is_empty() { line.start } else { range.start };
                Splice::new(start..range.end + skip, text)
            })
            .collect();
        let mut back = back.into_iter();
        let mut change = Change::typed(self, splices);
        change.carets = change.carets.map(|c| Caret::at(c.head - back.next().unwrap_or_default()));
        change
    }

    /// An empty line below or above, wherever the caret is in its line.
    pub fn open_line(&self, above: bool) -> Change {
        let eol = self.eol();
        let mut splices = Vec::new();
        for line in self.touched() {
            let range = self.lines.range(self.text, line);
            let text = &self.text[range.clone()];
            let blank = indent(text);
            let deeper = !above && self.code && text.trim_end().ends_with('{');
            let blank = if deeper { format!("{blank}{}", self.style.unit()) } else { blank.to_owned() };
            splices.push(if above {
                Splice::new(range.start..range.start, format!("{blank}{eol}"))
            } else {
                Splice::new(range.end..range.end, format!("{eol}{blank}"))
            });
        }
        let ends: Vec<_> = splices
            .iter()
            .map(|s| Caret::at(moved(s.range.start, &splices, true) - if above { eol.len() } else { 0 }))
            .collect();
        let main = ends.len().saturating_sub(1);
        Change { carets: Carets::new(ends, main), splices }
    }

    /// Tab: indent what is selected over lines, or fill up to the next stop.
    pub fn tab(&self) -> Change {
        let over = |c: &Caret| self.lines.of(c.range().start) != self.lines.of(c.range().end);
        if self.carets.all().iter().any(over) {
            return self.indent();
        }
        let splices = self
            .carets
            .all()
            .iter()
            .map(|c| {
                let start = c.range().start;
                let line = self.lines.of(start);
                let at = column(self.line(line), start - self.lines.start(line), self.style.width);
                let fill = self.style.width - at % self.style.width;
                Splice::new(c.range(), if self.style.tabs { "\t".into() } else { " ".repeat(fill) })
            })
            .collect();
        Change::typed(self, splices)
    }

    fn shifted(&self, splices: Vec<Splice>) -> Change {
        let carets = self.carets.map(|c| {
            // A selection from the start of a line takes in what is put there.
            let edge = |at: usize, first: bool| {
                let start = self.lines.start(self.lines.of(at)) == at;
                moved(at, &splices, !(first && start && !c.is_empty()))
            };
            let head_first = c.head <= c.anchor;
            Caret::new(edge(c.anchor, !head_first), edge(c.head, head_first))
        });
        Change { splices, carets }
    }

    pub fn indent(&self) -> Change {
        let unit = self.style.unit();
        let lines = self.touched();
        let only = lines.len() == 1;
        let filled = lines.into_iter().filter(|line| only || !self.line(*line).trim().is_empty());
        self.shifted(
            filled.map(|line| self.lines.start(line)).map(|at| Splice::new(at..at, unit.clone())).collect(),
        )
    }

    pub fn outdent(&self) -> Change {
        let splices = self.touched().into_iter().filter_map(|line| {
            let blank = indent(self.line(line));
            let width = column(blank, blank.len(), self.style.width);
            let start = self.lines.start(line);
            let less = (width.max(1) - 1) / self.style.width * self.style.width;
            let keep = at_column(blank, less, self.style.width);
            let keep = if column(blank, keep, self.style.width) == less { keep } else { 0 };
            (keep < blank.len()).then(|| Splice::new(start + keep..start + blank.len(), ""))
        });
        self.shifted(splices.collect())
    }

    /// Delete the selections, or a character or word beside each caret.
    pub fn delete(&self, back: bool, word: bool) -> Change {
        let splices = self.carets.all().iter().map(|caret| {
            let at = caret.head;
            if !caret.is_empty() {
                return caret.range();
            }
            if !back {
                return at..after(self.text, at, word);
            }
            let line = self.lines.of(at);
            let start = self.lines.start(line);
            let left = &self.text[start..at];
            // Blanks before the text go by whole steps.
            if !word && !self.style.tabs && !left.is_empty() && left.bytes().all(|b| b == b' ') {
                return start + (left.len() - 1) / self.style.width * self.style.width..at;
            }
            let from = before(self.text, at, word);
            // An empty pair goes together.
            let close = self.text[from..at].chars().next().filter(|_| self.code && !word).and_then(closing);
            let pair =
                close.filter(|c| self.text[at..].starts_with(*c) && !self.text[..from].ends_with(['\\', *c]));
            from..at + pair.map_or(0, char::len_utf8)
        });
        let mut merged: Vec<Range<usize>> = Vec::new();
        for range in splices {
            match merged.last_mut() {
                Some(last) if range.start < last.end => last.end = last.end.max(range.end),
                _ => merged.push(range),
            }
        }
        Change::typed(self, merged.into_iter().filter(|r| !r.is_empty()).map(|r| Splice::new(r, "")).collect())
    }

    /// The selected text, or the whole lines if nothing is selected.
    pub fn copied(&self) -> (String, bool) {
        let selected: Vec<_> = self.carets.all().iter().filter(|c| !c.is_empty()).collect();
        if selected.is_empty() {
            let mut lines: String = self.blocks().iter().map(|b| &self.text[self.whole(b)]).collect();
            if !lines.ends_with('\n') {
                lines.push_str(self.eol());
            }
            return (lines, true);
        }
        let parts: Vec<_> = selected.into_iter().map(|c| &self.text[c.range()]).collect();
        (parts.join(self.eol()), false)
    }

    pub fn delete_lines(&self) -> Change {
        let splices: Vec<_> = self
            .blocks()
            .iter()
            .map(|block| {
                let mut range = self.whole(block);
                // The last line takes the line ending before it.
                if range.end == self.text.len() && block.start > 0 && !self.text[range.clone()].ends_with('\n') {
                    range.start = self.lines.range(self.text, block.start - 1).end;
                }
                Splice::new(range, "")
            })
            .collect();
        Change::typed(self, splices)
    }

    /// Move lines past their neighbor.
    pub fn move_lines(&self, up: bool) -> Option<Change> {
        let blocks = self.blocks();
        let stuck = if up { blocks.first()?.start == 0 } else { blocks.last()?.end == self.lines.count() };
        if stuck {
            return None;
        }
        let eol = self.eol();
        let mut splices = Vec::new();
        let mut shifts = Vec::new();
        for block in &blocks {
            let (first, second) = if up {
                (block.start - 1..block.start, block.clone())
            } else {
                (block.clone(), block.end..block.end + 1)
            };
            let (a, b) = (self.whole(&first), self.whole(&second));
            let (top, bottom) = (&self.text[a.clone()], &self.text[b.clone()]);
            // Only the last line of a file can be without an ending.
            let (top, bottom) = if bottom.ends_with('\n') {
                (top.to_owned(), bottom.to_owned())
            } else {
                (top.trim_end_matches(['\r', '\n']).to_owned(), format!("{bottom}{eol}"))
            };
            let by = if up { -(a.len() as isize) } else { bottom.len() as isize };
            shifts.push((self.whole(block), by));
            splices.push(Splice::new(a.start..b.end, bottom + &top));
        }
        let shift = |at: usize| {
            let block = shifts.iter().find(|(range, _)| range.start <= at && at <= range.end);
            at.wrapping_add_signed(block.map_or(0, |(_, by)| *by))
        };
        let new = apply(self.text, &splices);
        let carets = self.carets.map(|c| Caret::new(shift(c.anchor).min(new.len()), shift(c.head).min(new.len())));
        Some(Change { splices, carets })
    }

    pub fn copy_lines(&self, up: bool) -> Change {
        let splices: Vec<_> = self
            .blocks()
            .iter()
            .map(|block| {
                let range = self.whole(block);
                let text = &self.text[range.clone()];
                if text.ends_with('\n') {
                    Splice::new(range.start..range.start, text)
                } else {
                    Splice::new(range.start..range.start, format!("{text}{}", self.eol()))
                }
            })
            .collect();
        // The carets go to the lower copy, or stay with the upper one.
        let carets = self.carets.map(|c| {
            let there = |at: usize| {
                let block = splices.iter().rfind(|s| s.range.start <= at).map_or(0, |s| s.text.len());
                moved(at, &splices, true) - if up { block } else { 0 }
            };
            Caret::new(there(c.anchor), there(c.head))
        });
        Change { splices, carets }
    }

    /// Comment out lines, or bring them back if all of them are comments.
    pub fn comment(&self) -> Option<Change> {
        if !self.code {
            return None;
        }
        let lines = self.touched();
        let filled: Vec<_> = lines.iter().copied().filter(|n| !self.line(*n).trim().is_empty()).collect();
        let filled = if filled.is_empty() { lines } else { filled };
        let all = filled.iter().all(|n| self.line(*n).trim_start().starts_with("//"));
        let width = |n: &usize| {
            let line = self.line(*n);
            column(line, indent(line).len(), self.style.width)
        };
        let at = filled.iter().map(width).min()?;
        let splices = filled.iter().map(|n| {
            let (line, start) = (self.line(*n), self.lines.start(*n));
            if all {
                let from = indent(line).len();
                let len = if line[from..].starts_with("// ") { 3 } else { 2 };
                Splice::new(start + from..start + from + len, "")
            } else {
                let from = start + at_column(line, at, self.style.width);
                Splice::new(from..from, "// ")
            }
        });
        Some(self.shifted(splices.collect()))
    }

    /// Select the word at the main caret, or the next place with the same text as the selection.
    pub fn next_same(&self) -> Option<Carets> {
        let main = self.carets.main();
        if main.is_empty() {
            let range = word(self.text, main.head);
            return (!range.is_empty()).then(|| {
                let others = self.carets.all().iter().filter(|c| **c != main).copied();
                let mut list: Vec<_> = others.collect();
                list.push(Caret::new(range.start, range.end));
                let last = list.len() - 1;
                Carets::new(list, last)
            });
        }
        let wanted = &self.text[main.range()];
        let free = |at: usize| !self.carets.all().iter().any(|c| c.range().start == at);
        let from = main.range().end;
        let below = self.text[from..].match_indices(wanted).map(|(i, _)| from + i);
        let above = self.text[..main.range().start].match_indices(wanted).map(|(i, _)| i);
        let at = below.chain(above).find(|at| free(*at))?;
        Some(self.carets.with(Caret::new(at, at + wanted.len())))
    }

    /// Every place with the same text as the selection or the word at the main caret.
    pub fn all_same(&self) -> Option<Carets> {
        let main = self.carets.main();
        let range = if main.is_empty() { word(self.text, main.head) } else { main.range() };
        if range.is_empty() {
            return None;
        }
        let names = main.is_empty();
        let hits = self.text.match_indices(&self.text[range.clone()]).map(|(i, hit)| i..i + hit.len());
        let hits = hits.filter(|hit| !names || word(self.text, hit.start) == *hit);
        let list: Vec<_> = hits.map(|hit| Caret::new(hit.start, hit.end)).collect();
        let main = list.iter().position(|c| c.range() == range).unwrap_or_default();
        Some(Carets::new(list, main))
    }

    /// The other bracket of a pair that touches the main caret.
    pub fn other_bracket(&self) -> Option<usize> {
        let at = self.carets.main().head;
        let (open, close) = self.syntax.pair_at(at).or_else(|| self.syntax.pair_at(at.checked_sub(1)?))?;
        Some(if at == open || at == open + 1 { close } else { open })
    }
}

/// Places where lines can be folded: the line that stays, and the last one that is hidden.
pub fn folds(text: &str, lines: &Lines, syntax: &Syntax) -> Vec<(usize, usize)> {
    let braces = syntax.pairs.iter().filter(|(open, _)| text.as_bytes()[*open] == b'{').map(|&(open, close)| {
        // The line of the closing brace stays, unless something else follows the opening one.
        (lines.of(open), lines.of(close).saturating_sub(1))
    });
    let comments = syntax.tokens.iter().filter(|t| t.kind == Kind::Comment);
    let comments = comments.map(|t| (lines.of(t.range.start), lines.of(t.range.end)));
    let mut out: Vec<_> = braces.chain(comments).filter(|(first, last)| last > first).collect();
    out.sort_by_key(|&(first, last)| (first, std::cmp::Reverse(last)));
    out.dedup_by_key(|fold| fold.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` is a caret, `[` and `]` in the marks of a selection are `‹` and `›`.
    fn read(marked: &str) -> (String, Carets) {
        let (mut text, mut carets, mut open) = (String::new(), Vec::new(), None);
        for c in marked.chars() {
            match c {
                '|' => carets.push(Caret::at(text.len())),
                '‹' => open = Some(text.len()),
                '›' => carets.push(Caret::new(open.take().unwrap(), text.len())),
                c => text.push(c),
            }
        }
        let main = carets.len() - 1;
        (text, Carets::new(carets, main))
    }

    fn show(text: &str, carets: &Carets) -> String {
        let mut marks: Vec<(usize, char)> = Vec::new();
        for caret in carets.all() {
            if caret.is_empty() {
                marks.push((caret.head, '|'));
            } else {
                marks.push((caret.range().start, '‹'));
                marks.push((caret.range().end, '›'));
            }
        }
        let mut out = text.to_owned();
        for (at, mark) in marks.into_iter().rev() {
            out.insert(at, mark);
        }
        out
    }

    fn run(marked: &str, code: bool, tabs: bool, act: impl FnOnce(&View) -> Option<Change>) -> String {
        let (text, carets) = read(marked);
        let (lines, syntax) = (Lines::new(&text), Syntax::new(&text));
        let style = Style { width: 2, tabs };
        let view = View { text: &text, lines: &lines, syntax: &syntax, carets: &carets, style, code };
        match act(&view) {
            Some(change) => show(&apply(&text, &change.splices), &change.carets),
            None => "nothing".into(),
        }
    }

    fn check(cases: &[(&str, &str)], act: impl Fn(&View) -> Option<Change>) {
        for (before, after) in cases {
            assert_eq!(run(before, true, false, &act), *after, "from {before:?}");
        }
    }

    #[test]
    fn tab_never_deletes_code() {
        fn tab(v: &View) -> Option<Change> {
            Some(v.tab())
        }
        check(
            &[
                ("a\n‹b\n\nc\n›d", "a\n‹  b\n\n  c\n›d"),
                ("a\n  ‹b\n  c›", "a\n    ‹b\n    c›"),
                ("‹b\r\nc›", "‹  b\r\n  c›"),
                ("a|", "a |"),
                ("  |µ", "    |µ"),
                ("|a\n|b", "  |a\n  |b"),
            ],
            tab,
        );
        assert_eq!(run("a\n\t|", true, true, tab), "a\n\t\t|");
        assert_eq!(run("‹a\nb›", true, true, tab), "‹\ta\n\tb›");
        check(
            &[
                ("‹    b\n c\nd›", "‹  b\nc\nd›"),
                ("   a|", "  a|"),
                ("\ta|", "a|"),
                (" \t a|", " \ta|"),
                ("a|", "a|"),
                ("  |  a", "  |a"),
            ],
            |v| Some(v.outdent()),
        );
    }

    #[test]
    fn enter_keeps_the_indentation_and_line_endings() {
        check(
            &[
                ("  a;|", "  a;\n  |"),
                ("if (x) {|", "if (x) {\n  |"),
                ("  f() {|}", "  f() {\n    |\n  }"),
                ("  a |  b", "  a \n  |b"),
                ("x\r\n  a|", "x\r\n  a\r\n  |"),
                ("    |", "\n    |"),
                ("  // so {|", "  // so {\n  |"),
                ("  case 1:|", "  case 1:\n    |"),
                ("  a ? b :|", "  a ? b :\n  |"),
                ("  a‹bc›d", "  a\n  |d"),
                ("  a|\n    b|", "  a\n  |\n    b\n    |"),
                ("|a", "\n|a"),
            ],
            |v| Some(v.enter()),
        );
        check(&[("  a|b {", "  ab {\n    |"), ("x|\r\ny", "x\r\n|\r\ny")], |v| Some(v.open_line(false)));
        check(&[("  a|b", "  |\n  ab")], |v| Some(v.open_line(true)));
    }

    #[test]
    fn brackets_and_quotes_close_only_where_that_helps() {
        fn typing(c: char) -> impl Fn(&View) -> Option<Change> {
            over(c, &[])
        }
        fn over(c: char, closers: &'static [usize]) -> impl Fn(&View) -> Option<Change> {
            move |v| Some(v.type_char(c, closers).0)
        }
        check(
            &[("f|", "f(|)"), ("f|x", "f(|x"), ("f|;", "f(|);"), ("‹a b›", "(‹a b›)"), ("// |", "// (|")],
            typing('('),
        );
        check(&[("p(|)", "p(\"|\")"), ("a|", "a\"|"), ("\"a|\"", "\"a\"|\""), ("'\\|", "'\\\"|")], typing('"'));
        check(&[("don|t", "don'|t"), ("= |;", "= '|';"), ("1|000", "1'|000")], typing('\''));
        check(&[("a {\n    |", "a {\n}|"), ("{\n  b { }\n  |", "{\n  b { }\n}|"), ("a|", "a}|")], typing('}'));
        check(&[("|\n|", "{|}\n{|}"), ("‹a› ‹b›", "{‹a›} {‹b›}")], typing('{'));
        assert_eq!(run("a|", false, false, typing('(')), "a(|");
        // The bracket that was added is typed over, another one is not.
        check(&[("f(|)", "f()|")], over(')', &[2]));
        check(&[("f(|)", "f()|)")], over(')', &[]));
    }

    #[test]
    fn deleting_takes_pairs_steps_and_whole_characters() {
        check(
            &[
                ("f(|)", "f|"),
                ("f(|x)", "f|x)"),
                ("    |a", "  |a"),
                ("   |a", "  |a"),
                ("a\r\n|b", "a|b"),
                ("👩‍🚀|", "|"),
                ("‹ab›c", "|c"),
                ("a|b|c", "|c"),
                ("|a", "|a"),
            ],
            |v| Some(v.delete(true, false)),
        );
        check(&[("int  foo|", "int  |"), ("a.b|", "a.|")], |v| Some(v.delete(true, true)));
        check(&[("|ab", "|b"), ("a|\r\nb", "a|b"), ("a|", "a|")], |v| Some(v.delete(false, false)));
        check(&[("a|b\nc", "|c"), ("a\n|b", "a|"), ("‹a\nb›\nc", "|c"), ("|a", "|")], |v| {
            Some(v.delete_lines())
        });
    }

    #[test]
    fn lines_move_and_copy_with_their_carets() {
        check(
            &[
                ("a\nb|\nc", "b|\na\nc"),
                ("a|\nb", "nothing"),
                ("a\nb|", "b|\na"),
                ("a\r\n‹b\r\nc›", "‹b\r\nc›\r\na"),
            ],
            |v| v.move_lines(true),
        );
        check(
            &[
                ("a|\nb\nc", "b\na|\nc"),
                ("a|\nb", "b\na|"),
                ("a\nb|", "nothing"),
                ("|a\nb\n|c\nd", "b\n|a\nd\n|c"),
            ],
            |v| v.move_lines(false),
        );
        check(&[("a|\nb", "a\na|\nb"), ("a\nb|", "a\nb\nb|")], |v| Some(v.copy_lines(false)));
        check(&[("a|\nb", "a|\na\nb"), ("‹a\nb›\nc", "‹a\nb›\na\nb\nc")], |v| Some(v.copy_lines(true)));
        let copied = |marked: &str| {
            let (text, carets) = read(marked);
            let (lines, syntax, style) = (Lines::new(&text), Syntax::default(), Style { width: 2, tabs: false });
            View { text: &text, lines: &lines, syntax: &syntax, carets: &carets, style, code: true }.copied()
        };
        assert_eq!(copied("a\n b|"), (" b\n".into(), true));
        assert_eq!(copied("‹a› ‹b›|"), ("a\nb".into(), false));
        check(&[("a|b\nc", "x\na|b\nc")], |v| Some(v.insert_lines("x")));
        check(&[("a|b|", "a1|b2|"), ("‹a›", "1\n2|")], |v| Some(v.insert("1\n2")));
        check(&[("a\r\n|", "a\r\n1\r\n2|")], |v| Some(v.insert("1\n2")));
    }

    #[test]
    fn comments_come_and_go_in_one_column() {
        check(
            &[
                ("‹  a\n    b\n\n›c", "‹  // a\n  //   b\n\n›c"),
                ("  // a|\n", "  a|\n"),
                ("‹//a\n// b›", "‹a\nb›"),
                ("‹// a\nb›", "‹// // a\n// b›"),
                ("|", "// |"),
            ],
            |v| v.comment(),
        );
        assert_eq!(run("a|", false, false, |v| v.comment()), "nothing");
    }

    #[test]
    fn the_same_text_gets_more_carets() {
        let step = |marked: &str, all: bool| {
            let (text, carets) = read(marked);
            let (lines, syntax, style) = (Lines::new(&text), Syntax::new(&text), Style { width: 2, tabs: false });
            let view = View { text: &text, lines: &lines, syntax: &syntax, carets: &carets, style, code: true };
            let carets = if all { view.all_same() } else { view.next_same() };
            carets.map_or("nothing".into(), |carets| show(&text, &carets))
        };
        assert_eq!(step("led = le|d2; led", false), "led = ‹led2›; led");
        assert_eq!(step("led = ‹led›2; led", false), "led = ‹led›2; ‹led›");
        assert_eq!(step("led = led2; ‹led›", false), "‹led› = led2; ‹led›");
        assert_eq!(step("‹led› = ‹led›", false), "nothing");
        assert_eq!(step("le|d = led2; led", true), "‹led› = led2; ‹led›");
        assert_eq!(step("‹led› = led2", true), "‹led› = ‹led›2");
        assert_eq!(step(" | ", true), "nothing");
    }

    #[test]
    fn blocks_and_comments_fold() {
        let text = "/* a\n b */\nvoid f() {\n  if (x) {\n    y;\n  } else {\n    z;\n  }\n}\nint a[] = { 1 };\n";
        let folds = folds(text, &Lines::new(text), &Syntax::new(text));
        assert_eq!(folds, [(0, 1), (2, 7), (3, 4), (5, 6)]);
        assert_eq!(Style::of("a\n\tb\n\tc\n  d", 4), Style { width: 4, tabs: true });
        assert_eq!(Style::of("", 2), Style { width: 2, tabs: false });
    }
}
