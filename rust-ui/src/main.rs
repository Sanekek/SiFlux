mod agent;
mod canvas;
mod chrome;
mod codex;
mod editor;
mod folder;
mod history;
mod limits;
mod picker;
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
use project::{Project, Snapshot};
use run::Monitor;
use std::time::{Duration, Instant};
use store::Book;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

// Prefer the path the app was launched from. /proc/self/exe can point at a
// deleted inode after cargo replaces the binary, but argv[0] resolves the
// newer build.
fn launch_path() -> Option<std::path::PathBuf> {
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

fn relaunch() -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let Some(path) = launch_path() else {
        return std::io::Error::new(std::io::ErrorKind::NotFound, "Cannot locate the SiFlux executable");
    };
    std::process::Command::new(path).args(std::env::args_os().skip(1)).exec()
}

fn main() -> eframe::Result {
    let mut app = App::new(Book::from_env()).map_err(|e| eframe::Error::AppCreation(e.to_string().into()))?;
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
            let status = setup::Status::new(&app.book);
            if !status.ready(embedded_lab::desktop::Requirement::Analog) {
                if !app.dirty() && app.dialog.is_none() {
                    app.dialog = Some(Dialog::Setup(Box::new(status)));
                } else {
                    app.notice = "Check AVR simulator compatibility in Tools → Setup and folders".into();
                }
            }
            Ok(Box::new(app))
        }),
    )
}

enum FileClipboard {
    Cut(String),
    Copy(String, String),
}

impl FileClipboard {
    fn paste(&self) -> Dialog {
        match self {
            Self::Cut(name) => Dialog::FileName(Some(name.clone()), name.clone()),
            Self::Copy(name, text) => Dialog::PasteCopy(name.clone(), text.clone()),
        }
    }
}

enum Dialog {
    PasteCopy(String, String),
    Sample,
    Info(&'static str, &'static str),
    FileName(Option<String>, String),
    Save(String, bool),
    Open(Box<picker::Picker>),
    Setup(Box<setup::Status>),
    History(history::History),
    Replace(Project, bool),
    Close(Option<String>),
    Build(Snapshot),
    Proposal(String),
    CircuitDiff,
    Review(Project, Project, String),
    Delete(String),
    Preferences { dev: bool, ai_disabled: bool },
    Preview(Box<preview::Preview>),
}

impl Dialog {
    fn new_file() -> Self {
        Self::FileName(None, String::new())
    }
}

struct App {
    panes: chrome::Panes,
    agent: agent::Agent,
    book: Book,
    project: Project,
    // Saved projects use the clean copy for both conflict checks and dirty state.
    saved: bool,
    clean: Project,
    file_clipboard: Option<FileClipboard>,
    editor: Editor,
    active: String,
    board: String,
    sketch_board: String,
    profiles: Vec<(String, String)>,
    wiring: bool,
    canvas: Canvas,
    sound: canvas::Buzzer,
    monitor: Monitor,
    export: Option<std::thread::JoinHandle<String>>,
    dialog: Option<Dialog>,
    notice: String,
    draft_due: Option<Instant>,
    closing: bool,
    dev: bool,
    ai_disabled: bool,
    restart: bool,

    undo_review: Option<(Project, Project)>,
    last_wiring: Option<Box<canvas::Review>>,
}

impl App {
    fn new(book: Result<Book>) -> Result<Self> {
        let book = book?;
        let project = Project::new("Sketch");
        let mut app = Self {
            panes: Default::default(),
            agent: Default::default(),
            book,
            active: project.main(),
            saved: false,
            clean: project.clone(),
            project,
            file_clipboard: None,
            editor: Editor::default(),
            board: "uno".into(),
            sketch_board: "uno".into(),
            profiles: embedded_lab::desktop::board_labels(),
            wiring: false,
            canvas: Canvas::default(),
            sound: canvas::Buzzer::default(),
            monitor: Monitor::initial(false),
            export: None,
            dialog: None,
            notice: "Ready".into(),
            draft_due: None,
            closing: false,
            dev: false,
            ai_disabled: false,
            restart: false,

            undo_review: None,
            last_wiring: None,
        };
        if let Err(e) = app.restore_preferences() {
            app.ai_disabled = true;
            app.notice = format!("Preferences unavailable, AI disabled. {e}");
            eprintln!("{}", app.notice);
        }
        if app.ai_disabled {
            app.project.files.remove("AGENTS.md");
            app.clean = app.project.clone();
        } else {
            app.agent.limits.schedule_refresh();
        }
        if let Some(draft) = app.book.draft()? {
            app.install(draft)?;
            app.clean.files.clear();
            app.draft_due = None;
        }
        Ok(app)
    }
    fn restart(&mut self) {
        if !self.finish_fields() {
            return;
        }
        let saved =
            self.book.recoverable(self.dirty().then_some(&self.project)).and_then(|()| self.save_preferences());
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
    fn edited(&mut self) {
        self.draft_due = Some(Instant::now() + Duration::from_millis(700));
    }
    fn update_draft(&mut self, ctx: &Context) {
        if std::mem::take(&mut self.canvas.changed) {
            self.edited();
        }
        let Some(due) = self.draft_due else { return };
        let now = Instant::now();
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        self.draft_due = None;
        let result = self.book.recoverable(self.dirty().then_some(&self.project));
        self.report(result);
    }
    fn clear_cut(&mut self, name: &str) {
        if matches!(&self.file_clipboard, Some(FileClipboard::Cut(old)) if old == name) {
            self.file_clipboard = None;
        }
    }
    fn dirty(&self) -> bool {
        self.project != self.clean
    }
    fn stale(&self) -> bool {
        self.monitor.source.as_ref().is_some_and(|(p, b)| p != &self.project || b != &self.board)
    }
    fn report(&mut self, r: Result<()>) {
        if let Err(e) = r {
            self.notice = e.to_string();
        }
    }
    fn install(&mut self, p: Project) -> Result<()> {
        let standalone = p.standalone_only();
        self.canvas = p.check()?.map(Canvas::from_description).unwrap_or_default();
        self.canvas.standalone_only = standalone;
        self.file_clipboard = None;
        self.active = p.main();
        self.wiring = p.graph.is_some();
        if self.wiring {
            self.board = p
                .graph
                .as_ref()
                .and_then(|g| g["parts"]["uno"].as_str())
                .and_then(embedded_lab::desktop::wiring_board)
                .unwrap_or("uno")
                .into();
            self.panes.section = 0;
        } else {
            self.board.clone_from(&self.sketch_board);
            if self.panes.section == 0 {
                self.panes.section = 2;
            }
        }
        self.panes.clear_selection();
        self.panes.tabs = vec![self.active.clone()];
        let session = self.editor.session + 1;
        self.editor = Editor::default();
        self.editor.session = session;
        if self.project.graph != p.graph {
            self.last_wiring = None;
        }
        self.project = p;
        self.edited();
        self.undo_review = None;
        Ok(())
    }
    fn replace(&mut self, p: Project, saved: bool) -> Result<()> {
        self.install(p)?;
        self.last_wiring = None;
        self.saved = saved;
        self.clean = self.project.clone();
        self.reset_monitor(self.wiring);
        self.panes.reset_draft();
        self.agent.reset();
        self.draft_due = None;
        self.notice = "Ready".into();
        self.book.recoverable(None)
    }
    fn new_project(&mut self, kind: &str) {
        let mut project = Project::new_for(kind, Some(&self.board));
        if kind == "Analog"
            && let Some(board) = embedded_lab::desktop::wiring_kind(&self.board)
            && board.starts_with("AVR ")
            && let Some(graph) = &mut project.graph
        {
            graph["parts"]["uno"] = board.as_str().into();
            if embedded_lab::desktop::low_voltage(&board) {
                for wire in graph["wires"].as_array_mut().into_iter().flatten() {
                    for pin in wire.as_array_mut().into_iter().flatten() {
                        if pin == "uno.5V" {
                            *pin = "uno.3V3".into();
                        }
                    }
                }
            }
        }
        if kind == "Circuit"
            && let Some(g) = &mut project.graph
            && let Some(part) = embedded_lab::desktop::wiring_kind(&self.board)
        {
            g["parts"]["uno"] = part.into();
        }
        if self.ai_disabled {
            project.files.remove("AGENTS.md");
        }
        self.choose(project, false);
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
        if let Some(name) = as_new {
            let mut copy = self.project.clone();
            copy.rename(name.trim_end_matches(".ino"))?;
            self.book.save(&copy, None)?;
            if self.active == self.project.main() {
                self.active = copy.main();
            }
            for key in &mut self.panes.tabs {
                if key.ends_with(".ino") {
                    *key = copy.main();
                }
            }
            self.panes.clear_selection();
            self.project = copy;
        } else {
            self.book.save(&self.project, self.saved.then_some(&self.clean))?;
        }
        self.clean.clone_from(&self.project);
        self.saved = true;
        self.draft_due = None;
        self.notice = "Saved".into();
        self.book.recoverable(None)
    }
    fn finish_fields(&mut self) -> bool {
        self.project.graph.as_mut().is_none_or(|g| self.canvas.finish_fields(g))
    }
    fn ask_save(&mut self, copy: bool) {
        if !self.finish_fields() {
            return;
        }
        if copy || !self.saved {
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
            Ok(b) => {
                if !matches!(
                    b.requirement,
                    embedded_lab::desktop::Requirement::None | embedded_lab::desktop::Requirement::Esp
                ) {
                    let status = setup::Status::new(&self.book);
                    if !status.ready(b.requirement) {
                        self.dialog = Some(Dialog::Setup(Box::new(status)));
                        return;
                    }
                }
                if self.book.trusted(&self.project, &self.board) {
                    self.start_build(ctx, b)
                } else {
                    self.dialog = Some(Dialog::Build(b))
                }
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
    fn start_build(&mut self, ctx: &Context, snapshot: Snapshot) {
        let result = self.monitor.start(snapshot, ctx.clone());
        self.report(result);
    }
    fn matches_snapshot(&self, snapshot: &Snapshot) -> bool {
        self.board == snapshot.board && self.project == snapshot.project
    }
    fn shortcuts(&mut self, ctx: &Context) {
        let idle = !self.monitor.busy();
        let ctrl = |key, extra| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | extra, key));
        let plain = |key| ctrl(key, Modifiers::NONE);
        let shift = |key| ctrl(key, Modifiers::SHIFT);
        if idle && plain(Key::O) {
            self.open_menu()
        } else if plain(Key::Q) {
            self.quit(ctx)
        } else if shift(Key::Tab) {
            self.cycle(true)
        } else if plain(Key::Tab) {
            self.cycle(false)
        } else if !self.wiring && plain(Key::W) {
            self.close_tab()
        } else if shift(Key::E) {
            self.panes.files()
        } else if idle && ctrl(Key::N, Modifiers::ALT) {
            self.new_project("Circuit")
        } else if idle && shift(Key::N) {
            self.new_project("RGB")
        } else if idle && plain(Key::N) {
            self.new_project("Sketch")
        } else if shift(Key::S) {
            self.ask_save(true)
        } else if plain(Key::S) {
            self.ask_save(false)
        } else if ctx.input(|i| i.key_pressed(Key::F8)) {
            self.diagnostic()
        } else if idle && ctx.input(|i| i.key_pressed(Key::F5)) {
            self.ask_build(ctx, true, None)
        } else if idle && plain(Key::B) {
            self.ask_build(ctx, false, None)
        } else if ctx.input(|i| i.key_pressed(Key::Escape)) && !self.canvas.clear_inspection() {
            self.cancel_run()
        }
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
        let mut modal = Modal::new(Id::new("confirm"));
        match &dialog {
            Dialog::Close(_) => {
                modal = modal.frame(Frame::popup(&ctx.style()).inner_margin(14));
            }
            Dialog::Open(_) => {
                modal = modal.frame(Frame::popup(&ctx.style()).inner_margin(20).corner_radius(3));
            }
            Dialog::Build(_) | Dialog::Setup(_) => {
                modal = modal.frame(Frame::popup(&ctx.style()).inner_margin(22));
            }
            _ => {}
        }
        if modal.show(ctx, |ui| self.dialog_body(ui, &mut dialog)).inner {
            self.dialog = Some(dialog)
        }
    }
    fn close_dialog(&mut self, ui: &mut Ui, ctx: &Context, error: &mut Option<String>) -> bool {
        let dirty = self.dirty();
        let busy = self.monitor.busy() || self.agent.busy();
        ui.set_width(if dirty { 400. } else { 290. });
        ui.heading("Close SiFlux?");
        if dirty {
            ui.add(
                Label::new(
                    RichText::new(format!("Unsaved changes in {}", self.project.main())).color(theme::MUTED),
                )
                .wrap(),
            );
        }
        if busy {
            ui.colored_label(Color32::LIGHT_RED, "Active operations will be cancelled.");
        }
        if let Some(message) = error.as_deref() {
            ui.add_space(8.);
            ui.add(Label::new(RichText::new(message).size(12.5).color(Color32::LIGHT_RED)).wrap());
        }
        ui.add_space(6.);
        let (save, quit, cancel) = ui
            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                let save = (dirty || !self.saved) && ui.button("Save and quit").clicked();
                let quit = ui.button("Quit").on_hover_text("Quit SiFlux").clicked();
                let cancel = ui.button("Cancel").on_hover_text("Return to SiFlux (Esc)").clicked();
                (save, quit, cancel)
            })
            .inner;
        let result = if cancel {
            return false;
        } else if quit {
            self.book.recoverable(dirty.then_some(&self.project))
        } else if save {
            if !self.finish_fields() {
                self.notice = "Fix the invalid value before saving".into();
                *error = Some(self.notice.clone());
                return true;
            }
            if !self.saved {
                self.dialog = Some(Dialog::Save(self.project.name.clone(), true));
                return false;
            }
            self.save(None)
        } else {
            return !ctx.input(|i| i.key_pressed(Key::Escape));
        };
        if let Err(e) = result {
            self.notice = e.to_string();
            *error = Some(self.notice.clone());
            return true;
        }
        self.closing = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
        false
    }
    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        let mut keep = true;
        if !matches!(dialog, Dialog::Close(_) | Dialog::Open(_)) {
            ui.set_width(510.);
        }
        match dialog {
            Dialog::Close(error) => return self.close_dialog(ui, &ctx, error),
            Dialog::Info(title, body) => {
                ui.heading(*title);
                ui.label(*body);
                return !ui.button("OK").clicked() && !ctx.input(|i| i.key_pressed(Key::Escape));
            }
            Dialog::Sample => {
                let prefix =
                    if embedded_lab::desktop::check_pin(&self.board) == Some("GPIO13") { "GPIO" } else { "D" };
                ui.heading("Sample pins and UART");
                if self.project.standalone_only() {
                    ui.add(Label::new(crate::project::ESP_ADC_SIMULATION_LIMIT).wrap());
                }
                ui.label("Observe all pins or pulse a single wired contact during simulation.");
                let mut choice = ui.button("Observe only").clicked().then_some(0);
                ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                    for (id, input) in self.canvas.panel()["inputs"].as_object().into_iter().flatten() {
                        if let Some(n) = input["pin"].as_u64()
                            && ui.button(format!("Pulse {id} · {prefix}{n}")).clicked()
                        {
                            choice = Some(if n == 0 { embedded_lab::desktop::PULSE_D0 } else { n as u8 })
                        }
                    }
                });
                if let Some(pin) = choice {
                    self.ask_build(&ctx, true, Some(pin));
                    return false;
                }
            }
            Dialog::PasteCopy(name, text) => {
                ui.heading("Paste file as");
                ui.label("New file name (.h or .cpp)");
                ui.text_edit_singleline(name);
                if ui.button("Paste").clicked() {
                    match self.project.with_copy(name, text) {
                        Err(e) => self.notice = e.to_string(),
                        Ok(next) => {
                            self.project = next;
                            self.panes.clear_selection();
                            self.active.clone_from(name);
                            self.wiring = false;
                            self.editor.session += 1;
                            self.edited();
                            keep = false;
                        }
                    }
                }
            }
            Dialog::FileName(original, name) => {
                let rename = original.is_some();
                ui.heading(if rename { "Rename file" } else { "Add file" });
                ui.label(if rename || self.ai_disabled {
                    "File name (.h or .cpp)"
                } else {
                    "File name (.h, .cpp or AGENTS.md)"
                });
                ui.text_edit_singleline(name);
                if ui.button(if rename { "Rename" } else { "Add" }).clicked() {
                    match self.project.with_file_name(original.as_deref(), name) {
                        Err(e) => self.notice = e.to_string(),
                        Ok(new) => {
                            self.panes.clear_selection();
                            self.project = new;
                            self.edited();
                            if let Some(old) = original {
                                self.clear_cut(old);
                                for tab in &mut self.panes.tabs {
                                    if tab == old {
                                        tab.clone_from(name);
                                    }
                                }
                                if self.active == *old {
                                    self.active.clone_from(name);
                                }
                            } else {
                                self.active.clone_from(name);
                                self.wiring = false;
                            }
                            self.editor.session += 1;
                            keep = false;
                        }
                    }
                }
            }
            Dialog::History(history) => return history.show(ui),
            Dialog::Setup(status) => return status.show(ui),
            Dialog::Open(picker) => return picker.show(ui, self),
            Dialog::Save(name, close_after) => {
                ui.heading(if *close_after { "Save project" } else { "Save a new sketch" });
                if *close_after {
                    ui.label("Choose a name, save the project and quit SiFlux.");
                }
                ui.text_edit_singleline(name);
                let label = if *close_after { "Save and quit" } else { "Save copy" };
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
                    self.panes.clear_selection();
                    self.clear_cut(name);
                    self.project.files.remove(name);
                    self.panes.tabs.retain(|tab| tab != name);
                    self.edited();
                    if self.active == *name {
                        self.active = self.project.main();
                    }
                    keep = false;
                }
            }
            Dialog::Preferences { dev, ai_disabled } => {
                ui.heading("Preferences");
                ui.checkbox(ai_disabled, "Disable AI features");
                ui.label("Stops Codex and usage checks, clears chat and unsent messages, and hides AI controls. Existing project files stay unchanged.");
                ui.separator();
                ui.label("Dev version");
                ui.checkbox(dev, "Enable dev version");
                ui.add(
                    Label::new(
                        "Adds a Dev menu in the top bar with sample visual previews and Restart app. Rebuild the local binary, then restart to load it.",
                    )
                    .wrap(),
                );
                if ui.button("Apply").clicked() {
                    match self.apply_preferences(*dev, *ai_disabled) {
                        Ok(()) => {
                            self.notice = "Ready".into();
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
            Dialog::Build(snapshot) => {
                if !self.matches_snapshot(snapshot) {
                    self.notice = "Snapshot changed. Review the new request.".into();
                    return false;
                }
                ui.spacing_mut().item_spacing = vec2(12., 9.);
                ui.heading("Do you trust this project?");
                ui.label("Build tools run locally without a sandbox.");
                ui.add_space(6.);
                ui.label(format!("Board: {}", self.board));
                ui.strong(if snapshot.project.standalone_only() {
                    "Build only · standalone project"
                } else if snapshot.requirement == embedded_lab::desktop::Requirement::Esp && snapshot.simulate {
                    if snapshot.board == "esp32s2" {
                        "Simulate GPIO registers · S2 prototype with S3 CPU model"
                    } else {
                        "Simulate GPIO registers in QEMU (experimental)"
                    }
                } else if snapshot.probing {
                    "Build and sample GPIO / UART"
                } else if snapshot.simulate && snapshot.board == "esp32s2" {
                    "Check GPIO13 in the experimental S2 prototype (S3 CPU model, limited peripherals)"
                } else if snapshot.simulate && embedded_lab::desktop::check_pin(&snapshot.board) == Some("GPIO13")
                {
                    "Build and check GPIO13 registers in QEMU (experimental)"
                } else if snapshot.simulate {
                    "Build and simulate"
                } else {
                    "Build only"
                });
                if snapshot.project.standalone_only() {
                    ui.add(Label::new(crate::project::ESP_ADC_SIMULATION_LIMIT).wrap());
                }
                ScrollArea::both().max_height(305.).show(ui, |ui| {
                    for (name, _) in snapshot.project.firmware() {
                        ui.colored_label(TEAL, name);
                    }
                    if snapshot.simulate
                        && let Some(graph) = &snapshot.project.graph
                    {
                        ui.monospace(format!("{graph:#}"));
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
                        self.start_build(&ctx, snapshot.clone());
                        keep = false;
                    }
                });
            }
            Dialog::Proposal(reply) => {
                ui.heading("Local project proposal");
                ui.label("Paste a project reply as JSON. Only existing firmware and wiring may change.");
                ui.label("No data is sent and tools stay off.");
                ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                    ui.add(TextEdit::multiline(reply).char_limit(1_000_000).code_editor().desired_rows(9));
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
            Dialog::Preview(_) | Dialog::CircuitDiff => {
                let size = (ctx.content_rect().size() - vec2(64., 64.)).min(vec2(1500., 960.));
                ui.set_width(size.x);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let open = if let Dialog::Preview(preview) = dialog {
                    preview.show(&mut theme::pane(ui, rect, "dev-preview"))
                } else {
                    self.last_wiring.as_mut().is_some_and(|r| r.show_read_only(ui, rect, "Last circuit diff"))
                };
                return open && !ctx.input(|i| i.key_pressed(Key::Escape));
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
                    match self.install(next.clone()) {
                        Ok(()) => {
                            self.undo_review = Some((base.clone(), next.clone()));
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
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
        if let Some(job) = self.export.take() {
            let _ = job.join();
        }
        if let Err(e) = self.save_preferences() {
            eprintln!("Could not save SiFlux preferences. {e}");
        }
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let running = self.monitor.busy();
        let first = !self.monitor.analyzer.available();
        self.monitor.poll(ctx);
        if first && self.monitor.analyzer.available() {
            self.monitor.analyzer.prioritize(&self.board, &self.panes.layout.pins.watch);
        }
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
        if !self.closing && ctx.input(|i| i.viewport().close_requested()) && (self.dirty() || self.monitor.busy())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Close(None));
        }
        self.poll_agent(ctx);
        if self.dialog.is_none() && self.agent.pending.is_none() {
            self.shortcuts(ctx);
        }
        self.layout(ctx);
        self.dialog(ctx);
        if self.closing {
            return;
        }
        if std::mem::take(&mut self.restart) {
            self.restart();
        }
        self.update_draft(ctx);
    }
}

#[cfg(test)]
mod tests;
