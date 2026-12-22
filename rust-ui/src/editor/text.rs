//! Text with carets: lines, columns, edits that can be undone, and movement. No drawing here.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Where the lines of a text start, in bytes. There is always one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Lines(Vec<usize>);

impl Lines {
    pub fn new(text: &str) -> Self {
        let ends = text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1);
        Self(std::iter::once(0).chain(ends).collect())
    }
    pub fn count(&self) -> usize {
        self.0.len()
    }
    pub fn of(&self, at: usize) -> usize {
        self.0.partition_point(|start| *start <= at) - 1
    }
    pub fn start(&self, line: usize) -> usize {
        self.0[line.min(self.0.len() - 1)]
    }
    /// The bytes of a line without its end.
    pub fn range(&self, text: &str, line: usize) -> Range<usize> {
        let start = self.start(line);
        let end = self.0.get(line + 1).map_or(text.len(), |next| next - 1);
        start..if end > start && end < text.len() && text.as_bytes()[end - 1] == b'\r' { end - 1 } else { end }
    }
    pub fn text<'a>(&self, text: &'a str, line: usize) -> &'a str {
        &text[self.range(text, line)]
    }
}

/// Characters that a line takes on screen before a byte of it. A tab goes to the next stop.
pub fn column(line: &str, at: usize, tab: usize) -> usize {
    line[..at.min(line.len())].chars().fold(0, |n, c| if c == '\t' { n + tab - n % tab } else { n + 1 })
}

/// The byte of a line that is closest to a column on screen.
pub fn at_column(line: &str, wanted: usize, tab: usize) -> usize {
    let mut n = 0;
    for (i, c) in line.char_indices() {
        let next = if c == '\t' { n + tab - n % tab } else { n + 1 };
        if next > wanted {
            return if wanted - n > next - wanted { i + c.len_utf8() } else { i };
        }
        n = next;
    }
    line.len()
}

/// The part of a line before its text.
pub fn indent(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The name around a byte, also when the byte is just behind it.
pub fn word(text: &str, at: usize) -> Range<usize> {
    let start =
        text[..at].rfind(|c| !is_word(c)).map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    let end = text[at..].find(|c| !is_word(c)).map_or(text.len(), |i| at + i);
    start..end
}

/// Accents, joined emoji and both parts of a Windows line ending are one character.
fn next_char(text: &str, at: usize) -> usize {
    at + text[at..].graphemes(true).next().map_or(0, str::len)
}

fn previous_char(text: &str, at: usize) -> usize {
    at - text[..at].graphemes(true).next_back().map_or(0, str::len)
}

fn kind(c: char) -> u8 {
    if is_word(c) {
        0
    } else if c.is_whitespace() {
        1
    } else {
        2
    }
}

pub fn next_word(text: &str, at: usize) -> usize {
    let rest = &text[at..];
    if rest.starts_with(['\r', '\n']) {
        return next_char(text, at);
    }
    let blank = rest.find(|c: char| !matches!(c, ' ' | '\t')).unwrap_or(rest.len());
    let rest = &rest[blank..];
    let Some(first) = rest.chars().next().filter(|c| !matches!(c, '\r' | '\n')) else { return at + blank };
    at + blank + rest.find(|c| kind(c) != kind(first)).unwrap_or(rest.len())
}

pub fn previous_word(text: &str, at: usize) -> usize {
    let rest = &text[..at];
    if rest.ends_with('\n') {
        return previous_char(text, at);
    }
    let rest = rest.trim_end_matches([' ', '\t']);
    let Some(last) = rest.chars().next_back().filter(|c| *c != '\n') else { return rest.len() };
    rest.char_indices().rev().take_while(|(_, c)| kind(*c) == kind(last)).last().map_or(0, |(i, _)| i)
}

/// A caret with what it has selected, between `anchor` and `head`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub anchor: usize,
    pub head: usize,
    /// The column to go back to when moving up and down past short lines.
    pub column: Option<usize>,
}

impl Caret {
    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, column: None }
    }
    pub fn at(head: usize) -> Self {
        Self::new(head, head)
    }
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// Carets in the order of the text. Those that touch become one. The last one added stays the main one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carets {
    list: Vec<Caret>,
    main: usize,
}

impl Default for Carets {
    fn default() -> Self {
        Self::one(Caret::default())
    }
}

impl Carets {
    pub fn one(caret: Caret) -> Self {
        Self { list: vec![caret], main: 0 }
    }
    pub fn new(carets: Vec<Caret>, main: usize) -> Self {
        let chosen = carets.get(main).copied().unwrap_or_default();
        let mut list = carets;
        list.sort_by_key(|c| (c.range().start, c.range().end));
        let mut out: Vec<Caret> = Vec::with_capacity(list.len().max(1));
        for caret in list {
            let Some(last) = out.last_mut() else {
                out.push(caret);
                continue;
            };
            let (a, b) = (last.range(), caret.range());
            if b.start < a.end || b.start == a.end && (a.is_empty() || b.is_empty()) {
                let (start, end) = (a.start, a.end.max(b.end));
                let back = if a.is_empty() { caret.head < caret.anchor } else { last.head < last.anchor };
                *last = if back { Caret::new(end, start) } else { Caret::new(start, end) };
            } else {
                out.push(caret);
            }
        }
        if out.is_empty() {
            out.push(Caret::default());
        }
        let main = out.iter().position(|c| c.range().start <= chosen.head && chosen.head <= c.range().end);
        Self { main: main.unwrap_or(out.len() - 1), list: out }
    }
    pub fn main(&self) -> Caret {
        self.list[self.main]
    }
    pub fn all(&self) -> &[Caret] {
        &self.list
    }
    pub fn len(&self) -> usize {
        self.list.len()
    }
    pub fn map(&self, change: impl FnMut(&Caret) -> Caret) -> Self {
        Self::new(self.list.iter().map(change).collect(), self.main)
    }
    pub fn with(&self, caret: Caret) -> Self {
        let mut list = self.list.clone();
        list.push(caret);
        let main = list.len() - 1;
        Self::new(list, main)
    }
    /// Without the caret at a place, unless it is the only one.
    pub fn without(&self, at: usize) -> Option<Self> {
        let index = self.list.iter().position(|c| c.is_empty() && c.head == at || c.range().contains(&at))?;
        let mut list = self.list.clone();
        list.remove(index);
        let main = list.len().checked_sub(1)?;
        Some(Self::new(list, main))
    }
}

/// A piece of the old text and what takes its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub range: Range<usize>,
    pub text: String,
}

impl Splice {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self { range, text: text.into() }
    }
}

/// Splices are in order, do not overlap, and name places in the old text.
pub fn apply(text: &str, splices: &[Splice]) -> String {
    let added: usize = splices.iter().map(|s| s.text.len()).sum();
    let mut out = String::with_capacity(text.len() + added);
    let mut from = 0;
    for splice in splices {
        out.push_str(&text[from..splice.range.start]);
        out.push_str(&splice.text);
        from = splice.range.end;
    }
    out.push_str(&text[from..]);
    out
}

/// What brings the old text back.
pub fn invert(text: &str, splices: &[Splice]) -> Vec<Splice> {
    let mut moved = 0isize;
    splices
        .iter()
        .map(|splice| {
            let start = splice.range.start.wrapping_add_signed(moved);
            moved += splice.text.len() as isize - splice.range.len() as isize;
            Splice::new(start..start + splice.text.len(), &text[splice.range.clone()])
        })
        .collect()
}

/// Where a place of the old text is in the new one. Text that is put exactly there goes before it
/// if `after` is true.
pub fn moved(at: usize, splices: &[Splice], after: bool) -> usize {
    let mut shift = 0isize;
    for splice in splices {
        if splice.range.start > at || splice.range.start == at && !after {
            break;
        }
        if splice.range.end > at {
            let into = if after { splice.text.len() } else { 0 };
            return splice.range.start.wrapping_add_signed(shift) + into;
        }
        shift += splice.text.len() as isize - splice.range.len() as isize;
    }
    at.wrapping_add_signed(shift)
}

/// The smallest splices that turn one text into the other, by lines and then within them.
pub fn difference(old: &str, new: &str) -> Vec<Splice> {
    use crate::project::diff::{Side, lines};
    let trimmed = |a: Range<usize>, b: Range<usize>| {
        let (before, after) = (&old[a.clone()], &new[b.clone()]);
        let head: usize =
            before.chars().zip(after.chars()).take_while(|(x, y)| x == y).map(|(c, _)| c.len_utf8()).sum();
        let (x, y) = (&before[head..], &after[head..]);
        let tail: usize =
            x.chars().rev().zip(y.chars().rev()).take_while(|(x, y)| x == y).map(|(c, _)| c.len_utf8()).sum();
        Splice::new(a.start + head..a.end - tail, &y[..y.len() - tail])
    };
    let mut out = Vec::new();
    let (mut a, mut b) = (0, 0);
    let mut open: Option<(usize, usize)> = None;
    let mut old_lines = old.split_inclusive('\n').map(str::len);
    let mut new_lines = new.split_inclusive('\n').map(str::len);
    for line in lines(old, new) {
        if line.side == Side::Same {
            if let Some((x, y)) = open.take() {
                out.push(trimmed(x..a, y..b));
            }
            a += old_lines.next().unwrap_or_default();
            b += new_lines.next().unwrap_or_default();
            continue;
        }
        open.get_or_insert((a, b));
        if line.side == Side::Removed {
            a += old_lines.next().unwrap_or_default();
        } else {
            b += new_lines.next().unwrap_or_default();
        }
    }
    if let Some((x, y)) = open {
        out.push(trimmed(x..old.len(), y..new.len()));
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    /// Lines on screen, up if negative.
    Rows(isize),
    /// The first character that is not blank, or the start of the line.
    LineStart,
    LineEnd,
    Start,
    End,
}

/// Move a caret. `row` finds the line that is some rows on screen away from another.
pub fn go(
    text: &str,
    lines: &Lines,
    caret: &Caret,
    step: Move,
    select: bool,
    tab: usize,
    row: impl Fn(usize, isize) -> Option<usize>,
) -> Caret {
    let (at, range) = (caret.head, caret.range());
    let mut column = None;
    let to = match step {
        // An arrow leaves a selection at the side it points to.
        Move::Left if !select && !range.is_empty() => range.start,
        Move::Right if !select && !range.is_empty() => range.end,
        Move::Left => previous_char(text, at),
        Move::Right => next_char(text, at),
        Move::WordLeft => previous_word(text, at),
        Move::WordRight => next_word(text, at),
        Move::Rows(by) => {
            let line = lines.of(at);
            let wanted =
                caret.column.unwrap_or_else(|| self::column(lines.text(text, line), at - lines.start(line), tab));
            column = Some(wanted);
            match row(line, by) {
                Some(line) => lines.start(line) + at_column(lines.text(text, line), wanted, tab),
                None if by < 0 => 0,
                None => text.len(),
            }
        }
        Move::LineStart => {
            let line = lines.range(text, lines.of(at));
            let first = line.start + indent(&text[line.clone()]).len();
            if at == first { line.start } else { first }
        }
        Move::LineEnd => lines.range(text, lines.of(at)).end,
        Move::Start => 0,
        Move::End => text.len(),
    };
    Caret { anchor: if select { caret.anchor } else { to }, head: to, column }
}

pub fn before(text: &str, at: usize, word: bool) -> usize {
    if word { previous_word(text, at) } else { previous_char(text, at) }
}

pub fn after(text: &str, at: usize, word: bool) -> usize {
    if word { next_word(text, at) } else { next_char(text, at) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_know_every_line_ending() {
        let text = "a\r\nµb\n\nc";
        let lines = Lines::new(text);
        let all: Vec<_> = (0..lines.count()).map(|n| lines.text(text, n)).collect();
        assert_eq!(all, ["a", "µb", "", "c"]);
        assert_eq!([0, 1, 3, 6, 7, 8].map(|at| lines.of(at)), [0, 0, 1, 1, 2, 3]);
        let end = "a\n";
        assert_eq!((Lines::new(end).count(), Lines::new(end).text(end, 1)), (2, ""));
        assert_eq!(Lines::new("").range("", 0), 0..0);
    }

    #[test]
    fn tabs_go_to_the_next_stop() {
        let line = "\ta\tµb";
        assert_eq!([0, 1, 2, 3, 5].map(|at| column(line, at, 4)), [0, 4, 5, 8, 9]);
        assert_eq!([0, 1, 3, 4, 5, 6, 7, 8, 9, 50].map(|n| at_column(line, n, 4)), [0, 0, 1, 1, 2, 2, 3, 3, 5, 6]);
    }

    #[test]
    fn carets_that_meet_become_one() {
        let carets = Carets::new(vec![Caret::new(8, 5), Caret::at(1), Caret::new(4, 6), Caret::at(1)], 0);
        assert_eq!(carets.all(), [Caret::at(1), Caret::new(4, 8)]);
        assert_eq!(carets.main(), Caret::new(4, 8));
        // Selections side by side are two, a caret at the end of one is part of it.
        assert_eq!(Carets::new(vec![Caret::new(0, 2), Caret::new(2, 4)], 0).len(), 2);
        assert_eq!(Carets::new(vec![Caret::new(0, 2), Caret::at(2)], 1).len(), 1);
        let two = Carets::one(Caret::at(1)).with(Caret::at(3));
        assert_eq!((two.main(), two.len()), (Caret::at(3), 2));
        assert_eq!(two.without(3), Some(Carets::one(Caret::at(1))));
        assert_eq!(Carets::one(Caret::at(1)).without(1), None);
    }

    #[test]
    fn splices_go_forward_and_back() {
        let text = "one µ two";
        let splices = [Splice::new(0..3, "1"), Splice::new(4..4, "["), Splice::new(7..10, "")];
        let new = apply(text, &splices);
        assert_eq!(new, "1 [µ ");
        assert_eq!(apply(&new, &invert(text, &splices)), text);
        assert_eq!([0, 2, 3, 4, 6, 8, 10].map(|at| moved(at, &splices, true)), [1, 1, 1, 3, 5, 6, 6]);
        assert_eq!(moved(4, &splices, false), 2);
    }

    #[test]
    fn a_difference_only_touches_what_changed() {
        let old = "a\nint x = 1;\nb\nc\nd\n";
        let new = "a\nint x = 12;\nb\nd\ne";
        let splices = difference(old, new);
        assert_eq!(splices, [Splice::new(11..11, "2"), Splice::new(15..17, ""), Splice::new(19..19, "e")]);
        for (old, new) in [(old, new), (new, old), ("", new), (new, ""), ("é", "è"), ("a\r\n", "a\n"), ("x", "x")]
        {
            assert_eq!(apply(old, &difference(old, new)), new, "{old:?} to {new:?}");
        }
    }

    #[test]
    fn movement_follows_words_columns_and_whole_characters() {
        let text = "  int café = p->x;\r\n\r\n\tb e\u{301}👩‍🚀z";
        let lines = Lines::new(text);
        let step = |at, step| {
            let row = |line: usize, by: isize| line.checked_add_signed(by).filter(|n| *n < lines.count());
            go(text, &lines, &at, step, false, 2, row)
        };
        let walk = |mut at: Caret, by, count| {
            (0..count)
                .map(|_| {
                    at = step(at, by);
                    at.head
                })
                .collect::<Vec<_>>()
        };
        let end = text.find('\r').unwrap();
        assert_eq!(
            walk(Caret::at(0), Move::WordRight, 8),
            [5, 11, 13, 15, 17, 18, 19, end + 2].map(|n| n.min(end + 2))
        );
        assert_eq!(walk(Caret::at(end), Move::WordLeft, 7), [18, 17, 15, 14, 12, 6, 2]);
        assert_eq!((step(Caret::at(9), Move::LineStart).head, step(Caret::at(2), Move::LineStart).head), (2, 0));
        // An empty line does not lose the column.
        let down = step(step(Caret::at(4), Move::Rows(1)), Move::Rows(1));
        assert_eq!((down.head, down.column), (text.find("e\u{301}").unwrap(), Some(4)));
        assert_eq!((step(down, Move::Rows(5)).head, step(down, Move::Rows(-5)).head), (text.len(), 0));
        // An accent and a joined emoji are one step in both ways.
        let (e, z) = (text.find("e\u{301}").unwrap(), text.len() - 1);
        assert_eq!(walk(Caret::at(e), Move::Right, 3), [e + 3, z, z + 1]);
        assert_eq!(walk(Caret::at(z), Move::Left, 2), [e + 3, e]);
        assert_eq!(walk(Caret::at(end), Move::Right, 2), [end + 2, end + 4]);
        assert_eq!(walk(Caret::at(end + 2), Move::Left, 1), [end]);
        assert_eq!((step(Caret::new(2, 5), Move::Left).head, step(Caret::new(5, 2), Move::Right).head), (2, 5));
        assert_eq!(word(text, 9), 6..11);
    }
}
