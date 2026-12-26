//! What the status bar offers to undo while it still says that it happened.
use crate::{
    App, Result,
    libraries::{Files, Library},
    project::taken,
};

pub struct Undo {
    notice: String,
    what: What,
    tabs: Tabs,
}

enum What {
    /// A removed file with its text.
    File(String, String),
    /// A removed library, and whether its files were shown.
    Library(Library, bool),
    /// A library that got its own copy here, with the files as they were right after that.
    Copy(String, Files),
}

/// Closed tabs with their places, and the one that was shown.
#[derive(Default)]
struct Tabs {
    closed: Vec<(usize, String)>,
    active: Option<String>,
}

impl App {
    fn close_tabs(&mut self, gone: impl Fn(&str) -> bool) -> Tabs {
        let tabs = self.panes.tabs.iter().cloned().enumerate();
        let closed = tabs.filter(|(_, tab)| gone(tab)).collect();
        self.panes.tabs.retain(|tab| !gone(tab));
        self.panes.clear_selection();
        let active = gone(&self.active).then(|| std::mem::replace(&mut self.active, self.project.main()));
        Tabs { closed, active }
    }

    fn offer_undo(&mut self, notice: String, what: What, tabs: Tabs) {
        self.editor.notice.clear();
        self.notice.clone_from(&notice);
        self.undo = Some(Undo { notice, what, tabs });
    }

    pub fn can_undo(&self) -> bool {
        self.editor.notice.is_empty() && self.undo.as_ref().is_some_and(|undo| undo.notice == self.notice)
    }

    pub fn remove_file(&mut self, name: &str) {
        if !self.project.is_free(name) {
            return;
        }
        let Some(text) = self.project.files.remove(name) else { return };
        self.clear_cut(name);
        let tabs = self.close_tabs(|tab| tab == name);
        self.edited_here();
        self.offer_undo(format!("Removed {name}."), What::File(name.into(), text), tabs);
    }

    pub fn remove_library(&mut self, dir: &str) {
        let Some(at) = self.project.libraries.iter().position(|l| l.dir == dir) else { return };
        let library = self.project.libraries.remove(at);
        let tabs = self.close_tabs(|tab| crate::libraries::is_tab_of(tab, dir));
        let expanded = self.libraries.expanded.remove(dir);
        self.edited();
        self.offer_undo(format!("Removed {}.", library.name), What::Library(library, expanded), tabs);
    }

    /// Says that a library was just made editable here.
    pub fn library_copied(&mut self, dir: &str) {
        let Some(library) = self.project.library(dir) else { return };
        let Some(files) = library.edited.clone() else { return };
        let notice = format!("This project now has its own copy of {}.", library.name);
        self.offer_undo(notice, What::Copy(dir.into(), files), Tabs::default());
    }

    pub fn undo(&mut self) {
        let Some(undo) = self.undo.take() else { return };
        if let What::Copy(dir, files) = &undo.what {
            let unchanged = self.project.library(dir).is_some_and(|l| l.edited.as_ref() == Some(files));
            if unchanged {
                self.revert_library(dir);
            } else {
                // There is more to lose than what the message was about.
                self.ask_revert(dir);
                self.undo = Some(undo);
            }
            return;
        }
        match self.bring_back(undo.what) {
            Ok(name) => self.notice = format!("Restored {name}."),
            Err(e) => {
                self.notice = e.to_string();
                return;
            }
        }
        for (at, tab) in undo.tabs.closed {
            self.panes.tabs.insert(at.min(self.panes.tabs.len()), tab);
        }
        self.panes.clear_selection();
        if let Some(active) = undo.tabs.active {
            self.active = active;
        }
    }

    fn bring_back(&mut self, what: What) -> Result<String> {
        match what {
            What::File(name, text) => {
                self.project = self.project.with_copy(&name, &text)?;
                self.edited_here();
                Ok(name)
            }
            What::Library(library, expanded) => {
                let libraries = &mut self.project.libraries;
                let place = libraries.binary_search_by(|l| l.dir.cmp(&library.dir));
                let Err(at) = place else { return Err(taken(&library.name)) };
                let (name, dir) = (library.name.clone(), library.dir.clone());
                libraries.insert(at, library);
                if expanded {
                    self.libraries.expanded.insert(dir);
                }
                self.edited();
                Ok(name)
            }
            What::Copy(name, _) => Ok(name),
        }
    }
}
