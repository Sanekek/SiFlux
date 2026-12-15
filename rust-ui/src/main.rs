mod agent;
mod canvas;
mod chrome;
mod codex;
mod editor;
mod preferences;
mod preview;
mod project;
mod route;
mod run;
mod setup;
mod store;
mod symbol;
mod theme;
use canvas::{Canvas, TEAL};
use editor::Editor;
use eframe::egui::*;
use project::Project;
use run::Monitor;
use std::time::{Duration, Instant};
use store::Book;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

enum CloseAction {
    Save,
    Quit,
    Cancel,
}

// Prefer the path the app was launched from. /proc/self/exe can point at a
// deleted inode after cargo replaces the binary, but argv[0] resolves the
// newer build.
fn launch_path() -> Option<std::path::PathBuf> {
    let argument = std::env::args_os().next()?;
    let name = std::path::Path::new(&argument);
    let path = if name.is_absolute() {
        name.to_owned()
    } else {
        std::env::current_dir().ok()?.join(name)
    };
    if path.is_file() {
        return Some(path);
    }
    if name.components().count() == 1
        && let Some(paths) = std::env::var_os("PATH")
        && let Some(found) = std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
    {
        return Some(found);
    }
    std::env::current_exe().ok()
}

fn relaunch() -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let Some(path) = launch_path() else {
        return std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Cannot locate the SiFlux executable",
        );
    };
    std::process::Command::new(path)
        .args(std::env::args_os().skip(1))
        .exec()
}

fn main() -> eframe::Result {
    let mut app =
        App::new(Book::from_env()).map_err(|e| eframe::Error::AppCreation(e.to_string().into()))?;
    let opts = eframe::NativeOptions {
        // Hidden workspaces can withhold frame callbacks while the UI
        // thread needs to answer compositor pings. Match winit's selection.
        #[cfg(target_os = "linux")]
        vsync: !["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|key| std::env::var(key).is_ok_and(|value| !value.is_empty())),
        viewport: ViewportBuilder::default()
            .with_inner_size(app.panes.layout.window)
            .with_min_inner_size([840., 550.]),
        ..Default::default()
    };
    eframe::run_native(
        "SiFlux",
        opts,
        Box::new(move |cc| {
            theme::setup(&cc.egui_ctx);
            if !app.dirty() && app.book.names().is_ok_and(|names| names.is_empty()) {
                let status = setup::Status::new(&app.book);
                if !status.found {
                    app.dialog = Some(Dialog::Setup(status));
                }
            }
            Ok(Box::new(app))
        }),
    )
}

enum Dialog {
    Sample,
    Info(&'static str, &'static str),
    Add,
    Save(String, bool),
    Open(Vec<String>),
    Setup(setup::Status),
    Import(String, Option<(Book, Vec<String>)>),
    Replace(Project, bool),
    Close,
    Build(Vec<u8>),
    Proposal(String),
    CircuitDiff,
    Review(Project, Project, String),
    Delete(String),
    Preferences(bool),
    Preview(Box<preview::Preview>),
}

struct App {
    panes: chrome::Panes,
    agent: agent::Agent,
    book: Book,
    project: Project,
    base: Option<Project>,
    clean: Project,
    editor: Editor,
    active: String,
    filename: String,
    board: String,
    sketch_board: String,
    profiles: Vec<(String, String)>,
    wiring: bool,
    canvas: Canvas,
    monitor: Monitor,
    dialog: Option<Dialog>,
    notice: String,
    draft_due: Option<Instant>,
    closing: bool,
    dev: bool,
    restart: bool,

    undo_review: Option<(Project, Project)>,
    last_wiring: Option<Box<canvas::Review>>,
}

impl App {
    fn new(book: Result<Book>) -> Result<Self> {
        let book = book?;
        let project = Project::new("Sketch");
        let mut profiles = vec![];
        for b in embedded_lab::desktop::boards()
            .as_array()
            .into_iter()
            .flatten()
        {
            if let (Some(id), Some(name), Some(cpu)) = (
                b["id"].as_str(),
                b["name"].as_str(),
                b["processor"].as_str(),
            ) {
                profiles.push((id.into(), format!("{name} {cpu}").trim().into()))
            }
        }
        let mut app = Self {
            panes: Default::default(),
            agent: Default::default(),
            book,
            active: project.main(),
            base: None,
            clean: project.clone(),
            project,
            editor: Editor::default(),
            filename: String::new(),
            board: "uno".into(),
            sketch_board: "uno".into(),
            profiles,
            wiring: false,
            canvas: Canvas::default(),
            monitor: Monitor::initial(false),
            dialog: None,
            notice: "Ready".into(),
            draft_due: None,
            closing: false,
            dev: false,
            restart: false,

            undo_review: None,
            last_wiring: None,
        };
        if let Err(e) = app.restore_preferences() {
            app.notice = format!("Preferences unavailable, using defaults. {e}");
            eprintln!("{}", app.notice);
        }
        if let Some(draft) = app.book.draft()? {
            app.install(draft)?;
            app.clean.files.clear();
        }
        Ok(app)
    }
    fn restart(&mut self) {
        if !self.finish_fields() {
            return;
        }
        let saved = self
            .book
            .recoverable(self.dirty().then_some(&self.project))
            .and_then(|()| self.save_preferences());
        if let Err(e) = saved {
            self.notice = format!("Could not restart. {e}");
            eprintln!("Could not restart SiFlux. {e}");
            return;
        }
        let e = relaunch();
        self.notice = format!("Could not restart. {e}");
        eprintln!("Could not restart SiFlux. {e}");
    }
    fn reset_monitor(&mut self, wiring: bool) {
        let mut monitor = Monitor::initial(wiring);
        monitor.show = self.monitor.show;
        monitor.tab = if self.monitor.tab == 2 { 2 } else { 0 };
        monitor.baud = self.monitor.baud;
        monitor.zoom = self.monitor.zoom;
        self.monitor = monitor;
    }
    fn dirty(&self) -> bool {
        self.project != self.clean
    }
    fn stale(&self) -> bool {
        self.monitor
            .source
            .as_ref()
            .is_some_and(|(p, b)| p != &self.project || b != &self.board)
    }
    fn report(&mut self, r: Result<()>) {
        if let Err(e) = r {
            self.notice = e.to_string();
        }
    }
    fn install(&mut self, p: Project) -> Result<()> {
        p.check()?;
        self.canvas = if let Some(g) = &p.graph {
            Canvas::load(g)?
        } else {
            Canvas::default()
        };
        self.active = p.main();
        self.wiring = p.graph.is_some();
        if self.wiring {
            self.board = "uno".into();
            self.panes.section = 0;
        } else {
            self.board.clone_from(&self.sketch_board);
            if self.panes.section == 0 {
                self.panes.section = 2;
            }
        }
        self.panes.tabs = vec![self.active.clone()];
        let session = self.editor.session + 1;
        self.editor = Editor::default();
        self.editor.session = session;
        if self.project.graph != p.graph {
            self.last_wiring = None;
        }
        self.project = p;
        self.filename.clear();
        self.undo_review = None;
        Ok(())
    }
    fn replace(&mut self, p: Project, saved: bool) -> Result<()> {
        self.install(p)?;
        self.last_wiring = None;
        self.base = saved.then(|| self.project.clone());
        self.clean = self.project.clone();
        self.reset_monitor(self.wiring);
        self.panes.reset_draft();
        self.agent.reset();
        self.draft_due = None;
        self.notice = "Ready".into();
        self.book.recoverable(None)
    }
    fn choose(&mut self, p: Project, saved: bool) {
        if self.dirty() {
            self.dialog = Some(Dialog::Replace(p, saved))
        } else {
            let r = self.replace(p, saved);
            self.report(r)
        }
    }
    fn save(&mut self, as_new: Option<&str>) -> Result<()> {
        let mut p = self.project.clone();
        if let Some(name) = as_new {
            p.rename(name.trim_end_matches(".ino"))?;
        }
        self.book.save(
            &p,
            if as_new.is_some() {
                None
            } else {
                self.base.as_ref()
            },
        )?;
        if self.active == self.project.main() {
            self.active = p.main();
        }
        for key in &mut self.panes.tabs {
            if key.ends_with(".ino") {
                *key = p.main();
            }
        }
        self.project = p.clone();
        self.clean = p.clone();
        self.base = Some(p);
        self.draft_due = None;
        self.notice = "Saved".into();
        self.book.recoverable(None)
    }
    fn finish_fields(&mut self) -> bool {
        self.project
            .graph
            .as_mut()
            .is_none_or(|g| self.canvas.finish_fields(g))
    }
    fn ask_save(&mut self, copy: bool) {
        if !self.finish_fields() {
            return;
        }
        if copy || self.base.is_none() {
            self.dialog = Some(Dialog::Save(self.project.name.clone(), false));
        } else {
            let r = self.save(None);
            self.report(r)
        }
    }
    fn ask_build(&mut self, ctx: &Context, simulate: bool, probe: Option<u8>) {
        if !self.finish_fields() {
            return;
        }
        match self.project.snapshot(&self.board, simulate, probe) {
            Ok(b) if self.book.trusted(&self.project, &self.board) => self.start_build(ctx, b),
            Ok(b) => self.dialog = Some(Dialog::Build(b)),
            Err(e) => self.notice = e.to_string(),
        }
    }
    fn start_build(&mut self, ctx: &Context, bytes: Vec<u8>) {
        let result =
            self.monitor
                .start(bytes, self.project.clone(), self.board.clone(), ctx.clone());
        self.report(result);
    }
    fn matches_snapshot(&self, bytes: &[u8]) -> bool {
        let Ok(data) = serde_json::from_slice::<serde_json::Value>(bytes) else {
            return false;
        };
        let probe = data["probe"].as_u64().and_then(|n| u8::try_from(n).ok());
        self.project
            .snapshot(&self.board, data["simulate"] == true, probe)
            .is_ok_and(|b| b == bytes)
    }
    fn diagnostic(&mut self) {
        if !self.stale()
            && let Some((name, n)) = self.monitor.diagnostic(&self.project)
        {
            self.wiring = false;
            self.editor.goto(&self.project.files[&name], n);
            self.active = name;
        } else {
            self.notice = "No matching diagnostic for this snapshot".into();
        }
    }
    fn dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut keep = true;
        let mut modal = Modal::new(Id::new("confirm"));
        match &dialog {
            Dialog::Close => {
                modal = modal.frame(Frame::popup(&ctx.style()).inner_margin(14));
            }
            Dialog::Build(_) | Dialog::Setup(_) | Dialog::Import(..) => {
                modal = modal.frame(Frame::popup(&ctx.style()).inner_margin(22));
            }
            _ => {}
        }
        modal.show(ctx, |ui| {
            keep = self.dialog_body(ui, &mut dialog);
        });
        if keep {
            self.dialog = Some(dialog)
        }
    }
    fn close_dialog(&mut self, ui: &mut Ui, ctx: &Context) -> bool {
        let dirty = self.dirty();
        let busy = self.monitor.busy() || self.agent.busy();
        ui.set_width(if dirty { 400. } else { 290. });
        ui.heading("Close SiFlux?");
        if dirty {
            ui.add(
                Label::new(
                    RichText::new(format!("Unsaved changes in {}", self.project.main()))
                        .color(theme::MUTED),
                )
                .wrap(),
            );
        }
        if busy {
            ui.colored_label(Color32::LIGHT_RED, "Active operations will be cancelled.");
        }
        if self.notice != "Ready" && self.notice != "Saved" {
            ui.add_space(8.);
            ui.add(
                Label::new(
                    RichText::new(&self.notice)
                        .size(12.5)
                        .color(Color32::LIGHT_RED),
                )
                .wrap(),
            );
        }
        ui.add_space(6.);
        let mut action = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if (dirty || self.base.is_none()) && ui.button("Save and quit").clicked() {
                action = Some(CloseAction::Save);
            }
            if ui.button("Quit").on_hover_text("Quit SiFlux").clicked() {
                action = Some(CloseAction::Quit);
            }
            if ui
                .button("Cancel")
                .on_hover_text("Return to SiFlux (Esc)")
                .clicked()
            {
                action = Some(CloseAction::Cancel);
            }
        });
        match action {
            Some(CloseAction::Cancel) => false,
            Some(CloseAction::Quit) => {
                if let Err(e) = self.book.recoverable(dirty.then_some(&self.project)) {
                    self.notice = e.to_string();
                    return true;
                }
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                false
            }
            Some(CloseAction::Save) => {
                if !self.finish_fields() {
                    self.notice = "Fix the invalid value before saving".into();
                    return true;
                }
                if self.base.is_none() {
                    self.dialog = Some(Dialog::Save(self.project.name.clone(), true));
                    return false;
                }
                match self.save(None) {
                    Ok(()) => {
                        self.closing = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        false
                    }
                    Err(e) => {
                        self.notice = e.to_string();
                        true
                    }
                }
            }
            None => !ctx.input(|i| i.key_pressed(Key::Escape)),
        }
    }
    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        if matches!(dialog, Dialog::Close) {
            return self.close_dialog(ui, &ctx);
        }
        let mut keep = true;
        ui.set_width(510.);
        match dialog {
            Dialog::Close => return false,
            Dialog::Info(title, body) => {
                ui.heading(*title);
                ui.label(*body);
                return !ui.button("OK").clicked() && !ctx.input(|i| i.key_pressed(Key::Escape));
            }
            Dialog::Sample => {
                ui.heading("Sample pins and UART");
                ui.label("Observe all pins or pulse a single wired contact during simulation.");
                let mut choice = ui.button("Observe only").clicked().then_some(0);
                for (id, input) in self.canvas.panel()["inputs"]
                    .as_object()
                    .into_iter()
                    .flatten()
                {
                    if let Some(n) = input["pin"].as_u64()
                        && ui.button(format!("Pulse {id} · D{n}")).clicked()
                    {
                        choice = Some(n as u8)
                    }
                }
                if let Some(pin) = choice {
                    self.ask_build(&ctx, true, Some(pin));
                    return false;
                }
            }
            Dialog::Add => {
                ui.heading("Add file");
                ui.label("File name (.h, .cpp or AGENTS.md)");
                ui.text_edit_singleline(&mut self.filename);
                if ui.button("Add").clicked() {
                    let mut new = self.project.clone();
                    if new
                        .files
                        .insert(self.filename.clone(), String::new())
                        .is_some()
                    {
                        self.notice = "File exists".into()
                    } else if let Err(e) = new.check() {
                        self.notice = e.to_string()
                    } else {
                        self.project = new;
                        self.active = std::mem::take(&mut self.filename);
                        self.wiring = false;
                        self.editor.session += 1;
                        keep = false;
                    }
                }
            }
            Dialog::Setup(status) => return status.show(ui),
            Dialog::Import(path, source) => {
                ui.heading("Open a copy from another sketchbook");
                ui.label("Close other editors first. Choose the private folder containing your sketch folders.");
                if ui.text_edit_singleline(path).changed() {
                    *source = None;
                }
                if ui.button("Find sketches").clicked() {
                    match Book::existing(std::path::Path::new(path)).and_then(|book| {
                        let names = book.names()?;
                        Ok((book, names))
                    }) {
                        Ok(found) => {
                            *source = Some(found);
                            self.notice = "Ready".into();
                        }
                        Err(e) => self.notice = format!("Cannot read this sketchbook. {e}"),
                    }
                }
                if let Some((book, names)) = source {
                    ui.label("Use Ctrl+S to save a new copy in your active sketchbook.");
                    if names.is_empty() {
                        ui.label("No sketch folders found.");
                    }
                    ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                        for name in names {
                            if ui.button(name.as_str()).clicked() {
                                match book.open(name) {
                                    Ok(p) => {
                                        self.choose(p, false);
                                        keep = false;
                                    }
                                    Err(e) => self.notice = format!("Cannot open {name}. {e}"),
                                }
                            }
                        }
                    });
                }
            }
            Dialog::Open(names) => {
                ui.heading("Open from sketchbook");
                if let Ok(path) = self.book.location() {
                    ui.monospace(path.display().to_string());
                }
                if ui.button("Open a copy from another folder…").clicked() {
                    self.dialog = Some(Dialog::Import(
                        setup::data_dir()
                            .map(|d| d.join("Sketches").display().to_string())
                            .unwrap_or_default(),
                        None,
                    ));
                    return false;
                }
                if names.is_empty() {
                    ui.label("No saved sketches here yet.");
                }
                ScrollArea::vertical().max_height(310.).show(ui, |ui| {
                    for name in names {
                        if ui.button(name.as_str()).clicked() {
                            match self.book.open(name) {
                                Ok(p) => {
                                    self.choose(p, true);
                                    keep = false
                                }
                                Err(e) => self.notice = e.to_string(),
                            }
                        }
                    }
                });
            }
            Dialog::Save(name, close_after) => {
                ui.heading(if *close_after {
                    "Save project"
                } else {
                    "Save a new sketch"
                });
                if *close_after {
                    ui.label("Choose a name, save the project and quit SiFlux.");
                }
                ui.text_edit_singleline(name);
                let label = if *close_after {
                    "Save and quit"
                } else {
                    "Save copy"
                };
                if ui.button(label).clicked() {
                    match self.save(Some(name)) {
                        Ok(()) => {
                            if *close_after {
                                self.closing = true;
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
            Dialog::Delete(name) => {
                ui.heading(format!("Remove {name}?"));
                ui.label("Saving will remove this file from disk.");
                if ui.button("Remove").clicked() {
                    self.project.files.remove(name);
                    self.active = self.project.main();
                    keep = false;
                }
            }
            Dialog::Preferences(dev) => {
                ui.heading("Preferences");
                ui.label("Dev version");
                ui.checkbox(dev, "Enable dev version");
                ui.add(
                    Label::new(
                        "Adds a Dev menu in the top bar with sample visual previews and Restart app. Rebuild the local binary, then restart to load it.",
                    )
                    .wrap(),
                );
                if ui.button("Apply").clicked() {
                    self.dev = *dev;
                    match self.save_preferences() {
                        Ok(()) => {
                            self.notice = "Preferences saved".into();
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
            Dialog::Replace(p, saved) => {
                ui.heading("Discard unsaved changes?");
                if ui.button("Discard and continue").clicked() {
                    let r = self.replace(p.clone(), *saved);
                    self.report(r);
                    keep = false;
                }
            }
            Dialog::Build(bytes) => {
                if !self.matches_snapshot(bytes) {
                    self.notice = "Snapshot changed. Review the new request.".into();
                    return false;
                }
                ui.spacing_mut().item_spacing = vec2(12., 9.);
                ui.heading("Do you trust this project?");
                ui.label("Build tools run locally without a sandbox.");
                let text = serde_json::from_slice::<serde_json::Value>(bytes).unwrap_or_default();
                ui.add_space(6.);
                ui.label(format!("Board: {}", self.board));
                ui.strong(if !text["probe"].is_null() {
                    "Build and sample GPIO / UART"
                } else if text["simulate"] == true {
                    "Build and simulate"
                } else {
                    "Build only"
                });
                ScrollArea::both().max_height(305.).show(ui, |ui| {
                    for name in self.project.files.keys() {
                        if name != "AGENTS.md" {
                            ui.colored_label(TEAL, name);
                        }
                    }
                    if !text["circuit"].is_null() {
                        ui.monospace(format!("{:#}", text["circuit"]));
                    }
                });
                ui.add_space(8.);
                ui.label("Saved trust applies to this project version and board.");
                ui.add_space(3.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = vec2(18., 9.);
                    let forever = ui.button("Trust forever").clicked();
                    let once = ui.button("Run once").clicked();
                    if ui.button("Cancel").clicked() || ctx.input(|i| i.key_pressed(Key::Escape)) {
                        keep = false;
                    } else if forever || once {
                        if forever && let Err(e) = self.book.trust(&self.project, &self.board) {
                            self.notice = format!("Could not save trust. {e}");
                            return;
                        }
                        self.start_build(&ctx, bytes.clone());
                        keep = false;
                    }
                });
            }
            Dialog::Proposal(reply) => {
                ui.heading("Local project proposal");
                ui.label(
                    "Paste a project reply as JSON. Only existing firmware and wiring may change.",
                );
                ui.label("No data is sent and tools stay off.");
                ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(reply)
                            .char_limit(1_000_000)
                            .code_editor()
                            .desired_rows(9),
                    );
                });
                if ui.button("Preview").clicked() && self.finish_fields() {
                    match self.project.review(reply, self.canvas.free) {
                        Ok((next, diff)) if next.graph != self.project.graph => {
                            match self.review_wiring(next, diff, None) {
                                Ok(()) => keep = false,
                                Err(e) => self.notice = e.to_string(),
                            }
                        }
                        Ok((next, diff)) => {
                            self.dialog = Some(Dialog::Review(self.project.clone(), next, diff));
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
            Dialog::Preview(preview) => {
                let size = (ctx.content_rect().size() - vec2(64., 64.)).min(vec2(1500., 960.));
                ui.set_width(size.x);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let mut body = theme::pane(ui, rect, "dev-preview");
                if !preview.show(&mut body) || ctx.input(|i| i.key_pressed(Key::Escape)) {
                    keep = false;
                }
                return keep;
            }
            Dialog::CircuitDiff => {
                let Some(review) = &mut self.last_wiring else {
                    return false;
                };
                let size = (ctx.content_rect().size() - vec2(64., 64.)).min(vec2(1500., 960.));
                ui.set_width(size.x);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let split = rect.left() + (rect.width() * 0.29).min(350.);
                let mut side = theme::pane(
                    ui,
                    Rect::from_min_max(rect.min, pos2(split - 14., rect.bottom())),
                    "applied-list",
                );
                side.heading("Last circuit diff");
                side.add_space(10.);
                review.list(&mut side);
                let mut board = theme::pane(
                    ui,
                    Rect::from_min_max(pos2(split, rect.top()), rect.max),
                    "applied-circuit",
                );
                return review.show(&mut board).is_none()
                    && !ctx.input(|i| i.key_pressed(Key::Escape));
            }
            Dialog::Review(base, next, diff) => {
                if *base != self.project || self.monitor.busy() {
                    self.notice = "Proposal is stale or a build is active".into();
                    return false;
                }
                ui.heading("Review proposed changes");
                ScrollArea::both().max_height(330.).show(ui, |ui| {
                    ui.monospace(diff.as_str());
                });
                if ui.button("Apply to editor").clicked() {
                    let old = self.project.clone();
                    let r = self.install(next.clone());
                    self.report(r);
                    self.undo_review = Some((old, next.clone()));
                    keep = false;
                }
            }
        }
        if self.notice != "Ready" && self.notice != "Saved" {
            ui.colored_label(Color32::LIGHT_RED, &self.notice);
        }
        if !matches!(dialog, Dialog::Build(_))
            && (ui.button("Cancel").clicked() || ctx.input(|i| i.key_pressed(Key::Escape)))
        {
            keep = false;
        }
        keep
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if let Err(e) = self.save_preferences() {
            eprintln!("Could not save SiFlux preferences. {e}");
        }
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let running = self.monitor.busy();
        self.monitor.poll(ctx);
        if running
            && !self.monitor.busy()
            && std::mem::take(&mut self.monitor.contacts.restart)
            && self.dialog.is_none()
            && !self.stale()
        {
            self.ask_build(ctx, true, None);
        }
        if running && !self.monitor.busy() && self.monitor.result["measurement"].is_object() {
            self.panes.section = 1;
        }
        if !self.closing
            && ctx.input(|i| i.viewport().close_requested())
            && (self.dirty() || self.monitor.busy())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Close);
        }
        let before = self.project.clone();
        self.poll_agent(ctx);
        let unlocked = self.dialog.is_none() && self.agent.pending.is_none();
        if unlocked {
            if !self.monitor.busy() && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
                self.open_menu()
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Q)) {
                self.quit(ctx)
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab))
            {
                self.cycle(true)
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Tab)) {
                self.cycle(false)
            } else if !self.wiring && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::W)) {
                self.close_tab()
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::E)) {
                self.panes.files()
            } else if !self.monitor.busy()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::ALT, Key::N))
            {
                self.choose(Project::new("Circuit"), false)
            } else if !self.monitor.busy()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::N))
            {
                self.choose(Project::new("RGB"), false);
            } else if !self.monitor.busy()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::N))
            {
                self.choose(Project::new("Sketch"), false);
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::S)) {
                self.ask_save(true)
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)) {
                self.ask_save(false)
            } else if ctx.input(|i| i.key_pressed(Key::F8)) {
                self.diagnostic()
            } else if !self.monitor.busy() && ctx.input(|i| i.key_pressed(Key::F5)) {
                self.ask_build(ctx, true, None)
            } else if !self.monitor.busy()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::B))
            {
                self.ask_build(ctx, false, None)
            } else if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.cancel_run()
            }
        }
        self.layout(ctx);
        self.dialog(ctx);
        if self.closing {
            return;
        }
        if std::mem::take(&mut self.restart) {
            self.restart();
        }
        if self.project != before {
            self.draft_due = Some(Instant::now() + Duration::from_millis(700));
        }
        if let Some(due) = self.draft_due {
            if Instant::now() >= due {
                self.draft_due = None;
                let r = self.book.recoverable(self.dirty().then_some(&self.project));
                self.report(r);
            } else {
                ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
            }
        }
    }
}

#[cfg(test)]
mod tests;
