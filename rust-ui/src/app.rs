//! The application state and its update loop.
pub mod code;
pub mod config;
pub mod dialogs;
pub mod language;
pub mod pinch;
pub mod pins;
pub mod preferences;
pub mod preview;
pub mod session;
pub mod undo;

use crate::{
    Result,
    assistant::{Agent, bridge::Bridge, chats},
    canvas::{self, Canvas},
    debugger::{Debugger, Launch},
    device::{ports, serial, upload},
    editor::Editor,
    libraries::{self, catalog},
    project::{
        After, Edit, Project, Snapshot,
        store::{self, Book},
    },
    run::{CIRCUIT, Monitor, PLOTTER},
    setup, shell,
};
use dialogs::{Dialog, Switch, Then};
use eframe::egui::*;
use embedded_lab::desktop::{Board, Family, debug::Command as Step};
use std::time::{Duration, Instant};

// Prefer the path the app was launched from. /proc/self/exe can point at a
// deleted inode after cargo replaces the binary, but argv[0] resolves the
// newer build.
pub fn launch_path() -> Option<std::path::PathBuf> {
    if let Some(appimage) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        let path = std::path::PathBuf::from(appimage);
        if path.is_file() {
            return Some(path);
        }
    }
    let argument = std::env::args_os().next()?;
    let name = std::path::Path::new(&argument);
    let path = if name.is_absolute() { name.to_owned() } else { std::env::current_dir().ok()?.join(name) };
    if path.is_file() {
        return Some(path);
    }
    if name.components().count() == 1
        && let Some(paths) = std::env::var_os("PATH")
        && let Some(found) = std::env::split_paths(&paths).map(|dir| dir.join(name)).find(|path| path.is_file())
    {
        return Some(found);
    }
    std::env::current_exe().ok()
}

/// Replaces this process. Returns only if that fails.
fn relaunch(sketch_lock: &mut Option<store::SketchLock>) -> std::io::Error {
    let Some(path) = launch_path() else {
        return std::io::Error::new(std::io::ErrorKind::NotFound, "Cannot locate the SiFlux executable");
    };
    let mut next = std::process::Command::new(path);
    next.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        let _ = sketch_lock;
        std::os::unix::process::CommandExt::exec(&mut next)
    }
    #[cfg(windows)]
    {
        // Windows starts a second process, which may reopen the same sketch.
        *sketch_lock = None;
        match next.spawn() {
            Ok(_) => std::process::exit(0),
            Err(e) => e,
        }
    }
}

pub enum FileClipboard {
    Cut(String),
    Copy(String, String),
}

pub struct App {
    pub panes: shell::Panes,
    pub agent: Agent,
    pub chats: chats::Pane,
    pub book: Book,
    /// External sketchbook folder when the open project lives outside [`Self::book`].
    pub sketch_book: Option<Book>,
    /// Per-sketch lock held while a saved project is open.
    pub(crate) sketch_lock: Option<store::SketchLock>,
    pub project: Project,
    // Saved projects use the clean copy for both conflict checks and dirty state.
    pub saved: bool,
    /// It began as a new project or example in SiFlux, not as files from elsewhere.
    pub own: bool,
    pub clean: Project,
    /// Stamp of the project folder when it was the same as `clean`.
    pub disk: Option<u64>,
    /// Look for changes from other programs.
    pub disk_due: bool,
    pub vouch: session::Vouch,
    pub file_clipboard: Option<FileClipboard>,
    pub editor: Editor,
    pub language: language::Link,
    pub(crate) links: pins::PinLinks,
    pub trail: code::Trail,
    pub debugger: Debugger,
    pub active: String,
    /// The one that was picked last, for new sketches and for folders that do not say theirs.
    pub sketch_board: Board,
    /// What the open project got because its folder does not say.
    assumed_board: Option<Board>,
    pub wiring: bool,
    pub canvas: Canvas,
    pub sound: canvas::Buzzer,
    pub monitor: Monitor,
    pub export: Option<std::thread::JoinHandle<String>>,
    /// Whether the file manager opened.
    pub showing: Option<std::thread::JoinHandle<bool>>,
    pub dialog: Option<Dialog>,
    shortcuts_read: bool,
    keys_down: Vec<crate::shortcuts::Down>,
    pub(crate) pinch: Option<pinch::Pinch>,
    /// AI was turned off in Preferences, which are still open.
    chat_ends: bool,
    pub recovery: Option<upload::Recovery>,
    pub selected_port: Option<embedded_lab::desktop::ports::Port>,
    /// Toolbar destination: the USB board on `selected_port` instead of the simulator.
    pub on_board: bool,
    pub port_popover: Option<ports::Watch>,
    pub upload: Option<upload::InlineUpload>,
    pub serial_connect: Option<serial::QuickConnect>,
    pub notice: String,
    pub draft_due: Option<Instant>,
    pub closing: bool,
    pub dev: bool,
    pub ai_disabled: bool,
    pub save_chats: bool,
    pub confirm_hardware: bool,
    pub restart: bool,
    /// The project before and after the last change by an assistant, and whether the first was [foreign](App::foreign).
    pub undo_review: Option<(Project, Project, bool)>,
    pub undo: Option<undo::Undo>,
    pub palette: Option<shell::palette::Palette>,
    pub last_wiring: Option<Box<canvas::Review>>,
    pub bridge: Bridge,
    pub libraries: libraries::Pane,
    pub catalog: catalog::Pane,
    pub updater: crate::update::Manager,
}

impl App {
    #[cfg(test)]
    pub fn new(book: Result<Book>) -> Result<Self> {
        Self::new_with_launch(book, None)
    }
    pub fn new_with_launch(book: Result<Book>, launch: Option<std::path::PathBuf>) -> Result<Self> {
        let book = book?;
        let project = Project { board: Some(Board::default()), ..Project::new("Sketch") };
        let mut app = Self {
            panes: Default::default(),
            agent: Default::default(),
            chats: Default::default(),
            book,
            sketch_book: None,
            sketch_lock: None,
            active: project.main(),
            saved: false,
            own: true,
            clean: project.clone(),
            disk: None,
            disk_due: false,
            vouch: session::Vouch::new(project.clone(), 0),
            project,
            file_clipboard: None,
            editor: Editor::default(),
            language: Default::default(),
            links: Default::default(),
            trail: Default::default(),
            debugger: Debugger::default(),
            sketch_board: Board::default(),
            assumed_board: None,
            wiring: false,
            canvas: Canvas::default(),
            sound: canvas::Buzzer::default(),
            monitor: Monitor::initial(false),
            export: None,
            showing: None,
            dialog: None,
            shortcuts_read: false,
            keys_down: Vec::new(),
            pinch: None,
            chat_ends: false,
            recovery: None,
            selected_port: None,
            on_board: false,
            port_popover: None,
            upload: None,
            serial_connect: None,
            notice: "Ready".into(),
            draft_due: None,
            closing: false,
            dev: false,
            ai_disabled: false,
            save_chats: true,
            confirm_hardware: false,
            restart: false,

            undo_review: None,
            undo: None,
            palette: None,
            last_wiring: None,
            bridge: Default::default(),
            libraries: Default::default(),
            catalog: Default::default(),
            updater: Default::default(),
        };
        // Preferences and projects can name one of these.
        setup::load_added_boards();
        if let Err(e) = app.restore_preferences() {
            app.ai_disabled = true;
            app.notice = format!("Preferences unavailable, AI disabled. {e}");
            eprintln!("{}", app.notice);
        }
        if app.ai_disabled {
            app.project.files.remove("AGENTS.md");
            app.clean = app.project.clone();
        }
        if let Some(target) = launch {
            match store::detect_folder(&target) {
                Ok(store::FolderKind::Sketch { book: ext, name }) => match ext.open(&name) {
                    Ok(mut project) => {
                        let _ = app.book.hydrate(&mut project);
                        if let Err(e) = app.replace_in(project, true, Some(ext)) {
                            app.notice = format!("Could not open {name}. {e}");
                        }
                    }
                    Err(e) => app.notice = format!("Could not open {name}. {e}"),
                },
                Ok(store::FolderKind::Book(_)) => {}
                Err(e) => app.notice = format!("Could not open {}: {e}", target.display()),
            }
            return Ok(app);
        }
        let (draft, lost) = match app.book.draft() {
            Ok(draft) => (draft, None),
            Err(e) => {
                let name = app.book.set_draft_aside()?;
                let lost = format!(
                    "Your unsaved work did not open. SiFlux kept it in the sketchbook folder as {name}. {e}"
                );
                eprintln!("{lost}");
                (None, Some(lost))
            }
        };
        let session = app.book.session().unwrap_or_else(|e| {
            eprintln!("The last project is unknown. {e}");
            None
        });
        if let Err(e) = app.resume(session, draft) {
            app.notice = e.to_string();
        }
        if let Some(lost) = lost {
            app.notice = lost;
        }
        Ok(app)
    }
    pub fn open_updates(&mut self, ctx: &Context, check: bool) {
        self.updater.ensure_install_kind();
        self.dialog = Some(Dialog::Update);
        if check && !self.updater.busy() && !self.updater.ready_to_restart() {
            self.updater.start_check(ctx, true);
        }
    }
    pub fn restart(&mut self) {
        if self.upload_busy() {
            self.notice = "Stop the active upload before restarting.".into();
            return;
        }
        if !self.finish_fields() {
            return;
        }
        self.agent.keys.finish(&self.book);
        let saved =
            self.book.recoverable(self.dirty().then_some(&self.project)).and_then(|()| self.save_preferences());
        let saved = saved.and_then(|()| self.save_session());
        if let Err(e) = saved {
            self.notice = format!("Could not restart. {e}");
            eprintln!("Could not restart SiFlux. {e}");
            return;
        }
        // Release child tools and the MCP bridge endpoint before replacing or spawning the next process.
        self.language.stop();
        self.bridge.stop();
        let e = relaunch(&mut self.sketch_lock);
        if self.saved && self.sketch_lock.is_none() {
            self.sketch_lock = self.project_book().lock_sketch(&self.project.name).ok();
        }
        self.notice = format!("Could not restart. {e}");
        eprintln!("Could not restart SiFlux. {e}");
    }
    pub fn reset_monitor(&mut self, wiring: bool) {
        let mut monitor = Monitor::initial(wiring);
        monitor.show = self.monitor.show;
        monitor.tab = if matches!(self.monitor.tab, 2 | CIRCUIT | PLOTTER) { self.monitor.tab } else { 0 };
        monitor.baud = self.monitor.baud;
        self.monitor = monitor;
    }
    pub fn edited(&mut self) {
        self.own = false;
        self.libraries.revision += 1;
        self.draft_due = Some(Instant::now() + Duration::from_millis(700));
    }
    pub fn update_draft(&mut self, ctx: &Context) {
        if std::mem::take(&mut self.canvas.changed) {
            self.edited_here();
        }
        let Some(due) = self.draft_due else { return };
        let now = Instant::now();
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        self.draft_due = None;
        let result = self.book.recoverable(self.dirty().then_some(&self.project));
        let result = result.and_then(|()| self.save_session());
        self.report(result);
    }
    pub fn clear_cut(&mut self, name: &str) {
        if matches!(&self.file_clipboard, Some(FileClipboard::Cut(old)) if old == name) {
            self.file_clipboard = None;
        }
    }
    pub fn dirty(&self) -> bool {
        self.project.board != self.clean.board.or(self.assumed_board) || !self.project.same_work(&self.clean)
    }
    /// The board to build for, with its settings.
    pub fn board(&self) -> Board {
        self.project.target().unwrap_or(self.sketch_board)
    }
    /// The board is not a part of the edit, so another one does not stand in the way.
    pub(crate) fn can_undo_edit(&self) -> bool {
        self.undo_review.as_ref().is_some_and(|(_, after, _)| after.same_work(&self.project))
    }
    pub(crate) fn undo_edit(&mut self) {
        if let Some((old, _, foreign)) = self.undo_review.take() {
            let result = self.take_over(Project { board: self.project.board, ..old }, false);
            self.report(result);
            if foreign {
                self.edited();
            }
        }
    }
    /// Applies what an assistant changed. The user can keep or undo it afterwards.
    pub(crate) fn accept(&mut self, next: Project, edit: &Edit) -> Result<()> {
        let (old, foreign) = (self.project.clone(), self.foreign());
        let wiring = match (&old.graph, &next.graph) {
            (Some(before), Some(after)) if before != after => {
                Some(canvas::Review::new(&old, &next, edit.diff.clone())?)
            }
            _ => None,
        };
        self.take_over(next, true)?;
        self.review_edits(&old, foreign);
        if let Some(review) = wiring {
            self.last_wiring = Some(Box::new(review));
        }
        self.undo_review = Some((old, self.project.clone(), foreign));
        Ok(())
    }
    /// Continues with another version of this project, from an assistant. Tabs, view, the steps to undo
    /// and the trust of the user stay.
    fn take_over(&mut self, next: Project, mark: bool) -> Result<()> {
        match (&self.project.graph, &next.graph) {
            (Some(now), Some(new)) if now != new => {
                let mut graph = now.clone();
                self.canvas.take_over(&mut graph, new, mark)?;
                self.last_wiring = None;
            }
            (now, new) if now != new => return self.with_trust(|app| app.install(next)),
            _ => {}
        }
        self.debugger.project_changed(&self.project, &next);
        let removed: Vec<String> =
            self.project.files.keys().filter(|name| !next.files.contains_key(*name)).cloned().collect();
        for name in &removed {
            self.editor.remove(name);
            self.clear_cut(name);
        }
        if !removed.is_empty() {
            self.panes.tabs.retain(|tab| !removed.contains(tab));
            if self.panes.passing.as_deref().is_some_and(|tab| removed.iter().any(|r| r == tab)) {
                self.panes.passing = None;
            }
            self.panes.clear_selection();
            if removed.iter().any(|r| r == &self.active) {
                self.active = next.main();
                if !self.panes.tabs.contains(&self.active) {
                    self.panes.tabs.push(self.active.clone());
                }
            }
        }
        self.project = next;
        self.edited_here();
        self.undo_review = None;
        self.undo = None;
        Ok(())
    }
    pub fn stale(&self) -> bool {
        self.monitor.source.as_ref().is_some_and(|(p, b)| !p.builds_like(&self.project) || *b != self.board())
    }
    pub fn report(&mut self, r: Result<()>) {
        if let Err(e) = r {
            self.notice = e.to_string();
        }
    }
    pub fn install(&mut self, mut p: Project) -> Result<()> {
        p.board = p.board.or_else(|| p.target()).or(Some(self.sketch_board));
        self.canvas.replace(p.check()?.map(Canvas::from_description).unwrap_or_default());
        self.file_clipboard = None;
        self.active = p.main();
        self.wiring = p.graph.is_some();
        if !self.wiring {
            self.sketch_board = p.board.unwrap_or(self.sketch_board);
        }
        self.panes.clear_selection();
        self.panes.tabs = vec![self.active.clone()];
        self.panes.passing = None;
        self.panes.folded.clear();
        if self.project.graph != p.graph {
            self.last_wiring = None;
        }
        self.debugger.project_changed(&self.project, &p);
        self.project = p;
        self.edited();
        self.undo_review = None;
        self.undo = None;
        Ok(())
    }
    /// Shows the side panel that fits a project that was just opened.
    fn first_panel(&mut self) {
        if self.project.graph.is_some() && (self.wiring || self.panes.layout.both) {
            self.panes.section = 0;
        } else if self.panes.section == 0 {
            self.panes.section = crate::shell::FILES;
        }
    }
    /// The sketchbook that owns the open project (external folder if opened in place, else default sketchbook).
    pub fn project_book(&self) -> &Book {
        self.sketch_book.as_ref().unwrap_or(&self.book)
    }
    pub(crate) fn same_folder(&self, folder: Option<&std::path::Path>) -> bool {
        match (folder, &self.sketch_book) {
            (None, None) => true,
            (Some(path), Some(ext)) => Book::existing(path).is_ok_and(|other| other.same(ext)),
            (Some(path), None) => Book::existing(path).is_ok_and(|other| other.same(&self.book)),
            (None, Some(_)) => false,
        }
    }
    #[cfg(test)]
    pub fn replace(&mut self, p: Project, saved: bool) -> Result<()> {
        self.replace_in(p, saved, None)
    }
    pub fn replace_in(&mut self, p: Project, saved: bool, external_book: Option<Book>) -> Result<()> {
        let external_book = external_book.filter(|b| !b.same(&self.book));
        let same_target = self.saved
            && saved
            && self.project.name == p.name
            && match (&external_book, &self.sketch_book) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same(b),
                _ => false,
            };
        let new_lock = if !saved {
            None
        } else if same_target && self.sketch_lock.is_some() {
            self.sketch_lock.take()
        } else {
            let target = external_book.as_ref().unwrap_or(&self.book);
            match target.lock_sketch(&p.name) {
                Ok(lock) => Some(lock),
                Err(e)
                    if e.downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
                {
                    None
                }
                Err(e) => return Err(e),
            }
        };
        self.editor.reset();
        self.canvas.forget_marks();
        self.trail = Default::default();
        let board = p.board;
        self.install(p)?;
        self.first_panel();
        self.bridge.approved.clear();
        self.bridge.runs.forget();
        // A download belongs to the project it was started in.
        self.catalog.cancel();
        self.last_wiring = None;
        self.debugger.clear();
        (self.saved, self.own) = (saved, false);
        self.sketch_book = if saved { external_book } else { None };
        self.sketch_lock = new_lock;
        self.clean = self.project.clone();
        if saved {
            self.clean.board = board;
        }
        self.assumed_board = self.project.board;
        self.disk = saved.then(|| self.project_book().stamp(&self.project.name).ok()).flatten();
        self.vouch();
        self.reset_monitor(self.wiring);
        self.panes.reset_draft();
        self.agent.reset();
        // What the user allowed was about the project before.
        self.agent.uploads = Default::default();
        self.chats.project_opened(&self.project, saved);
        self.draft_due = None;
        self.notice = "Ready".into();
        self.save_session()?;
        self.book.recoverable(None)
    }
    pub fn new_project(&mut self, kind: &str) {
        let mut project = Project::new_for(kind, Some(self.board().id));
        project.board = Some(self.board());
        if matches!(kind, "Analog" | "Matrix" | "OLED" | "LCD")
            && let Some(board) = embedded_lab::desktop::wiring_kind(self.board().id)
            && self.board().family() == Family::Avr
            && let Some(graph) = &mut project.graph
        {
            let low = embedded_lab::desktop::low_voltage(&board);
            // These need 5 V, so their examples stay on an Uno.
            let stays = low && matches!(kind, "Matrix" | "LCD");
            if !stays {
                graph["parts"]["uno"] = board.as_str().into();
            }
            let supply = (low && !stays).then_some(("5V", "3V3"));
            let bus = embedded_lab::desktop::i2c_pins(&board);
            let bus = bus.filter(|_| !stays && matches!(kind, "OLED" | "LCD"));
            let bus = bus.map(|[data, clock]| [("A4", data.1), ("A5", clock.1)]);
            let moves: Vec<_> = supply.into_iter().chain(bus.into_iter().flatten()).collect();
            for wire in graph["wires"].as_array_mut().into_iter().flatten() {
                for pin in wire.as_array_mut().into_iter().flatten() {
                    if let Some((_, to)) = moves.iter().find(|(from, _)| *pin == format!("uno.{from}")) {
                        *pin = format!("uno.{to}").into();
                    }
                }
            }
        }
        if kind == "Circuit"
            && let Some(g) = &mut project.graph
            && let Some(part) = embedded_lab::desktop::wiring_kind(self.board().id)
        {
            g["parts"]["uno"] = part.into();
        }
        if self.ai_disabled {
            project.files.remove("AGENTS.md");
        }
        let blank = matches!(kind, "Sketch" | "Circuit");
        self.ask_switch(Switch { project, saved: false, folder: None, own: true, blank });
    }
    #[cfg(test)]
    pub fn choose(&mut self, p: Project, saved: bool) {
        self.choose_in(p, saved, None);
    }
    pub fn choose_in(&mut self, p: Project, saved: bool, folder: Option<std::path::PathBuf>) {
        self.ask_switch(Switch { project: p, saved, folder, own: false, blank: false });
    }
    fn ask_switch(&mut self, to: Switch) {
        if self.dirty() { self.dialog = Some(Dialog::Replace(to, None)) } else { self.switch(to) }
    }
    /// Opens a project. A new, blank one also clears the chats of unsaved projects.
    fn switch(&mut self, to: Switch) {
        let external = match to.folder {
            Some(ref path) => match Book::existing(path) {
                Ok(book) => Some(book),
                Err(e) => {
                    self.notice = e.to_string();
                    return;
                }
            },
            None => None,
        };
        if let Err(e) = self.replace_in(to.project, to.saved, external) {
            self.notice = e.to_string();
            return;
        }
        self.own = to.own;
        if to.blank
            && let Err(e) = self.book.clear_unsaved_chats()
        {
            self.notice = format!("Some earlier chats could not be deleted. {e}");
        }
    }
    pub fn save(&mut self, as_new: Option<&str>) -> Result<()> {
        let mut notice = "Saved".to_owned();
        // Every saved project says which board it is for.
        self.project.board = Some(self.board());
        if let Some(name) = as_new {
            let mut copy = self.project.clone();
            copy.rename(name.trim_end_matches(".ino"))?;
            self.project_book().save_with_store(&copy, None, &self.book)?;
            if self.saved
                && let Ok(left) = self.project_book().left_alone(&self.clean)
                && !left.is_empty()
            {
                notice = format!("Saved. Not copied from {}: {}", self.clean.name, session::list(&left));
            }
            let (old, new) = (self.project.main(), copy.main());
            if self.active == old {
                self.active.clone_from(&new);
            }
            self.panes.rename_tab(&old, &new);
            self.editor.rename(&old, &new);
            self.panes.clear_selection();
            self.project = copy;
            self.sketch_lock = self.project_book().lock_sketch(&self.project.name).ok();
        } else {
            if self.follow_disk()?.is_some() {
                return Err(store::CHANGED.into());
            }
            self.project_book().save_with_store(&self.project, self.saved.then_some(&self.clean), &self.book)?;
            if self.sketch_lock.is_none() {
                self.sketch_lock = self.project_book().lock_sketch(&self.project.name).ok();
            }
        }
        self.clean.clone_from(&self.project);
        self.saved = true;
        self.disk = self.project_book().stamp(&self.project.name).ok();
        self.draft_due = None;
        self.notice = notice;
        self.keep_trust();
        self.move_chats();
        self.save_session()?;
        self.book.recoverable(None)
    }
    pub fn finish_fields(&mut self) -> bool {
        self.project.graph.as_mut().is_none_or(|g| self.canvas.finish_fields(g))
    }
    pub fn ask_save(&mut self, copy: bool) {
        if !self.finish_fields() {
            return;
        }
        if copy || !self.saved {
            self.dialog = Some(Dialog::save(&self.project, Then::Stay));
        } else if self.look_at_disk(Some(Then::Stay)) {
            let r = self.save(None);
            self.report(r)
        }
    }
    pub fn ask_build(&mut self, ctx: &Context, simulate: bool) {
        if !self.finish_fields() {
            return;
        }
        let snapshot = self.project.snapshot(self.board(), simulate);
        self.begin_snapshot(ctx, snapshot);
    }
    pub fn run_live(&mut self, ctx: &Context, debug: Option<Launch>) {
        if !self.finish_fields() {
            return;
        }
        let snapshot = self.project.snapshot_live(self.board(), debug);
        self.begin_snapshot(ctx, snapshot);
    }
    pub fn begin_snapshot(&mut self, ctx: &Context, snapshot: Result<Snapshot>) {
        // Say what is missing before asking anyone to trust a project.
        match snapshot.and_then(|b| {
            if b.simulate {
                embedded_lab::desktop::check_simulate(b.board.id)?;
            }
            Ok((self.has_tools(b.board)?, b))
        }) {
            Ok((true, b)) => self.approve_build(ctx, b),
            Ok((false, _)) => {}
            Err(e) => self.notice = e.to_string(),
        }
    }
    /// Whether a setup still works. Closing SiFlux would throw away what it did.
    pub fn in_setup(&mut self) -> bool {
        match &mut self.dialog {
            Some(Dialog::Setup(status)) => status.stays_open(),
            Some(Dialog::MoreBoards(window)) => window.stays_open(),
            _ => false,
        }
    }
    /// Boards were added or removed. Look up those that are in use again.
    pub fn boards_changed(&mut self) {
        let boards = [&mut self.project.board, &mut self.clean.board, &mut self.assumed_board];
        for board in boards.into_iter().flatten().chain([&mut self.sketch_board]) {
            if board.family() == Family::Added
                && let Ok(now) = board.to_string().parse()
            {
                *board = now;
            }
        }
    }
    /// Whether the tools for a board are there. If not, this opens the setup.
    pub fn has_tools(&mut self, board: Board) -> Result<bool> {
        embedded_lab::desktop::check_build(board.id)?;
        let family = board.family();
        let status = setup::Status::for_family(&self.book, family);
        let ready = status.ready(family);
        if !ready {
            self.dialog = Some(Dialog::Setup(Box::new(status)));
        }
        Ok(ready)
    }
    pub fn approve_build(&mut self, ctx: &Context, snapshot: Snapshot) {
        if self.trusts() {
            self.keep_trust();
            self.start_build(ctx, snapshot)
        } else {
            self.dialog = Some(Dialog::Build(snapshot, None))
        }
    }
    pub fn start_build(&mut self, ctx: &Context, snapshot: Snapshot) {
        let after = snapshot.after;
        // These have a time limit and report to an assistant.
        match after {
            After::Chat => {
                let result = self.run_for_chat(ctx);
                return self.report(result);
            }
            After::ExternalApp => return self.run_for_app(ctx),
            After::Nothing | After::Save | After::Upload => {}
        }
        let result = self.monitor.start(snapshot, ctx.clone());
        if after != After::Nothing && result.is_ok() {
            self.monitor.show = true;
            self.monitor.tab = 0;
            self.upload = Some(upload::InlineUpload::Building(after));
        }
        self.report(result);
    }
    /// Points Run and the Serial monitor at the simulator, releasing any USB serial session.
    pub fn use_simulator(&mut self) {
        if std::mem::take(&mut self.on_board) && self.monitor.release_physical() {
            self.notice = "Released USB serial port · running in the simulator".into();
        }
    }
    pub fn matches_snapshot(&self, snapshot: &Snapshot) -> bool {
        self.board() == snapshot.board && self.project == snapshot.project
    }
    pub fn shortcuts(&mut self, ctx: &Context) {
        let idle = !self.monitor.busy();
        let cmd = |key, extra| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | extra, key));
        let plain = |key| cmd(key, Modifiers::NONE);
        let shift = |key| cmd(key, Modifiers::SHIFT);
        if let Some(view) = shell::view_switch::pressed(ctx) {
            self.open_view(view);
            return;
        }
        if idle && plain(Key::U) {
            if !self.saves_program() && embedded_lab::desktop::ports::upload::check_available(self.board()).is_ok()
            {
                self.on_board = true;
            }
            self.ask_upload(ctx);
            return;
        }
        if shift(Key::P) {
            self.palette = Some(shell::palette::Palette::new(true));
        } else if plain(Key::P) {
            self.palette = Some(shell::palette::Palette::new(false));
        } else if idle && plain(Key::O) {
            self.open_menu()
        } else if plain(Key::Q) {
            self.quit(ctx)
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab)) {
            self.cycle(true)
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Tab)) {
            self.cycle(false)
        } else if !self.wiring && plain(Key::W) {
            self.close_tab()
        } else if shift(Key::E) {
            self.panes.files()
        } else if shift(Key::I) {
            self.open_libraries(None);
        } else if shift(Key::M) {
            if self.monitor.show && self.monitor.tab == 2 {
                self.monitor.show = false;
            } else {
                self.monitor.tab = 2;
                self.monitor.show = true;
            }
        } else if idle && cmd(Key::N, Modifiers::ALT) {
            self.new_project("Circuit")
        } else if idle && plain(Key::N) {
            self.new_project("Sketch")
        } else if shift(Key::S) {
            self.ask_save(true)
        } else if plain(Key::S) {
            self.ask_save(false)
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F8)) {
            self.next_problem(true)
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F8)) {
            self.next_problem(false)
        } else if let Some(back) = along(ctx) {
            self.go_along(back)
        } else if idle && ctx.input(|i| i.key_pressed(Key::F5)) {
            self.use_simulator();
            self.ask_build_live(ctx)
        } else if self.monitor.sample.ready && ctx.input(|i| i.key_pressed(Key::F5)) {
            self.monitor.contacts.paused = false;
        } else if self.monitor.sample.ready && ctx.input(|i| i.key_pressed(Key::F6)) {
            self.monitor.contacts.paused = true;
        } else if ctx.input(|i| i.key_pressed(Key::F9)) {
            self.toggle_breakpoint_here();
        } else if let Some(step) = ctx.input_mut(|i| {
            [(Modifiers::SHIFT, Key::F11, Step::Out), (Modifiers::NONE, Key::F11, Step::Into)]
                .into_iter()
                .chain([(Modifiers::NONE, Key::F10, Step::Over)])
                .find_map(|(modifiers, key, step)| i.consume_key(modifiers, key).then_some(step))
        }) {
            if self.debugger.is_stopped() {
                self.step(step);
            } else if idle && step != Step::Out {
                self.use_simulator();
                self.ask_debug(ctx, Some(step));
            }
        } else if idle && plain(Key::B) {
            self.ask_build(ctx, false)
        } else if ctx.input(|i| i.key_pressed(Key::Escape))
            && !Popup::is_any_open(ctx)
            && !self.agent.usage.is_open()
            && !self.editor.takes_escape(&self.active)
            && !self.monitor.takes_escape()
            && !self.monitor.stop_waiting()
            && !self.canvas.clear_inspection()
        {
            self.stop_run()
        }
    }
}

/// The keys for the place before or after a jump. macOS uses Ctrl+- / Ctrl+Shift+- (VS Code)
/// because Alt+Left/Right moves by words and Ctrl+Left/Right switches Spaces.
fn along(ctx: &Context) -> Option<bool> {
    if ctx.os().is_mac() {
        let pressed = |modifiers| ctx.input_mut(|i| i.consume_key(modifiers, Key::Minus));
        pressed(Modifiers::CTRL | Modifiers::SHIFT)
            .then_some(false)
            .or_else(|| pressed(Modifiers::CTRL).then_some(true))
    } else {
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::ALT, key));
        pressed(Key::ArrowLeft).then_some(true).or_else(|| pressed(Key::ArrowRight).then_some(false))
    }
}

/// Wayland touchpads report raw unaccelerated surface deltas that feel much
/// slower than native apps. Scale point scroll on Linux to match desktop pace.
#[cfg(target_os = "linux")]
pub(crate) fn scale_linux_touchpad_scroll(events: &mut [Event]) {
    for event in events {
        if let Event::MouseWheel { unit: MouseWheelUnit::Point, delta, .. } = event {
            *delta *= 4.0;
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        // Another program can only have changed the file while its window was in front.
        if !std::mem::replace(&mut self.shortcuts_read, true) || input.events.contains(&Event::WindowFocused(true))
        {
            self.read_shortcuts(ctx);
        }
        #[cfg(target_os = "linux")]
        scale_linux_touchpad_scroll(&mut input.events);
        if let Some(factor) = self.pinch.as_ref().and_then(pinch::Pinch::take_zoom) {
            input.events.push(Event::Zoom(factor));
        }
        let capturing = matches!(&self.dialog, Some(dialogs::Dialog::Shortcuts(w)) if w.capturing());
        if !capturing {
            crate::shortcuts::current(ctx).translate(&mut input.events, &mut self.keys_down);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if let Some(mut pinch) = self.pinch.take() {
            pinch.stop();
        }
        self.language.stop();
        self.monitor.disconnect_physical();
        if let Some(job) = self.export.take() {
            let _ = job.join();
        }
        self.agent.keys.finish(&self.book);
        if let Err(e) = self.save_preferences().and_then(|()| self.save_session()) {
            eprintln!("Could not save SiFlux preferences. {e}");
        }
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let running = self.monitor.busy();
        let debugged = self.monitor.debugging();
        self.monitor.poll(ctx);
        self.poll_serial_end();
        self.note_build(running);
        self.debug_changed(self.monitor.debug_state());
        self.poll_inline_upload(ctx);
        self.poll_quick_serial(ctx);
        if std::mem::take(&mut self.monitor.connect_requested) && self.dialog.is_none() {
            self.ask_serial_connect(ctx);
        }
        if running
            && !self.monitor.busy()
            && std::mem::take(&mut self.monitor.contacts.restart)
            && self.dialog.is_none()
            && !self.stale()
        {
            if debugged {
                self.ask_debug(ctx, None);
            } else {
                self.ask_build_live(ctx);
            }
        }
        if running && !self.monitor.busy() {
            self.mark_build();
        }
        let mut close = !self.closing && ctx.input(|i| i.viewport().close_requested());
        if close && self.stop_active_upload() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            close = false;
        }
        if close && self.in_setup() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            close = false;
        }
        if close && (self.dirty() || self.monitor.busy() || self.upload_busy()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Close(None));
        }
        // Another program can only have changed the project while its window was in front.
        self.disk_due |= ctx.input(|i| i.events.contains(&Event::WindowFocused(true)));
        if self.disk_due && self.dialog.is_none() && !self.closing {
            self.disk_due = false;
            self.look_at_disk(None);
        }
        self.poll_upload_recovery();
        self.poll_agent(ctx);
        self.poll_bridge(ctx);
        self.poll_libraries(ctx);
        self.poll_catalog(ctx);
        self.updater.poll(ctx);
        self.hear_helper();
        let free = self.dialog.is_none() && self.palette.is_none();
        if free && !self.canvas.asks() {
            self.shortcuts(ctx);
        }
        self.layout(ctx);
        self.dialog(ctx);
        self.monitor.answer(ctx);
        if self.closing {
            return;
        }
        if std::mem::take(&mut self.restart) {
            self.restart();
        }
        self.update_draft(ctx);
        self.tell_helper(ctx);
    }
}
