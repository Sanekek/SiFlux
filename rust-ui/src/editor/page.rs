//! An open file: its text, carets, undo steps, folds, problems and changes to review.
use super::{
    command::{self, Change, Style, View},
    syntax::{Syntax, is_code},
    text::{Caret, Carets, Lines, Splice, apply, difference, invert, moved},
};
use crate::project::diff::{self, Side};
pub use embedded_lab::desktop::language::Severity;
use std::ops::Range;

/// Older steps than this cannot be undone.
const STEPS: usize = 5000;
/// A pause in seconds after which typing starts another step.
const PAUSE: f64 = 1.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Typing,
    Deleting,
    /// Always a step of its own.
    Command,
}

/// Who changes a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// In the editor.
    User,
    /// Other parts of SiFlux and other programs. The project asks for trust again.
    Other,
    /// The user reviews this.
    Assistant,
}

struct Step {
    redo: Vec<Splice>,
    undo: Vec<Splice>,
    before: Carets,
    after: Carets,
    kind: Kind,
    time: f64,
    /// Goes together with the step before it.
    joined: bool,
    by: By,
    /// Before it, or after it, is text that the user may never have trusted.
    foreign: bool,
}

/// Something to say about a part of the code.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub range: Range<usize>,
    pub severity: Severity,
    pub message: String,
    /// What would help.
    pub fix: Option<String>,
    /// It was found by the last build, so it goes when its line changes.
    pub build: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Line(usize),
    /// A line that an edit removed, by its place in `Page::gone`.
    Gone(usize),
}

/// Lines that an edit replaced, until the user keeps or undoes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// In the text before the edit.
    old: Range<usize>,
    new: Range<usize>,
    pub lines: Range<usize>,
}

/// Whether an edit changes a line. A whole new line above only moves it.
fn touches(splice: &Splice, line: &Range<usize>) -> bool {
    let above = splice.range == (line.start..line.start) && splice.text.ends_with('\n');
    !above && splice.range.start <= line.end && line.start <= splice.range.end
}

pub struct Page {
    pub text: String,
    pub lines: Lines,
    pub syntax: Syntax,
    pub code: bool,
    pub carets: Carets,
    pub problems: Vec<Problem>,
    /// Columns of the longest line.
    pub widest: usize,
    pub folds: Vec<(usize, usize)>,
    pub rows: Vec<Row>,
    pub gone: Vec<String>,
    pub hunks: Vec<Hunk>,
    /// The first row of each hunk.
    pub hunk_rows: Vec<usize>,
    /// Row of each line. A hidden line has the row it is folded into.
    row_of: Vec<usize>,
    /// Starts of the lines that are folded.
    folded: Vec<usize>,
    /// Brackets that closed themselves and wait to be typed.
    closers: Vec<usize>,
    /// The text before the edits that are reviewed.
    base: Option<String>,
    /// This file was newly created by an assistant and has not yet been kept.
    pub created: bool,
    /// The user may never have trusted that text.
    foreign: bool,
    steps: Vec<Step>,
    done: usize,
}

impl Page {
    pub fn new(name: &str, text: &str) -> Self {
        let mut page = Self {
            text: text.into(),
            lines: Lines::new(text),
            syntax: Syntax::default(),
            code: is_code(name),
            carets: Carets::default(),
            problems: Vec::new(),
            widest: 0,
            folds: Vec::new(),
            rows: Vec::new(),
            gone: Vec::new(),
            hunks: Vec::new(),
            hunk_rows: Vec::new(),
            row_of: Vec::new(),
            folded: Vec::new(),
            closers: Vec::new(),
            base: None,
            created: false,
            foreign: false,
            steps: Vec::new(),
            done: 0,
        };
        page.read();
        page
    }

    /// Everything that follows from the text.
    fn read(&mut self) {
        self.lines = Lines::new(&self.text);
        self.syntax = if self.code { Syntax::new(&self.text) } else { Syntax::default() };
        self.folds = command::folds(&self.text, &self.lines, &self.syntax);
        self.widest = self.text.lines().map(|line| line.len()).max().unwrap_or_default();
        self.compare();
        self.arrange();
    }

    fn compare(&mut self) {
        self.hunks.clear();
        self.gone.clear();
        let Some(base) = &self.base else { return };
        let (mut a, mut b, mut line) = (0, 0, 0);
        let mut old = base.split_inclusive('\n').map(str::len);
        let mut open: Option<Hunk> = None;
        for part in diff::lines(base, &self.text) {
            if part.side == Side::Same {
                self.hunks.extend(open.take());
            } else {
                open.get_or_insert(Hunk { old: a..a, new: b..b, lines: line..line });
            }
            if part.side != Side::Added {
                a += old.next().unwrap_or_default();
            }
            if part.side != Side::Removed {
                line += 1;
                b = if line < self.lines.count() { self.lines.start(line) } else { self.text.len() };
            }
            if let Some(hunk) = &mut open {
                (hunk.old.end, hunk.new.end, hunk.lines.end) = (a, b, line);
            }
        }
        self.hunks.extend(open);
        if self.hunks.is_empty() {
            self.base = None;
        }
    }

    /// Which line is in which row.
    fn arrange(&mut self) {
        self.rows.clear();
        self.gone.clear();
        self.row_of.clear();
        self.hunk_rows.clear();
        let base = self.base.as_deref().unwrap_or_default();
        let mut hunks = self.hunks.iter().peekable();
        let mut hidden = 0;
        for line in 0..self.lines.count() {
            while let Some(hunk) = hunks.next_if(|hunk| hunk.lines.start == line) {
                hidden = hidden.min(line);
                self.hunk_rows.push(self.rows.len());
                for text in base[hunk.old.clone()].lines() {
                    self.rows.push(Row::Gone(self.gone.len()));
                    self.gone.push(text.into());
                }
            }
            if line < hidden {
                self.row_of.push(self.rows.len() - 1);
                continue;
            }
            self.row_of.push(self.rows.len());
            self.rows.push(Row::Line(line));
            if self.is_folded(line)
                && let Some((_, last)) = self.fold_at(line)
            {
                hidden = last + 1;
            }
        }
        // Lines that were removed at the end.
        for hunk in hunks {
            self.hunk_rows.push(self.rows.len());
            for text in base[hunk.old.clone()].lines() {
                self.rows.push(Row::Gone(self.gone.len()));
                self.gone.push(text.into());
            }
        }
    }

    pub fn row(&self, line: usize) -> usize {
        self.row_of[line.min(self.row_of.len() - 1)]
    }

    /// The line some rows above or below another one, past removed and folded lines.
    pub fn line_from(&self, line: usize, by: isize) -> Option<usize> {
        let mut row = self.row(line);
        let mut left = by.unsigned_abs();
        let mut found = None;
        while left > 0 {
            row = row.checked_add_signed(by.signum())?;
            match self.rows.get(row) {
                Some(Row::Line(line)) => {
                    found = Some(*line);
                    left -= 1;
                }
                Some(Row::Gone(_)) => {}
                None => return found.filter(|_| by.unsigned_abs() > 1),
            }
        }
        found
    }

    pub fn fold_at(&self, line: usize) -> Option<(usize, usize)> {
        self.folds.binary_search_by_key(&line, |fold| fold.0).ok().map(|i| self.folds[i])
    }
    pub fn is_folded(&self, line: usize) -> bool {
        self.folded.contains(&self.lines.start(line))
    }
    /// Fold or open the lines below this one.
    pub fn toggle_fold(&mut self, line: usize) {
        let Some((first, last)) = self.fold_at(line) else { return };
        let start = self.lines.start(first);
        if let Some(i) = self.folded.iter().position(|at| *at == start) {
            self.folded.remove(i);
        } else {
            self.folded.push(start);
            // No caret stays in lines that nobody sees.
            let end = self.lines.range(&self.text, first).end;
            let hidden = end + 1..=self.lines.range(&self.text, last).end;
            let out = |at: usize| if hidden.contains(&at) { end } else { at };
            self.carets = self.carets.map(|c| Caret::new(out(c.anchor), out(c.head)));
        }
        self.arrange();
    }
    /// Fold the innermost block around the caret, or open the one it is on.
    pub fn fold_here(&mut self, close: bool) {
        let line = self.lines.of(self.carets.main().head);
        let fold = self
            .folds
            .iter()
            .rev()
            .find(|(first, last)| *first <= line && line <= last + 1 && self.is_folded(*first) != close);
        if let Some(&(first, _)) = fold {
            self.toggle_fold(first);
        }
    }
    pub fn fold_all(&mut self, close: bool) {
        self.folded.clear();
        self.arrange();
        if close {
            for (first, _) in self.folds.clone() {
                self.toggle_fold(first);
            }
        }
    }
    /// Open the folds that hide a caret.
    pub fn show_carets(&mut self) {
        let hidden = |page: &Self, line: usize| page.rows[page.row(line)] != Row::Line(line);
        for caret in self.carets.all().to_vec() {
            let line = self.lines.of(caret.head);
            while hidden(self, line) {
                let Row::Line(first) = self.rows[self.row(line)] else { break };
                self.toggle_fold(first);
            }
        }
    }

    pub fn view<T>(&self, width: usize, act: impl FnOnce(&View) -> T) -> T {
        act(&View {
            text: &self.text,
            lines: &self.lines,
            syntax: &self.syntax,
            carets: &self.carets,
            style: Style::of(&self.text, width),
            code: self.code,
        })
    }
    pub fn closers(&self) -> &[usize] {
        &self.closers
    }
    pub fn set_closers(&mut self, closers: Vec<usize>) {
        self.closers.extend(closers);
    }

    /// Move the carets. Brackets that wait to be typed are only offered on the same line.
    pub fn select(&mut self, carets: Carets) {
        let line = |page: &Self, at| page.lines.of(at);
        let now = line(self, carets.main().head);
        if line(self, self.carets.main().head) != now || carets.len() != self.carets.len() {
            self.closers.clear();
        }
        self.carets = carets;
        self.show_carets();
    }

    fn put(&mut self, splices: &[Splice], carets: Carets) {
        let text = apply(&self.text, splices);
        let touched = |range: &Range<usize>| {
            let (first, last) = (self.lines.of(range.start), self.lines.of(range.end));
            let lines = self.lines.start(first)..self.lines.range(&self.text, last).end;
            splices.iter().any(|splice| touches(splice, &lines))
        };
        self.problems.retain(|problem| !problem.build || !touched(&problem.range));
        for problem in &mut self.problems {
            let start = moved(problem.range.start, splices, true);
            problem.range = start..moved(problem.range.end, splices, false).max(start);
        }
        for at in self.closers.iter_mut().chain(&mut self.folded) {
            *at = moved(*at, splices, true);
        }
        self.text = text;
        self.carets = carets;
        self.read();
        let mut folded = std::mem::take(&mut self.folded);
        folded.retain(|at| {
            self.lines.start(self.lines.of(*at)) == *at && self.fold_at(self.lines.of(*at)).is_some()
        });
        self.folded = folded;
        self.arrange();
        self.show_carets();
    }

    /// What changes beside the edits under review is not one of them, unless an assistant did it.
    fn carry(&mut self, splices: &[Splice], by: By) {
        let Some(base) = self.base.as_ref().filter(|_| by != By::Assistant) else { return };
        let ends_line = |at: usize| self.text[..at].ends_with('\n');
        let inside = |splice: &Splice, hunk: &Hunk| {
            let (new, range) = (&hunk.new, &splice.range);
            let behind = range.start > new.end || range.start == new.end && (new.is_empty() || ends_line(new.end));
            !behind && (range.end > new.start || range.end == new.start && !new.is_empty())
        };
        let beside = splices.iter().filter(|splice| !self.hunks.iter().any(|hunk| inside(splice, hunk)));
        let place = |at: usize| {
            let before = self.hunks.iter().take_while(|hunk| hunk.new.end <= at);
            before.fold(at, |at, hunk| at + hunk.old.len() - hunk.new.len())
        };
        let same: Vec<_> =
            beside.map(|s| Splice::new(place(s.range.start)..place(s.range.end), s.text.as_str())).collect();
        self.base = Some(apply(base, &same));
    }

    pub fn commit(&mut self, change: Change, kind: Kind, by: By, time: f64) {
        let Change { splices, carets } = change;
        if splices.is_empty() {
            self.select(carets);
            return;
        }
        let undo = invert(&self.text, &splices);
        // A step is a word, not a letter.
        let starts_word = |splice: &Splice| {
            let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
            blank(self.text[..splice.range.start].chars().next_back()) && !blank(splice.text.chars().next())
        };
        let joined = kind != Kind::Command
            && self.done == self.steps.len()
            && self.steps.last().is_some_and(|last| {
                last.kind == kind && last.by == by && time - last.time < PAUSE && last.after == self.carets
            })
            && !(kind == Kind::Typing && splices.iter().any(starts_word));
        self.steps.truncate(self.done);
        self.steps.push(Step {
            redo: splices.clone(),
            undo,
            before: self.carets.clone(),
            after: carets.clone(),
            kind,
            time,
            joined,
            by,
            foreign: false,
        });
        if self.steps.len() > STEPS {
            self.steps.drain(..STEPS / 10);
            self.steps[0].joined = false;
        }
        self.done = self.steps.len();
        self.carry(&splices, by);
        self.put(&splices, carets);
        if by == By::User && !self.reviewing() {
            self.created = false;
        }
    }

    fn own(&self) -> bool {
        self.steps.iter().all(|step| step.by != By::Other)
    }

    /// Go back or forward by one step. Says whether nothing that can come back is from another program.
    pub fn undo(&mut self, back: bool) -> Option<bool> {
        let mut own = self.own();
        let mut moved = false;
        loop {
            let index = if back { self.done.checked_sub(1)? } else { self.done };
            let step = self.steps.get(index).filter(|step| back || !moved || step.joined);
            let Some(step) = step else { return moved.then_some(own) };
            let (splices, carets) = if back { (&step.undo, &step.before) } else { (&step.redo, &step.after) };
            let (splices, carets, joined, by) = (splices.clone(), carets.clone(), step.joined, step.by);
            own &= !step.foreign;
            moved = true;
            self.done = if back { index } else { index + 1 };
            self.closers.clear();
            self.carry(&splices, by);
            self.put(&splices, carets);
            if back && !joined {
                return Some(own);
            }
        }
    }

    /// Take over what a build of an older text said. Places that changed since then are left out.
    pub fn built(&mut self, old: &str, found: Vec<Problem>) {
        self.problems.retain(|problem| !problem.build);
        let splices = difference(old, &self.text);
        let lines = Lines::new(old);
        for mut problem in found {
            let line = lines.range(old, lines.of(problem.range.start));
            if !splices.iter().any(|splice| touches(splice, &line)) {
                let place = |at| moved(at, &splices, true);
                problem.range = place(problem.range.start)..place(problem.range.end);
                self.problems.push(problem);
            }
        }
        self.problems.sort_by_key(|problem| problem.range.start);
    }

    /// Take over what the code helper said about a text that may be a little older.
    pub fn checked(&mut self, old: &str, found: Vec<Problem>) {
        self.problems.retain(|problem| problem.build);
        let splices = if old == self.text { Vec::new() } else { difference(old, &self.text) };
        self.problems.extend(found.into_iter().map(|mut problem| {
            let start = moved(problem.range.start, &splices, true);
            problem.range = start..moved(problem.range.end, &splices, false).max(start);
            problem
        }));
        self.problems.sort_by_key(|problem| problem.range.start);
    }

    /// Take over a text that something else changed, as a step that can be undone.
    pub fn sync(&mut self, text: &str, time: f64) {
        self.follow(text, By::Other, time);
    }

    /// Take over what an assistant made of the text, and show it until the user keeps or undoes it. Changes
    /// that are still open stay open. `foreign` is for a text that the user may never have trusted.
    pub fn revise(&mut self, text: &str, foreign: bool, time: f64) {
        if self.base.is_none() {
            self.base = Some(self.text.clone());
            self.foreign = false;
        }
        if self.text != text {
            self.foreign |= foreign;
            self.follow(text, By::Assistant, time);
            self.mark_step(foreign);
        }
    }

    fn mark_step(&mut self, foreign: bool) {
        if let Some(step) = self.steps.last_mut() {
            step.foreign = foreign;
        }
    }

    fn follow(&mut self, text: &str, by: By, time: f64) {
        if self.text == text {
            return;
        }
        let splices = difference(&self.text, text);
        let carets = self.carets.map(|c| {
            let head = moved(c.head, &splices, true);
            Caret::new(if c.is_empty() { head } else { moved(c.anchor, &splices, false) }, head)
        });
        self.commit(Change { splices, carets }, Kind::Command, by, time);
    }

    pub fn reviewing(&self) -> bool {
        self.base.is_some()
    }
    /// Whether this newly created assistant file has been reverted all the way back to empty.
    pub fn removed(&self) -> bool {
        self.created && self.text.is_empty() && !self.reviewing()
    }
    /// Keep the new lines or bring the old ones back, for one change or all of them. Says whether nothing
    /// that came back is from another program.
    pub fn decide(&mut self, hunk: Option<usize>, keep: bool, time: f64) -> bool {
        let Some(base) = &self.base else { return true };
        let wanted: Vec<_> = self
            .hunks
            .iter()
            .enumerate()
            .filter(|(i, _)| hunk.is_none_or(|hunk| hunk == *i))
            .map(|(_, h)| (h.old.clone(), h.new.clone()))
            .collect();
        if keep {
            let new: Vec<_> = wanted.into_iter().map(|(old, new)| Splice::new(old, &self.text[new])).collect();
            self.base = Some(apply(base, &new));
            self.compare();
            self.arrange();
            if !self.reviewing() {
                self.created = false;
            }
            true
        } else {
            let own = self.own() && !self.foreign;
            let old: Vec<_> = wanted.into_iter().map(|(old, new)| Splice::new(new, &base[old])).collect();
            let carets = self.carets.map(|c| Caret::at(moved(c.head, &old, false)));
            // The old lines can be from an assistant too.
            if !old.is_empty() {
                self.commit(Change { splices: old, carets }, Kind::Command, By::Assistant, time);
                self.mark_step(!own);
            }
            if !self.reviewing() && !self.removed() {
                self.created = false;
            }
            own
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(page: &mut Page, text: &str, time: f64) {
        for c in text.chars() {
            let change = page.view(2, |view| view.insert(&c.to_string()));
            page.commit(change, Kind::Typing, By::User, time);
        }
    }

    #[test]
    fn undo_goes_by_words_and_puts_the_carets_back() {
        let mut page = Page::new("a.ino", "x\n");
        page.select(Carets::one(Caret::at(1)));
        type_text(&mut page, " one two", 1.);
        type_text(&mut page, "!", 9.);
        assert_eq!(page.text, "x one two!\n");
        for text in ["x one two\n", "x one \n", "x \n", "x\n"] {
            assert_eq!(page.undo(true), Some(true));
            assert_eq!(page.text, text);
        }
        assert_eq!((page.undo(true), page.carets.main()), (None, Caret::at(1)));
        for text in ["x \n", "x one \n", "x one two\n"] {
            assert_eq!((page.undo(false), page.text.as_str()), (Some(true), text));
        }
        // Another edit drops what could be done again.
        type_text(&mut page, "?", 9.);
        assert_eq!((page.undo(false), page.text.as_str()), (None, "x one two?\n"));
    }

    #[test]
    fn an_edit_from_elsewhere_can_be_undone_and_keeps_the_caret() {
        let mut page = Page::new("a.ino", "a\nb\nc\n");
        page.select(Carets::one(Caret::at(2)));
        type_text(&mut page, "x", 1.);
        page.sync("a\nnew\nxb\nc2\n", 2.);
        assert_eq!(page.carets.main(), Caret::at(7), "it stays behind the x");
        assert_eq!((page.undo(true), page.text.as_str()), (Some(false), "a\nxb\nc\n"));
        // The own step before it could bring back what came from elsewhere too.
        assert_eq!((page.undo(true), page.text.as_str()), (Some(false), "a\nb\nc\n"));
        assert_eq!((page.undo(false), page.undo(false)), (Some(false), Some(false)));
        assert_eq!(page.text, "a\nnew\nxb\nc2\n");
    }

    #[test]
    fn folds_hide_lines_and_follow_edits() {
        let mut page = Page::new("a.ino", "a\nvoid f() {\n  if (b) {\n    c;\n  }\n}\nd\n");
        page.toggle_fold(1);
        assert_eq!(page.rows, [0, 1, 5, 6, 7].map(Row::Line));
        assert_eq!(
            (page.row(3), page.row(5), page.line_from(1, 1), page.line_from(6, -3)),
            (1, 2, Some(5), Some(0))
        );
        page.select(Carets::one(Caret::at(0)));
        type_text(&mut page, "\n", 1.);
        assert_eq!(page.rows, [0, 1, 2, 6, 7, 8].map(Row::Line));
        // A caret that goes into the lines opens them.
        page.select(Carets::one(Caret::at(page.text.find("c;").unwrap())));
        assert_eq!(page.rows.len(), page.lines.count());
        page.fold_all(true);
        assert_eq!(page.rows, [0, 1, 2, 6, 7, 8].map(Row::Line));
        assert_eq!(page.lines.of(page.carets.main().head), 2, "no caret is hidden");
        page.fold_all(false);
        page.select(Carets::one(Caret::at(page.text.find("c;").unwrap())));
        page.fold_here(true);
        assert_eq!(page.rows.len(), page.lines.count() - 1, "the inner block");
        page.fold_here(false);
        assert_eq!(page.rows.len(), page.lines.count());
        // Without the brace there is nothing to fold.
        page.toggle_fold(2);
        let at = page.text.find('{').unwrap();
        page.commit(
            Change { splices: vec![Splice::new(at..at + 1, "")], carets: Carets::default() },
            Kind::Command,
            By::User,
            2.,
        );
        assert_eq!(page.rows.len(), page.lines.count());
    }

    #[test]
    fn build_problems_go_with_their_line() {
        let mut page = Page::new("a.ino", "one\ntwo\nthree\n");
        let problem =
            |range, build| Problem { range, severity: Severity::Error, message: "no".into(), fix: None, build };
        page.problems = vec![problem(4..7, true), problem(8..13, true), problem(4..7, false)];
        page.select(Carets::one(Caret::at(0)));
        type_text(&mut page, "µ", 1.);
        assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [6..9, 10..15, 6..9]);
        page.select(Carets::one(Caret::at(9)));
        type_text(&mut page, "s", 1.);
        assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [11..16, 6..9]);
    }

    #[test]
    fn an_old_build_only_marks_what_is_still_there() {
        let mut page = Page::new("a.ino", "new\none\nTWO\nthree\n");
        let problem =
            |range, build| Problem { range, severity: Severity::Error, message: "no".into(), fix: None, build };
        page.problems = vec![problem(0..3, true), problem(0..3, false)];
        page.built("one\ntwo\nthree\n", vec![problem(8..13, true), problem(4..7, true), problem(0..3, true)]);
        assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [0..3, 4..7, 12..17]);
    }

    #[test]
    fn the_code_helper_may_be_a_little_behind() {
        let mut page = Page::new("a.ino", "new\none\ntwo\n");
        let problem =
            |range, build| Problem { range, severity: Severity::Error, message: "no".into(), fix: None, build };
        page.problems = vec![problem(0..3, true), problem(0..3, false)];
        page.checked("one\ntwo\n", vec![problem(4..7, false), problem(0..3, false)]);
        assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [0..3, 4..7, 8..11]);
        page.checked("new\none\ntwo\n", vec![]);
        assert_eq!(page.problems.len(), 1);
    }

    #[test]
    fn changes_are_kept_or_undone_one_by_one() {
        let old = "a\nb\nc\nd\ne\n";
        let mut page = Page::new("a.ino", old);
        page.revise("a\nB\nB2\nc\ne\nf", false, 1.);
        let hunks: Vec<_> = page.hunks.iter().map(|h| h.lines.clone()).collect();
        assert_eq!((hunks, page.gone.clone()), (vec![1..3, 4..4, 5..6], vec!["b".to_owned(), "d".into()]));
        use Row::*;
        assert_eq!(page.rows, [Line(0), Gone(0), Line(1), Line(2), Line(3), Gone(1), Line(4), Line(5)]);
        page.decide(Some(0), true, 2.);
        assert_eq!((page.hunks.len(), page.text.as_str()), (2, "a\nB\nB2\nc\ne\nf"));
        page.decide(Some(0), false, 2.);
        assert_eq!((page.hunks.len(), page.text.as_str()), (1, "a\nB\nB2\nc\nd\ne\nf"));
        page.decide(None, false, 4.);
        assert_eq!((page.text.as_str(), page.reviewing()), ("a\nB\nB2\nc\nd\ne\n", false));
        assert_eq!(page.undo(true), Some(true), "an assistant's edit keeps the trust");
        page.undo(false);
        // Everything that was removed at the end is still shown.
        page.revise("", false, 5.);
        assert_eq!((page.gone.len(), page.rows.len()), (6, 7));
        page.decide(None, true, 6.);
        assert!(!page.reviewing() && page.rows == [Line(0)]);
    }

    #[test]
    fn typing_beside_a_change_is_not_part_of_it() {
        let mut page = Page::new("a.ino", "a\nb\nc\nd\ne");
        page.revise("a\nB\nc\ne!", false, 1.);
        let hunks = |page: &Page| page.hunks.iter().map(|h| h.lines.clone()).collect::<Vec<_>>();
        assert_eq!(hunks(&page), [1..2, 3..4]);
        // Above, right behind and in between.
        for (at, text) in [(0, "µ\n"), (7, "x\n"), (9, "y")] {
            page.select(Carets::one(Caret::at(at)));
            type_text(&mut page, text, at as f64 + 10.);
        }
        assert_eq!(page.text, "µ\na\nB\nx\nyc\ne!");
        assert_eq!(hunks(&page), [2..3, 5..6]);
        // In a changed line it belongs to the change, also at the end of the file.
        for at in [6, page.text.len() + 1] {
            page.select(Carets::one(Caret::at(at)));
            type_text(&mut page, "+", at as f64 + 30.);
        }
        assert_eq!((page.text.as_str(), hunks(&page)), ("µ\na\nB+\nx\nyc\ne!+", vec![2..3, 5..6]));
        page.undo(true);
        page.undo(true);
        page.undo(true);
        assert_eq!((page.text.as_str(), hunks(&page)), ("µ\na\nB\nx\nc\ne!", vec![2..3, 5..6]));
        page.decide(None, false, 90.);
        assert_eq!((page.text.as_str(), page.reviewing()), ("µ\na\nb\nx\nc\nd\ne", false));
    }

    #[test]
    fn typing_across_a_change_joins_it() {
        let mut page = Page::new("a.ino", "a\nb\nc\nd\n");
        page.revise("a\nc\nd\n", false, 1.);
        page.select(Carets::one(Caret::new(1, 3)));
        type_text(&mut page, "-", 2.);
        assert_eq!(page.text, "a-\nd\n");
        page.decide(None, false, 3.);
        assert_eq!((page.text.as_str(), page.reviewing()), ("a\nb\nc\nd\n", false));
    }
}
