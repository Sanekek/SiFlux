mod agent;
mod canvas;
mod chrome;
mod codex;
mod editor;
mod project;
mod route;
mod run;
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

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        // Hidden workspaces can withhold frame callbacks while the UI
        // thread needs to answer compositor pings. Match winit's selection.
        #[cfg(target_os = "linux")]
        vsync: !["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|key| std::env::var(key).is_ok_and(|value| !value.is_empty())),
        viewport: ViewportBuilder::default()
            .with_inner_size([1240., 800.])
            .with_min_inner_size([840., 550.]),
        ..Default::default()
    };
    eframe::run_native(
        "SiFlux",
        opts,
        Box::new(|cc| {
            theme::setup(&cc.egui_ctx);
            Ok(Box::new(
                App::new(Book::from_env()).map_err(|e| e.to_string())?,
            ))
        }),
    )
}

enum Dialog {
    Sample,
    Info(&'static str, &'static str),
    Add,
    Save(String),
    Open(Vec<String>),
    Replace(Project, bool),
    Close,
    Build(Vec<u8>),
    Proposal(String),
    Review(Project, Project, String),
    Recover(Project),
    Delete(String),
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
    profiles: Vec<(String, String)>,
    wiring: bool,
    canvas: Canvas,
    monitor: Monitor,
    dialog: Option<Dialog>,
    notice: String,
    draft_due: Option<Instant>,
    closing: bool,

    undo_review: Option<(Project, Project)>,
}

impl App {
    fn new(book: Result<Book>) -> Result<Self> {
        let book = book?;
        let project = Project::new("Sketch");
        let dialog = book.draft()?.map(Dialog::Recover);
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
        Ok(Self {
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
            profiles,
            wiring: false,
            canvas: Canvas::default(),
            monitor: Monitor::initial(false),
            dialog,
            notice: "Ready".into(),
            draft_due: None,
            closing: false,

            undo_review: None,
        })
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
        self.panes.section = if self.wiring { 0 } else { 2 };
        self.panes.tabs = vec![self.active.clone()];
        let session = self.editor.session + 1;
        self.editor = Editor::default();
        self.editor.session = session;
        self.project = p;
        self.filename.clear();

        self.undo_review = None;
        Ok(())
    }
    fn replace(&mut self, p: Project, saved: bool) -> Result<()> {
        self.install(p)?;
        self.base = saved.then(|| self.project.clone());
        self.clean = self.project.clone();
        self.monitor = Monitor::initial(self.wiring);
        self.panes.reset_draft();
        self.agent.reset();
        self.board = "uno".into();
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
            self.dialog = Some(Dialog::Save(self.project.name.clone()));
        } else {
            let r = self.save(None);
            self.report(r)
        }
    }
    fn ask_build(&mut self, simulate: bool, probe: Option<u8>) {
        if !self.finish_fields() {
            return;
        }
        match self.project.snapshot(&self.board, simulate, probe) {
            Ok(b) => self.dialog = Some(Dialog::Build(b)),
            Err(e) => self.notice = e.to_string(),
        }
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
        Modal::new(Id::new("confirm")).show(ctx, |ui| {
            keep = self.dialog_body(ui, &mut dialog);
        });
        if keep {
            self.dialog = Some(dialog)
        }
    }
    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        let mut keep = true;
        ui.set_width(510.);
        match dialog {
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
                    self.ask_build(true, Some(pin));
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
            Dialog::Open(names) => {
                ui.heading("Open from sketchbook");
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
            Dialog::Save(name) => {
                ui.heading("Save a new sketch");
                ui.text_edit_singleline(name);
                if ui.button("Save copy").clicked() {
                    match self.save(Some(name)) {
                        Ok(()) => keep = false,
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
            Dialog::Replace(p, saved) => {
                ui.heading("Discard unsaved changes?");
                if ui.button("Discard and continue").clicked() {
                    let r = self.replace(p.clone(), *saved);
                    self.report(r);
                    keep = false;
                }
            }
            Dialog::Close => {
                ui.heading("Close SiFlux?");
                ui.label("Active operations will be cancelled.");
                if ui.button("Close and keep a recovery copy").clicked() {
                    match self.book.recoverable(self.dirty().then_some(&self.project)) {
                        Ok(()) => {
                            self.closing = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
                if ui.button("Discard and close").clicked() {
                    let r = self.book.recoverable(None);
                    self.report(r);
                    self.closing = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    keep = false;
                }
            }
            Dialog::Recover(p) => {
                ui.heading(format!("Recover {}?", p.name));
                ui.label("Recovered drafts open as a new copy.");
                if ui.button("Recover").clicked() {
                    let r = self.install(p.clone());
                    self.report(r);
                    self.clean.files.clear();
                    keep = false;
                }
                if ui.button("Discard draft").clicked() {
                    let r = self.book.recoverable(None);
                    self.report(r);
                    keep = false;
                }
            }
            Dialog::Build(bytes) => {
                if !self.matches_snapshot(bytes) {
                    self.notice = "Snapshot changed. Review the new request.".into();
                    return false;
                }
                ui.heading(format!("Trust this {} snapshot?", self.board));
                ui.label("Review all source files. Local tools run without a sandbox.");
                ui.label("Only approve trusted code, tools and dependencies.");
                let text = serde_json::from_slice::<serde_json::Value>(bytes).unwrap_or_default();
                ui.strong(if !text["probe"].is_null() {
                    "Build and sample GPIO / UART"
                } else if text["simulate"] == true {
                    "Build and simulate"
                } else {
                    "Build only"
                });
                ScrollArea::both().max_height(305.).show(ui, |ui| {
                    for (name, source) in &self.project.files {
                        if name != "AGENTS.md" {
                            ui.colored_label(TEAL, name);
                            ui.monospace(source);
                        }
                    }
                    if !text["circuit"].is_null() {
                        ui.monospace(format!("{:#}", text["circuit"]));
                    }
                });
                if ui.button("Trust and run once").clicked() {
                    let r = self.monitor.start(
                        bytes.clone(),
                        self.project.clone(),
                        self.board.clone(),
                        ctx.clone(),
                    );
                    self.report(r);
                    keep = false;
                }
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
                if ui.button("Preview").clicked() {
                    match self.project.review(reply, self.canvas.free) {
                        Ok((next, diff)) => {
                            self.dialog = Some(Dialog::Review(self.project.clone(), next, diff));
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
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
        if !matches!(dialog, Dialog::Recover(_))
            && (ui.button("Cancel").clicked() || ctx.input(|i| i.key_pressed(Key::Escape)))
        {
            keep = false;
        }
        keep
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let running = self.monitor.busy();
        self.monitor.poll(ctx);
        if running
            && !self.monitor.busy()
            && std::mem::take(&mut self.monitor.contacts.restart)
            && self.dialog.is_none()
            && !self.stale()
        {
            self.ask_build(true, None);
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
        let unlocked = self.dialog.is_none();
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
                self.ask_build(true, None)
            } else if !self.monitor.busy()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::B))
            {
                self.ask_build(false, None)
            } else if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.cancel_run()
            }
        }
        self.layout(ctx);
        self.dialog(ctx);
        if self.closing {
            return;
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
