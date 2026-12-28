//! Code tabs: what the user types goes into the project, and other parts open places in it.
use crate::{
    App, Project, debugger,
    editor::{
        Marks, Typed,
        page::{Problem, Severity},
        text::{Lines, at_column, word},
    },
    libraries::split_key,
};
use eframe::egui::Ui;
use embedded_lab::desktop::Family;
use std::{collections::BTreeMap, sync::Arc};

/// Places that the user jumped away from.
#[derive(Default)]
pub(crate) struct Trail {
    back: Vec<(String, usize)>,
    forward: Vec<(String, usize)>,
}

impl Trail {
    const LENGTH: usize = 100;

    pub fn leave(&mut self, tab: &str, at: usize) {
        self.forward.clear();
        self.back.push((tab.into(), at));
        if self.back.len() > Self::LENGTH {
            self.back.remove(0);
        }
    }
    fn step(&mut self, back: bool) -> Option<(String, usize)> {
        if back { self.back.pop() } else { self.forward.pop() }
    }
    fn arrive(&mut self, back: bool, from: (String, usize)) {
        if back { self.forward.push(from) } else { self.back.push(from) }
    }
}

impl App {
    /// The editor of a tab. Returns its new text when the user changed it.
    pub(crate) fn code(&mut self, ui: &mut Ui, tab: &str) -> Option<Typed> {
        let pins = self.lit_pins(tab);
        let text = self.project.text(tab)?;
        let file = debugger::file(&self.project, tab);
        let others = self.project.firmware().filter(|(name, _)| *name != tab).map(|(_, text)| text.as_str());
        let marks = Marks { debugger: &self.debugger, file: file.clone(), others: others.collect(), pins };
        let typed = self.editor.edit(ui, tab, text, &marks);
        self.click_breakpoint(file.as_deref());
        self.call_pins(ui.ctx(), tab);
        typed
    }

    /// Put the new text of a tab into the project.
    pub(crate) fn typed(&mut self, tab: &str, typed: Typed) {
        if typed.removed
            && split_key(tab).is_none()
            && tab != self.project.main()
            && tab != crate::project::STANDALONE_ANALOG
        {
            self.project.files.remove(tab);
            self.editor.remove(tab);
            self.clear_cut(tab);
            self.panes.tabs.retain(|t| t != tab);
            if self.panes.passing.as_deref() == Some(tab) {
                self.panes.passing = None;
            }
            self.panes.clear_selection();
            if self.active == tab {
                self.active = self.project.main();
                if !self.panes.tabs.contains(&self.active) {
                    self.panes.tabs.push(self.active.clone());
                }
            }
            if typed.own {
                self.edited_here()
            } else {
                self.edited()
            }
            return;
        }
        self.panes.keep_tab(tab);
        let file = debugger::file(&self.project, tab);
        if let (Some(file), Some(old)) = (&file, self.project.text(tab)) {
            self.debugger.edited(file, old, &typed.text);
        }
        match split_key(tab) {
            Some((dir, path)) => {
                // Other projects keep the original.
                let copied = self.copy_library(dir);
                let files = self.project.library_mut(dir).and_then(|library| library.edited.as_mut());
                let Some(text) = files.and_then(|files| files.get_mut(path)) else { return };
                *Arc::make_mut(text) = typed.text;
                if copied {
                    self.library_copied(dir);
                }
            }
            None => {
                self.project.files.insert(tab.into(), typed.text);
            }
        }
        if typed.own { self.edited_here() } else { self.edited() }
    }

    /// Open a tab at a line from 1.
    pub(crate) fn open_line(&mut self, tab: String, line: usize) {
        self.wiring = false;
        self.editor.goto(line);
        self.active = tab;
        if !self.panes.tabs.contains(&self.active) {
            self.panes.tabs.push(self.active.clone());
        }
    }

    /// Mark what an edit changed since `old`, so the user can keep or undo each place. Undoing makes
    /// the project ask for trust again if the old one was `foreign`.
    pub(crate) fn review_edits(&mut self, old: &Project, foreign: bool) {
        for (name, text) in &self.project.files {
            match old.files.get(name) {
                Some(before) if before != text => self.editor.review(name, before, text, foreign),
                None if name != crate::project::STANDALONE_ANALOG => {
                    self.editor.review_created(name, text, foreign);
                }
                _ => {}
            }
        }
    }

    /// The files with changes to look at and how many each has, the open one first.
    pub(crate) fn under_review(&mut self) -> Vec<(String, usize)> {
        let (project, active) = (&self.project, &self.active);
        self.editor.catch_up(|name| project.text(name));
        let pages = self.editor.pages().filter(|(name, page)| page.reviewing() && project.has_text(name));
        let mut all: Vec<_> = pages.map(|(name, page)| (name.clone(), page.hunks.len())).collect();
        all.sort_by_key(|(name, _)| (name != active, name.clone()));
        all
    }

    /// Keep or undo all changes of assistants that are still marked, in every file and the wiring.
    pub(crate) fn decide_changes(&mut self, keep: bool) {
        if !keep && !self.finish_fields() {
            return;
        }
        // Only the wiring can refuse, and then nothing is undone.
        if let Some(graph) = &mut self.project.graph
            && let Err(e) = self.canvas.decide(graph, keep)
        {
            self.notice = format!("Nothing was undone. {e}");
            return;
        }
        for (name, _) in self.under_review() {
            if let Some(typed) = self.editor.decide(&name, keep) {
                self.typed(&name, typed);
            }
        }
    }

    /// Go to the change below the caret, in this file, the next one or the wiring.
    pub(crate) fn next_change(&mut self) {
        let here = (self.active.clone(), self.editor.selection(&self.active).start);
        let mut places: Vec<_> = Vec::new();
        for (name, page) in self.editor.pages().filter(|(name, _)| self.project.has_text(name)) {
            places.extend(page.hunks.iter().map(|hunk| (name.clone(), page.lines.start(hunk.lines.start))));
        }
        places.sort();
        let next = if self.wiring { places.first() } else { places.iter().find(|place| **place > here) };
        if next.is_none() && self.canvas.marked() && !self.wiring_shown() {
            self.wiring = true;
        } else if let Some((name, at)) = next.or(places.first()).cloned() {
            self.open_range(name, at..at);
        }
    }

    /// Mark what the build that just ended said about the code.
    pub(crate) fn mark_build(&mut self) {
        let Some((built, board)) = &self.monitor.source else { return };
        let mut found: BTreeMap<&str, Vec<Problem>> = BTreeMap::new();
        for (tab, line, column, error, message) in self.monitor.found() {
            let Some(text) = built.text(tab) else { continue };
            let lines = Lines::new(text);
            if line == 0 || line > lines.count() {
                continue;
            }
            let code = lines.text(text, line - 1);
            // The newer compiler counts what is on screen, the older one bytes.
            let at = match board.family() {
                Family::Esp32 => at_column(code, column - 1, 8),
                Family::Avr | Family::Esp8266 | Family::Added => {
                    (0..column.min(code.len() + 1)).rev().find(|at| code.is_char_boundary(*at)).unwrap_or_default()
                }
            };
            let start = lines.start(line - 1);
            let name = word(text, start + at);
            found.entry(tab).or_default().push(Problem {
                range: start + at..name.end.max(start + at),
                severity: if error { Severity::Error } else { Severity::Warning },
                message: message.into(),
                fix: None,
                build: true,
            });
        }
        for (_, page) in self.editor.pages() {
            page.problems.retain(|problem| !problem.build);
        }
        for (tab, problems) in found {
            if let (Some(old), Some(text)) = (built.text(tab), self.project.text(tab)) {
                self.editor.page(tab, text).built(old, problems);
            }
        }
    }

    /// Go to the next error, or to the next warning if there is none.
    pub(crate) fn next_problem(&mut self, back: bool) {
        let main = self.project.main();
        let mut all: Vec<_> = Vec::new();
        for (tab, page) in self.editor.pages() {
            if self.project.text(tab).is_some_and(|text| *text == page.text) {
                let problems = page.problems.iter().filter(|p| p.severity > Severity::Hint);
                all.extend(
                    problems.map(|p| (*tab != main, tab.clone(), p.range.clone(), p.severity, p.message.clone())),
                );
            }
        }
        let worst = all.iter().map(|(.., severity, _)| *severity).max();
        all.retain(|(.., severity, _)| Some(*severity) == worst);
        all.sort_by_key(|(second, tab, range, ..)| (*second, tab.clone(), range.start));
        all.dedup_by(|a, b| a.1 == b.1 && a.2.start == b.2.start);
        let count = all.len();
        if count == 0 {
            self.notice = if self.language.is_ready() {
                "No errors to go to.".into()
            } else {
                "No errors to go to. Build the sketch to look for some.".into()
            };
            return;
        }
        let here = (self.active != main, self.active.clone(), self.editor.selection(&self.active).start);
        let place = |(second, tab, range, ..): &(bool, String, std::ops::Range<usize>, Severity, String)| {
            (*second, tab.clone(), range.start)
        };
        // The first one from the start of a file is also reached if the caret is already there.
        let index = if back {
            all.iter().rposition(|p| place(p) < here).unwrap_or(count - 1)
        } else {
            let fresh = self.editor.at_problem != Some(here.clone());
            all.iter().position(|p| place(p) > here || fresh && place(p) == here).unwrap_or_default()
        };
        let next = all.swap_remove(index);
        self.editor.at_problem = Some(place(&next));
        let (_, tab, range, _, message) = next;
        let message = message.lines().next().unwrap_or_default();
        self.notice = format!("{} of {count} · {message}", index + 1);
        self.trail.leave(&self.active, self.editor.selection(&self.active).start);
        self.open_range(tab, range.start..range.start);
    }

    /// Go back to where the caret was before a jump, or forward again.
    pub(crate) fn go_along(&mut self, back: bool) {
        let here = (self.active.clone(), self.editor.selection(&self.active).start);
        while let Some((tab, at)) = self.trail.step(back) {
            let Some(text) = self.project.text(&tab).filter(|_| (&tab, at) != (&here.0, here.1)) else { continue };
            let at = (0..=at.min(text.len())).rev().find(|at| text.is_char_boundary(*at)).unwrap_or_default();
            self.trail.arrive(back, here);
            self.open_range(tab, at..at);
            return;
        }
        self.notice = if back { "No earlier place" } else { "No later place" }.into();
    }

    /// Open a tab and select a part of it.
    pub(crate) fn open_range(&mut self, tab: String, range: std::ops::Range<usize>) {
        self.open_line(tab, 1);
        self.editor.select(range, true);
    }
}
