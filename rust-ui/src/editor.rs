//! The code editor: open files, what other parts ask of them, and what they ask of the code helper.
pub mod assist;
mod command;
pub mod page;
pub mod pins;
mod search;
pub mod syntax;
pub mod text;
mod view;

use crate::shortcuts::{Keys, Shortcut};
use assist::{Assist, Fix, Item};
use command::Change;
use eframe::egui::{Event, Key, Modifiers};
use page::{By, Kind, Page};
use std::{collections::BTreeMap, ops::Range};
use text::{Caret, Carets, Splice};
pub use view::Marks;

pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 9. ..=28.;
pub const TAB_WIDTHS: std::ops::RangeInclusive<usize> = 1..=8;

/// Something about the code that the editor cannot answer. Places are bytes of the shown file.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Complete { at: usize, start: usize },
    Signature { at: usize },
    Hover { at: usize },
    Define { at: usize },
    Uses { at: usize },
    Rename { at: usize, name: String },
    Fix { at: usize },
    Format,
}

/// A new text of a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Typed {
    pub text: String,
    /// The user or an assistant made this change here. Everything else asks for trust again.
    pub own: bool,
    /// True when undoing a newly created assistant file removed its entire contents.
    pub removed: bool,
}

pub struct Editor {
    /// Where the main caret is, from 0.
    pub line: usize,
    pub column: usize,
    pub search: search::Search,
    pub assist: Assist,
    pages: BTreeMap<String, Page>,
    /// Bytes to select and scroll to, and whether the code takes the keyboard.
    jump: Option<(Range<usize>, bool)>,
    /// A line from 1 to select, once its file is shown.
    line_jump: Option<usize>,
    /// A line from 1 to scroll to if it is out of sight.
    reveal: Option<usize>,
    /// A line from 1 whose breakpoint was clicked.
    pub toggled: Option<usize>,
    pub session: u64,
    /// The place in the code that the pointer is on.
    pub over: Option<usize>,
    /// The problem that was gone to last.
    pub at_problem: Option<(bool, String, usize)>,
    pub notice: String,
    pub asks: Vec<Ask>,
    /// The fix that the user took from the list.
    pub chosen: Option<Fix>,
    pub font_size: f32,
    pub tab_width: usize,
    /// Text that is being composed for a language with more signs than keys.
    composing: String,
    /// Whole lines that were copied without a selection.
    copied_lines: Option<String>,
    /// When a caret last moved, so that it does not blink then.
    moved_at: f64,
    clicks: view::Clicks,
    /// Keys from a menu, for the next frame.
    queued: Vec<Event>,
    /// Take the keyboard.
    grab: bool,
    /// How far the wheel went towards another text size.
    wheel: f32,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            line: 0,
            column: 0,
            search: Default::default(),
            assist: Default::default(),
            pages: BTreeMap::new(),
            jump: None,
            line_jump: None,
            reveal: None,
            toggled: None,
            session: 0,
            over: None,
            at_problem: None,
            notice: String::new(),
            asks: Vec::new(),
            chosen: None,
            font_size: 15.,
            tab_width: 2,
            composing: String::new(),
            copied_lines: None,
            moved_at: 0.,
            clicks: Default::default(),
            queued: Vec::new(),
            grab: false,
            wheel: 0.,
        }
    }
}

impl Editor {
    /// Forget every file, for another project.
    pub fn reset(&mut self) {
        *self = Self {
            session: self.session + 1,
            font_size: self.font_size,
            tab_width: self.tab_width,
            copied_lines: self.copied_lines.take(),
            ..Self::default()
        };
    }
    pub fn rename(&mut self, old: &str, new: &str) {
        if let Some(page) = self.pages.remove(old) {
            self.pages.insert(new.into(), page);
        }
    }
    pub fn remove(&mut self, name: &str) {
        self.pages.remove(name);
    }
    /// Do what a key does, for a menu.
    pub fn press(&mut self, key: Key, modifiers: Modifiers) {
        self.grab = true;
        self.queued.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
    }
    pub fn press_for(&mut self, shortcut: Shortcut) {
        let Keys { key, modifiers } = shortcut.standard();
        self.press(key, modifiers);
    }
    pub fn focus(&mut self) {
        self.grab = true;
    }
    /// Go to a line from 1.
    pub fn goto(&mut self, line: usize) {
        self.jump = None;
        self.line_jump = Some(line);
    }
    pub fn select(&mut self, range: Range<usize>, focus: bool) {
        self.line_jump = None;
        self.jump = Some((range, focus));
    }
    pub fn reveal(&mut self, line: usize) {
        self.reveal = Some(line);
    }
    /// The selected bytes of a file.
    pub fn selection(&self, name: &str) -> Range<usize> {
        self.pages.get(name).map_or(0..0, |page| page.carets.main().range())
    }
    /// Escape closes something here before it ends a run.
    pub fn takes_escape(&self, name: &str) -> bool {
        self.search.takes_escape()
            || self.assist.has_list()
            || self.assist.has_signature()
            || self.pages.get(name).is_some_and(|page| page.carets.len() > 1)
    }
    pub fn page(&mut self, name: &str, text: &str) -> &mut Page {
        let page = self.pages.entry(name.into()).or_insert_with(|| Page::new(name, text));
        page.sync(text, self.moved_at);
        page
    }
    #[cfg(test)]
    pub fn page_of(&self, name: &str) -> Option<&Page> {
        self.pages.get(name)
    }
    /// Names for the word that starts at a place, and whether these are all.
    pub fn found(&mut self, name: &str, start: usize, items: Vec<Item>, complete: bool) {
        if let Some(page) = self.pages.get(name) {
            self.assist.found(page, start, items, complete);
        }
    }
    pub fn pages(&mut self) -> impl Iterator<Item = (&String, &mut Page)> {
        self.pages.iter_mut()
    }
    /// Change a file for the user, who can undo it like something typed.
    pub fn change(&mut self, name: &str, text: &str, splices: Vec<Splice>) -> Typed {
        let time = self.moved_at;
        let page = self.page(name, text);
        let carets = page.carets.map(|c| Caret::at(text::moved(c.head, &splices, true)));
        page.commit(Change { splices, carets }, Kind::Command, By::User, time);
        Typed { text: page.text.clone(), own: true, removed: false }
    }
    /// Show what an edit changed in a file until the user keeps or undoes it. `foreign` is for an old text that
    /// the user may never have trusted.
    pub fn review(&mut self, name: &str, old: &str, new: &str, foreign: bool) {
        let time = self.moved_at;
        let page = self.page(name, old);
        page.revise(new, foreign, time);
    }
    /// Show a newly created file from an assistant so the user can keep or undo it.
    pub fn review_created(&mut self, name: &str, text: &str, foreign: bool) {
        let time = self.moved_at;
        let mut page = Page::new(name, "");
        page.created = true;
        page.revise(text, foreign, time);
        self.pages.insert(name.into(), page);
    }
    /// Show what other parts of SiFlux did to the files under review, also to those that are not on screen.
    pub fn catch_up<'a>(&mut self, text: impl Fn(&str) -> Option<&'a String>) {
        for (name, page) in self.pages.iter_mut().filter(|(_, page)| page.reviewing()) {
            if let Some(text) = text(name) {
                page.sync(text, self.moved_at);
            }
        }
    }
    /// Keep or undo everything that is under review in a file.
    pub fn decide(&mut self, name: &str, keep: bool) -> Option<Typed> {
        let time = self.moved_at;
        let page = self.pages.get_mut(name)?;
        let own = page.decide(None, keep, time);
        (!keep).then(|| Typed { text: page.text.clone(), own, removed: page.removed() })
    }
}

/// The columns of a level in a text and whether it uses tabs. `width` is for tabs and for what is not indented.
pub fn indentation(text: &str, width: usize) -> (usize, bool) {
    let style = command::Style::of(text, width);
    (style.width, style.tabs)
}

fn whole(text: &str) -> Carets {
    Carets::one(Caret::new(0, text.len()))
}

/// The name at a byte of a text, but not of a member.
fn variable_at(text: &str, at: usize) -> Option<&str> {
    let range = text::word(text, at);
    let before = text[..range.start].trim_end();
    let name = &text[range];
    let member = before.ends_with('.') || before.ends_with("->");
    (!name.is_empty() && !name.as_bytes()[0].is_ascii_digit() && !member).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_of_variables_have_a_value() {
        let text = "µ = point.x + p->y + count2(3);";
        for (needle, name) in [
            ("point", Some("point")),
            ("oint", Some("point")),
            ("x +", None),
            ("y +", None),
            ("count2", Some("count2")),
            ("3)", None),
            ("= p", None),
        ] {
            assert_eq!(variable_at(text, text.find(needle).unwrap()), name, "{needle}");
        }
        assert_eq!(variable_at(text, text.len()), None);
    }
}
