//! Breakpoints of the project, and where a debugged sketch is.
pub mod panel;

use crate::{App, project::Project};
use embedded_lab::desktop::{
    can_debug, check_simulate,
    debug::{Command, Frame, Position, Reason, State, Variable},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// The name of the main sketch in the simulator, whatever the project is called.
const MAIN: &str = "blink.ino";

/// How to start a run that can stop.
#[derive(Clone, Default)]
pub struct Launch {
    pub breakpoints: BTreeSet<Position>,
    /// A step stops the sketch at the first line of setup().
    pub first: Option<Command>,
}

#[derive(Default)]
pub struct Debugger {
    /// Files as the simulator names them, so that renaming the project keeps them.
    breakpoints: BTreeSet<Position>,
    state: Arc<State>,
    /// The function on the stack whose variables are shown.
    frame: usize,
    /// The next stop ends a step, which stays with the circuit if that is what is open.
    stepping: bool,
    /// Values at the last stop, and the names of those that changed since the one before.
    values: BTreeMap<String, String>,
    changed: BTreeSet<String>,
}

/// The file in the simulator behind a tab, if the sketch can stop in it.
pub fn file(project: &Project, tab: &str) -> Option<String> {
    let (_, kind) = tab.rsplit_once('.')?;
    let code = ["ino", "h", "hh", "hpp", "c", "cpp", "tpp", "ipp"];
    if !code.contains(&kind.to_ascii_lowercase().as_str()) || !project.has_text(tab) {
        return None;
    }
    Some(if tab == project.main() { MAIN.into() } else { tab.into() })
}

/// The tab that shows a file of the simulator.
fn tab_of(project: &Project, file: &str) -> Option<String> {
    let tab = if file == MAIN { project.main() } else { file.to_owned() };
    project.has_text(&tab).then_some(tab)
}

/// Names of variables with their values, `parent/child` for members.
fn flatten(path: &str, variables: &[Variable], values: &mut BTreeMap<String, String>) {
    for variable in variables {
        let path = format!("{path}/{}", variable.name);
        flatten(&path, &variable.children, values);
        values.insert(path, variable.value.clone().unwrap_or_default());
    }
}

/// Where a line went when a text changed. Nothing if it was deleted.
fn moved(line: u32, old: &str, new: &str) -> Option<u32> {
    let start = old.split_inclusive('\n').take(line as usize - 1).map(str::len).sum::<usize>();
    let text = old[start..].split('\n').next().unwrap_or_default();
    // A line is where its text is, so that a new line above pushes it down.
    let anchor = start + text.len() - text.trim_start().len();
    let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
    let head = same(&mut old.bytes().zip(new.bytes()));
    let rest = old.len().min(new.len()) - head;
    let tail = same(&mut old.bytes().rev().zip(new.bytes().rev())).min(rest);
    let count = |text: &str, from: usize, to: usize| {
        text.as_bytes()[from..to].iter().filter(|&&b| b == b'\n').count() as u32
    };
    let (gone, added) = (count(old, head, old.len() - tail), count(new, head, new.len() - tail));
    if anchor < head || head == old.len() {
        Some(line)
    } else if anchor >= old.len() - tail {
        Some(line + added - gone)
    } else {
        let first = count(old, 0, head) + 1;
        // Its text is gone. Keep the breakpoint if something else took its place.
        (new.len() - tail > head || start + text.len() >= old.len() - tail).then_some(first)
    }
}

impl Debugger {
    pub fn is_stopped(&self) -> bool {
        self.state.stop.is_some()
    }

    fn frames(&self) -> &[Frame] {
        self.state.stop.as_ref().map_or(&[], |stop| &stop.frames)
    }

    /// Whether a line has a breakpoint, and whether the running sketch can stop there.
    pub fn breakpoint(&self, file: &str, line: usize) -> Option<bool> {
        let position = (file.to_owned(), line as u32);
        self.breakpoints
            .contains(&position)
            .then(|| self.state.breakpoints.get(&position).is_none_or(Option::is_some))
    }

    /// The line of the selected function, and whether the sketch is there. It waits for the
    /// function that it called otherwise.
    pub fn line(&self, file: &str) -> Option<(usize, bool)> {
        let (name, line) = self.frames().get(self.frame)?.position.as_ref()?;
        let inner = &self.frames()[..self.frame];
        (name == file).then(|| (*line as usize, inner.iter().all(|f| f.position.is_none())))
    }

    /// The value of a variable at the current stop.
    pub fn value(&self, name: &str) -> Option<String> {
        let frame = self.frames().get(self.frame)?;
        let variable = frame.variables.iter().chain(&self.state.globals).find(|v| v.name == name)?;
        let value = variable.value.as_deref().unwrap_or("not available here");
        Some(format!("{name} = {value}\n{}", variable.kind))
    }

    /// Breakpoints in files that the project has.
    fn wanted(&self, project: &Project) -> BTreeSet<Position> {
        self.breakpoints.iter().filter(|(file, _)| tab_of(project, file).is_some()).cloned().collect()
    }

    pub fn clear(&mut self) {
        self.breakpoints.clear();
    }

    /// Keep the breakpoints of a file at their code after an edit.
    pub fn edited(&mut self, file: &str, old: &str, new: &str) {
        let lines: Vec<_> = self.breakpoints.iter().filter(|(name, _)| name == file).cloned().collect();
        for position in &lines {
            self.breakpoints.remove(position);
        }
        self.breakpoints.extend(lines.into_iter().filter_map(|(file, line)| Some((file, moved(line, old, new)?))));
    }

    /// Follow every file into another version of the project.
    pub fn project_changed(&mut self, old: &Project, new: &Project) {
        let files: BTreeSet<_> = self.breakpoints.iter().map(|(file, _)| file.clone()).collect();
        for file in files {
            let text = |project: &Project| tab_of(project, &file).and_then(|tab| project.text(&tab).cloned());
            if let (Some(old), Some(new)) = (text(old), text(new)) {
                self.edited(&file, &old, &new);
            }
        }
    }
}

impl App {
    fn can_debug(&self) -> Result<(), &'static str> {
        if !can_debug(self.board().id) {
            return Err("Breakpoints and steps work with AVR boards for now");
        }
        if self.project.graph.as_ref().is_some_and(|g| g["version"] == 1) {
            return Err("The fixed button kit cannot stop at lines");
        }
        Ok(())
    }

    /// Run in the simulator. With breakpoints, the sketch is built so that it can stop at them.
    pub fn ask_build_live(&mut self, ctx: &eframe::egui::Context) {
        let breakpoints = self.debugger.wanted(&self.project);
        if breakpoints.is_empty() || check_simulate(self.board().id).is_err() {
            self.run_live(ctx, None);
        } else if let Err(why) = self.can_debug() {
            self.run_live(ctx, None);
            self.notice = format!("{why}. This run ignores the breakpoints.");
        } else {
            self.run_live(ctx, Some(Launch { breakpoints, first: None }));
        }
    }

    /// Run with the debugger. A first step stops at the first line of setup().
    pub fn ask_debug(&mut self, ctx: &eframe::egui::Context, first: Option<Command>) {
        match self.can_debug() {
            Ok(()) => {
                let breakpoints = self.debugger.wanted(&self.project);
                self.run_live(ctx, Some(Launch { breakpoints, first }));
            }
            Err(why) => self.notice = format!("{why}."),
        }
    }

    pub fn toggle_breakpoint(&mut self, file: &str, line: usize) {
        let position = (file.to_owned(), line as u32);
        if !self.debugger.breakpoints.remove(&position) {
            self.debugger.breakpoints.insert(position);
            if let Err(why) = self.can_debug() {
                self.notice = format!("{why}.");
            } else if self.monitor.sample.ready && !self.monitor.debugging() {
                self.notice = "The next run stops at this breakpoint".into();
            }
        }
        self.send_breakpoints();
    }

    fn send_breakpoints(&mut self) {
        self.monitor.set_breakpoints(self.debugger.wanted(&self.project));
    }

    /// Toggle the breakpoint that was clicked in the editor.
    pub fn click_breakpoint(&mut self, file: Option<&str>) {
        if let (Some(line), Some(file)) = (self.editor.toggled.take(), file) {
            self.toggle_breakpoint(file, line);
        }
    }

    /// Toggle the breakpoint at the cursor.
    pub fn toggle_breakpoint_here(&mut self) {
        if !self.wiring
            && let Some(file) = file(&self.project, &self.active)
        {
            self.toggle_breakpoint(&file, self.editor.line + 1);
        }
    }

    pub fn step(&mut self, step: Command) {
        if self.debugger.is_stopped() {
            self.debugger.stepping = true;
            self.monitor.debug(step);
        }
    }

    /// Show what a debugged run says. Without one, nothing is stopped.
    pub fn debug_changed(&mut self, state: Option<Arc<State>>) {
        let Some(state) = state else {
            if self.debugger.state.version != 0 {
                let breakpoints = std::mem::take(&mut self.debugger.breakpoints);
                self.debugger = Debugger { breakpoints, ..Default::default() };
            }
            return;
        };
        if Arc::ptr_eq(&state, &self.debugger.state) {
            return;
        }
        let before = std::mem::replace(&mut self.debugger.state, state.clone());
        // Show a breakpoint where it really stops.
        let mut changed = false;
        for (position, line) in &state.breakpoints {
            if let Some(line) = line.filter(|line| *line != position.1)
                && self.debugger.breakpoints.remove(position)
            {
                changed |= self.debugger.breakpoints.insert((position.0.clone(), line));
            }
        }
        if changed {
            self.send_breakpoints();
        }
        let Some(stop) = &state.stop else { return };
        if before.stop.as_ref() == Some(stop) {
            return;
        }
        let mut values = BTreeMap::new();
        flatten("", &state.globals, &mut values);
        // Recursive calls share the names of their variables, so only look at the inner one.
        for frame in stop.frames.iter().rev() {
            flatten(&frame.function, &frame.variables, &mut values);
        }
        let old = std::mem::replace(&mut self.debugger.values, values);
        self.debugger.changed = self
            .debugger
            .values
            .iter()
            .filter(|(name, value)| old.get(*name).is_some_and(|old| old != *value))
            .map(|(name, _)| name.clone())
            .collect();
        let shown = stop.frames.iter().position(|f| f.position.is_some()).unwrap_or_default();
        let stepping = std::mem::take(&mut self.debugger.stepping);
        if match stop.reason {
            Reason::Breakpoint | Reason::Step => !stepping,
            Reason::Pause => false,
            Reason::Crash(_) => true,
        } {
            self.wiring = false;
            self.panes.debugger();
        }
        self.show_frame(shown);
    }

    /// Select a function on the stack and show its line, in the editor that is open.
    fn show_frame(&mut self, index: usize) {
        self.debugger.frame = index;
        let position = self.debugger.frames().get(index).and_then(|f| f.position.clone());
        if let Some((file, line)) = position {
            self.show_line(&file, line);
        }
    }

    fn show_line(&mut self, file: &str, line: u32) {
        if let Some(tab) = tab_of(&self.project, file) {
            self.active = tab;
            self.editor.reveal(line as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_breakpoint_stays_with_its_code() {
        let old = "a\n  µb\n\nc();\nd";
        for (line, new, expected) in [
            // Text above, on the same line, and below.
            (2, "x\na\n  µb\n\nc();\nd", Some(3)),
            (2, "a\n  yµb\n\nc();\nd", Some(2)),
            (2, "a\n  µb // y\n\nc();\nd", Some(2)),
            (2, "a\n  µb\n\n\nc();\nd", Some(2)),
            // Enter before and behind the text of the line.
            (2, "a\n\n  µb\n\nc();\nd", Some(3)),
            (2, "a\n  µb\n  \n\nc();\nd", Some(2)),
            // An empty line that gets text, and one that moves.
            (3, "a\n  µb\nx\nc();\nd", Some(3)),
            (3, "x\n\na\n  µb\n\nc();\nd", Some(5)),
            // The line, a part of it or everything above goes away.
            (4, "a\n  µb\n\nd", None),
            (4, "a\n  µb\n\nc\nd", Some(4)),
            (4, "a\n  µb\n\n\nd", Some(4)),
            (4, "a\n  µb\n\nother();\nd", Some(4)),
            (4, "c();\nd", Some(1)),
            (5, "a\n  µb\n\nc();\nd\ne", Some(5)),
            (5, "", Some(1)),
            (9, "x\na\n  µb\n\nc();\nd", Some(10)),
        ] {
            assert_eq!(moved(line, old, new), expected, "line {line} in {new:?}");
        }
        assert_eq!(moved(2, "a\r\n\r\nb", "a\r\nx\r\n\r\nb"), Some(3));
        assert_eq!(moved(1, "", "a"), Some(1));
    }
}
