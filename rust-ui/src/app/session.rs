//! What goes on around typing: changes that other programs make to a saved project, the project that was
//! open last, and trust that lasts while only the user and their assistants edit.
use super::dialogs::{Dialog, Then};
use crate::{
    App, Result,
    editor::text::{Caret, Carets},
    project::{Project, store},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

/// The project that was open last, and where the user was in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    project: String,
    /// External sketchbook folder when the project lives outside the default sketchbook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<PathBuf>,
    /// Mark of the saved files. A draft only continues a project that is still the same.
    saved: String,
    /// Open files with the start and the end of what is selected.
    tabs: Vec<(String, usize, usize)>,
    active: String,
    /// The tab that the next file replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passing: Option<String>,
    wiring: bool,
}

/// A project as it was before the edits of the user and their assistants, up to a revision of `App::libraries`.
pub struct Vouch {
    base: Project,
    revision: u64,
}

impl Vouch {
    pub fn new(base: Project, revision: u64) -> Self {
        Self { base, revision }
    }
}

/// Both sides changed the same parts since the project was opened or saved.
pub struct Clash {
    pub disk: Project,
    pub names: Vec<String>,
    /// Save once the user decided, and go on with this.
    pub save: Option<Then>,
    stamp: u64,
}

/// What two sides made of a project since `base`. Where both changed the same part differently, the
/// result has the one from `disk` or `mine`, and its name is returned.
fn merge(base: &Project, mine: &Project, disk: &Project, take_disk: bool) -> (Project, Vec<String>) {
    let mut names = Vec::new();
    let mut choose = |name: &str, unchanged: bool, same: bool, theirs: bool| {
        if unchanged || same {
            return false;
        }
        if !theirs {
            names.push(name.to_owned());
        }
        theirs || take_disk
    };
    let mut next = mine.clone();
    let files: BTreeSet<_> = [base, mine, disk].iter().flat_map(|p| p.files.keys()).collect();
    for name in files {
        let [old, here, there] = [base, mine, disk].map(|p| p.files.get(name));
        if choose(name, old == there, here == there, old == here) {
            match there {
                Some(text) => next.files.insert(name.clone(), text.clone()),
                None => next.files.remove(name),
            };
        }
    }
    if choose("Wiring", base.graph == disk.graph, mine.graph == disk.graph, base.graph == mine.graph) {
        next.graph.clone_from(&disk.graph);
    }
    if choose("The board", base.board == disk.board, mine.board == disk.board, base.board == mine.board) {
        next.board = disk.board;
    }
    let libraries: BTreeSet<_> = [base, mine, disk].iter().flat_map(|p| &p.libraries).map(|l| &l.dir).collect();
    for dir in libraries {
        let [old, here, there] = [base, mine, disk].map(|p| p.library(dir));
        if choose(&format!("libraries/{dir}"), old == there, here == there, old == here) {
            next.libraries.retain(|l| l.dir != *dir);
            next.libraries.extend(there.cloned());
        }
    }
    next.libraries.sort_by(|a, b| a.dir.cmp(&b.dir));
    (next, names)
}

/// Names of what differs between two versions of a project.
fn changed(old: &Project, new: &Project) -> Vec<String> {
    let names: BTreeSet<_> = old.files.keys().chain(new.files.keys()).collect();
    let mut out: Vec<_> = names.into_iter().filter(|n| old.files.get(*n) != new.files.get(*n)).cloned().collect();
    if old.graph != new.graph {
        out.push("the wiring".into());
    }
    if old.libraries != new.libraries {
        out.push("libraries".into());
    }
    if old.board != new.board {
        out.push("the board".into());
    }
    out
}

/// A list for a sentence that stays short.
pub fn list(names: &[String]) -> String {
    match names {
        [all @ .., last] if (1..=3).contains(&all.len()) => format!("{} and {last}", all.join(", ")),
        [first, second, third, rest @ ..] if !rest.is_empty() => {
            format!("{first}, {second}, {third} and {} more", rest.len())
        }
        names => names.join(", "),
    }
}

impl App {
    /// An edit that the user or an assistant made here. The trust that the project had before it stays.
    pub(crate) fn edited_here(&mut self) {
        self.with_trust(App::edited);
    }
    /// Does something that keeps the trust in the project.
    pub(crate) fn with_trust<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> T {
        let unbroken = self.vouch.revision == self.libraries.revision;
        let own = self.own;
        let result = edit(self);
        if unbroken {
            self.vouch.revision = self.libraries.revision;
            self.own = own;
        }
        result
    }
    /// From here on, only edits from elsewhere need another look.
    pub(crate) fn vouch(&mut self) {
        self.vouch = Vouch::new(self.project.clone(), self.libraries.revision);
    }
    /// Whether this project's libraries or compiler-flag headers have warnings that have not been explicitly trusted.
    fn unreviewed_warnings(&self) -> bool {
        let rev = self.libraries.revision;
        let has_lib_warnings = match self.libraries.warnings_cache.get() {
            Some((cached, value)) if cached == rev => value,
            _ => {
                let value = self.project.has_library_warnings();
                self.libraries.warnings_cache.set(Some((rev, value)));
                value
            }
        };
        let has_flag_warnings = self.project.has_build_flag_warnings(self.board());
        if !has_lib_warnings && !has_flag_warnings {
            return false;
        }
        let reviewed = self.book.trusted(&self.project)
            || self.vouch.revision == self.libraries.revision
                && self.book.trusted(&self.vouch.base)
                && self.vouch.base.libraries == self.project.libraries
                && (!has_flag_warnings || self.vouch.base.files == self.project.files);
        !reviewed
    }
    /// Whether the user explicitly trusted this project (or its base before edits inside SiFlux).
    pub(crate) fn trusted_record(&self) -> bool {
        !self.unreviewed_warnings()
            && (self.book.trusted(&self.project)
                || self.vouch.revision == self.libraries.revision && self.book.trusted(&self.vouch.base))
    }
    /// Whether this project is trusted for builds and simulations: created in SiFlux or trusted by the user,
    /// with only edits and libraries added inside SiFlux since, and no unreviewed library include warnings.
    pub(crate) fn trusts(&self) -> bool {
        !self.unreviewed_warnings() && (self.made_here() || self.trusted_record())
    }
    /// Whether something in this project is from elsewhere and the user never said that they trust it.
    pub(crate) fn foreign(&self) -> bool {
        !self.trusts()
    }
    /// Whether this project was made here since SiFlux started, and nothing in it is from elsewhere.
    pub(crate) fn made_here(&self) -> bool {
        self.own && self.vouch.revision == self.libraries.revision
    }
    /// Remember trust for the project as it is now, if the user gave it.
    pub(crate) fn keep_trust(&mut self) {
        if self.trusts() {
            let result = self.book.trust(&self.project);
            self.report(result);
            self.vouch();
        }
    }

    /// Take over what other programs changed in the folder of a saved project. Returns what the user has to
    /// decide first, if anything.
    pub(crate) fn follow_disk(&mut self) -> Result<Option<Clash>> {
        if !self.saved {
            return Ok(None);
        }
        let read = |e| format!("{} cannot be read any more. Save a copy. {e}", self.project.name);
        let stamp = self.project_book().stamp(&self.project.name).map_err(read)?;
        if self.disk == Some(stamp) {
            return Ok(None);
        }
        let mut disk = self.project_book().open(&self.project.name).map_err(read)?;
        if self.sketch_book.is_some() {
            let _ = self.book.hydrate(&mut disk);
        }
        let (next, names) = self.merged(&disk, false);
        if !names.is_empty() {
            return Ok(Some(Clash { disk, names, save: None, stamp }));
        }
        self.take_disk(disk, next, stamp)?;
        Ok(None)
    }
    /// A folder that does not say its board leaves the one that the project has.
    fn merged(&self, disk: &Project, take_disk: bool) -> (Project, Vec<String>) {
        let board = self.clean.board.or(self.assumed_board);
        let known = |p: &Project| Project { board: p.board.or(board), ..p.clone() };
        merge(&known(&self.clean), &self.project, &known(disk), take_disk)
    }
    fn take_disk(&mut self, disk: Project, next: Project, stamp: u64) -> Result<()> {
        next.check()?;
        let names = changed(&self.project, &next);
        if next.graph != self.project.graph {
            let (tabs, active, wiring) = (self.panes.tabs.clone(), self.active.clone(), self.wiring);
            let (passing, folded) = (self.panes.passing.clone(), self.panes.folded.clone());
            self.install(next)?;
            (self.panes.tabs, self.active) = (tabs, active);
            (self.panes.passing, self.panes.folded) = (passing, folded);
            self.wiring = wiring && self.project.graph.is_some();
        } else if next != self.project {
            self.debugger.project_changed(&self.project, &next);
            self.project = next;
            self.undo_review = None;
            self.edited();
        }
        self.panes.clear_selection();
        self.panes.tabs.retain(|tab| self.project.has_text(tab));
        if !self.active.is_empty() && !self.project.has_text(&self.active) {
            self.active = self.project.main();
        }
        self.assumed_board = self.clean.board.or(self.assumed_board);
        self.clean = disk;
        self.disk = Some(stamp);
        if !names.is_empty() {
            self.notice = format!("Reloaded {}, changed outside SiFlux", list(&names));
        }
        Ok(())
    }
    /// Look for changes from other programs. Says whether the project can be saved now.
    pub(crate) fn look_at_disk(&mut self, save: Option<Then>) -> bool {
        match self.follow_disk() {
            Ok(None) => return true,
            Ok(Some(clash)) => {
                self.notice = "Ready".into();
                self.dialog = Some(Dialog::Clash(Box::new(Clash { save, ..clash })));
            }
            Err(e) => self.notice = e.to_string(),
        }
        false
    }
    pub(crate) fn settle(&mut self, clash: &Clash, take_disk: bool) -> Result<()> {
        let (next, _) = self.merged(&clash.disk, take_disk);
        self.take_disk(clash.disk.clone(), next, clash.stamp)?;
        if clash.save.is_some() && self.dirty() { self.save(None) } else { Ok(()) }
    }

    /// Remember where the user is. A project without a folder leaves nothing to open again.
    pub(crate) fn save_session(&mut self) -> Result<()> {
        if !self.saved {
            return self.book.save_session(None);
        }
        let tabs = self.panes.tabs.iter().map(|tab| {
            let selected = self.editor.selection(tab);
            (tab.clone(), selected.start, selected.end)
        });
        self.book.save_session(Some(&Session {
            project: self.project.name.clone(),
            folder: self.sketch_book.as_ref().and_then(|book| book.location().ok()),
            saved: store::mark(&self.clean)?,
            tabs: tabs.collect(),
            active: self.active.clone(),
            passing: self.panes.passing.clone(),
            wiring: self.wiring,
        }))
    }
    /// Open the last project again, with what the user had not saved.
    pub(super) fn resume(&mut self, session: Option<Session>, draft: Option<Project>) -> Result<()> {
        let open_from = |folder: Option<&PathBuf>, name: &str| -> Result<(Option<store::Book>, Project)> {
            match folder {
                Some(path) => {
                    let ext = store::Book::existing(path)?;
                    let mut project = ext.open(name)?;
                    let _ = self.book.hydrate(&mut project);
                    Ok((Some(ext), project))
                }
                None => Ok((None, self.book.open(name)?)),
            }
        };
        let Some(draft) = draft else {
            let Some(session) = session else { return Ok(()) };
            let (ext, project) = open_from(session.folder.as_ref(), &session.project)
                .map_err(|e| format!("Could not open {} again. {e}", session.project))?;
            self.replace_in(project, true, ext)?;
            self.go_back(session);
            return self.save_session();
        };
        let session = session.filter(|session| session.project == draft.name);
        let saved = session.and_then(|session| {
            let (ext, disk) = open_from(session.folder.as_ref(), &session.project).ok()?;
            (store::mark(&disk).ok()? == session.saved).then_some((session, ext, disk))
        });
        let chats = match saved {
            Some((session, ext, disk)) => {
                let target = ext.as_ref().unwrap_or(&self.book);
                let lock = target.lock_sketch(&draft.name).ok();
                self.disk = target.stamp(&draft.name).ok();
                self.sketch_book = ext.filter(|b| !b.same(&self.book));
                self.sketch_lock = lock;
                self.install(draft)?;
                self.clean = disk;
                self.saved = true;
                self.go_back(session);
                self.chats.project_opened(&self.project, true);
                Ok(())
            }
            None => {
                self.install(draft)?;
                self.first_panel();
                self.clean.files.clear();
                self.chats.draft_recovered(&self.book, &self.project)
            }
        };
        self.draft_due = None;
        chats.map_err(|e| format!("Earlier chats unavailable. {e}").into())
    }
    fn go_back(&mut self, session: Session) {
        let mut tabs = Vec::new();
        for (tab, start, end) in session.tabs {
            let Some(text) = self.project.text(&tab) else { continue };
            let place =
                |at: usize| (0..=at.min(text.len())).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
            let range = place(start)..place(end);
            self.editor.page(&tab, text).select(Carets::one(Caret::new(range.start, range.end)));
            if tab == session.active {
                self.editor.select(range, false);
                self.active.clone_from(&tab);
            }
            if !tabs.contains(&tab) {
                tabs.push(tab);
            }
        }
        if !tabs.is_empty() {
            self.panes.passing = session.passing.filter(|tab| tabs.contains(tab));
            self.panes.tabs = tabs;
        }
        self.wiring = session.wiring && self.project.graph.is_some();
        self.first_panel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> Project {
        let mut project = Project::new("Sketch");
        project.files.extend(files.iter().map(|(name, text)| ((*name).into(), (*text).into())));
        project
    }

    #[test]
    fn changes_on_both_sides_come_together() {
        let base = project(&[("a.h", "a"), ("b.h", "b"), ("c.h", "c"), ("d.h", "d")]);
        let mut mine = project(&[("a.h", "mine"), ("b.h", "b"), ("c.h", "same"), ("new.h", "n")]);
        let disk = project(&[("a.h", "a"), ("b.h", "disk"), ("c.h", "same"), ("d.h", "d"), ("other.h", "o")]);
        let (next, names) = merge(&base, &mine, &disk, false);
        assert_eq!(names, [""; 0]);
        let expected = [("a.h", "mine"), ("b.h", "disk"), ("c.h", "same"), ("new.h", "n"), ("other.h", "o")];
        assert_eq!(next, project(&expected));
        // The same part on both sides, once changed and once removed.
        mine.files.insert("b.h".into(), "mine".into());
        let mut disk = disk;
        disk.files.insert("d.h".into(), "disk".into());
        disk.graph = Some(serde_json::json!({"version": 2}));
        for (take_disk, b, d) in [(false, "mine", None), (true, "disk", Some("disk"))] {
            let (next, names) = merge(&base, &mine, &disk, take_disk);
            assert_eq!(names, ["b.h", "d.h"]);
            assert_eq!((next.files["b.h"].as_str(), next.files.get("d.h").map(String::as_str)), (b, d));
            assert_eq!(next.graph, disk.graph);
        }
    }
}
