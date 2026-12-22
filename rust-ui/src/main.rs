mod agent;
mod board_picker;
mod bridge;
mod canvas;
mod catalog;
mod chats;
mod chrome;
mod cli;
mod client;
mod codex;
mod diff;
mod editor;
mod folder;
mod history;
mod http;
mod keys;
mod libraries;
mod limits;
mod llm;
mod mcp;
mod picker;
#[cfg(target_os = "linux")]
mod ports;
mod preferences;
mod preview;
mod project;
mod provider;
mod route;
mod run;
#[cfg(target_os = "linux")]
mod serial_port;
mod setup;
mod store;
mod symbol;
mod theme;
#[cfg(target_os = "linux")]
mod upload;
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

fn main() -> std::process::ExitCode {
    // The stdio MCP server for external clients. It never opens a window.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "mcp") {
        return mcp::main();
    }
    match desktop() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("SiFlux failed: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn desktop() -> eframe::Result {
    let mut app = App::new(Book::from_env()).map_err(|e| eframe::Error::AppCreation(e.to_string().into()))?;
    let opts = eframe::NativeOptions {
        // Hidden workspaces can withhold frame callbacks while the UI
        // thread needs to answer compositor pings. Match winit's selection.
        #[cfg(target_os = "linux")]
        vsync: !["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|key| std::env::var(key).is_ok_and(|value| !value.is_empty())),
        viewport: ViewportBuilder::default()
            .with_app_id("siflux")
            .with_inner_size(app.panes.layout.window)
            .with_min_inner_size([840., 550.]),
        ..Default::default()
    };
    eframe::run_native(
        "SiFlux",
        opts,
        Box::new(move |cc| {
            theme::setup(&cc.egui_ctx);
            #[cfg(target_os = "linux")]
            if let Ok(root) = setup::tools() {
                app.check_upload_recovery(root, cc.egui_ctx.clone());
            }
            let status = setup::Status::new(&app.book);
            if !status.ready(embedded_lab::desktop::Requirement::Analog) {
                if !app.dirty() && app.dialog.is_none() {
                    app.dialog = Some(Dialog::Setup(Box::new(status)));
                } else {
                    app.notice = "Check AVR simulator compatibility in Tools → Simulator setup".into();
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
            Self::Cut(name) => Dialog::rename_file(name),
            Self::Copy(name, text) => Dialog::PasteCopy(name.clone(), text.clone()),
        }
    }
}

enum Dialog {
    PasteCopy(String, String),
    Sample,
    Info(&'static str, &'static str),
    FileName {
        original: Option<String>,
        name: String,
        error: String,
        focus: bool,
    },
    Save(String, bool),
    Open(Box<picker::Picker>),
    Board(board_picker::Picker),
    Setup(Box<setup::Status>),
    History(history::History),
    #[cfg(target_os = "linux")]
    Ports(ports::Ports),
    #[cfg(target_os = "linux")]
    SerialConnect(Box<serial_port::Flow>),
    #[cfg(target_os = "linux")]
    Upload(Box<upload::Flow>),
    #[cfg(target_os = "linux")]
    InterruptedUpload(embedded_lab::desktop::ports::upload::Interrupted),
    Replace(Project, bool),
    Close(Option<String>),
    Build(Snapshot, Option<String>),
    Proposal(String),
    CircuitDiff,
    Review(Project, Project, String),
    Delete(String),
    /// Typing into an original library file: make it editable first.
    EditLibrary {
        key: String,
        text: String,
        quiet: bool,
    },
    RemoveLibrary(String),
    RevertLibrary(String),
    /// A library folder or archive that needs a look before it is added.
    ConfirmLibrary {
        path: std::path::PathBuf,
        questions: Vec<String>,
    },
    /// Verified catalog downloads that need a look before they are added.
    ConfirmDownload(catalog::Fetched),
    Preferences {
        dev: bool,
        ai_disabled: bool,
        save_chats: bool,
        confirm_hardware: bool,
        bridge: bool,
    },
    /// An MCP client asks to work with the open project.
    BridgeAccess {
        connection: u64,
        client: String,
    },
    Preview(Box<preview::Preview>),
    ApiKey {
        provider: provider::Provider,
        key: zeroize::Zeroizing<String>,
        remember: bool,
        error: String,
    },
}

impl Dialog {
    fn new_file() -> Self {
        Self::FileName { original: None, name: String::new(), error: String::new(), focus: true }
    }
    fn rename_file(name: &str) -> Self {
        Self::FileName { original: Some(name.into()), name: name.into(), error: String::new(), focus: true }
    }
}

struct App {
    panes: chrome::Panes,
    agent: agent::Agent,
    chats: chats::Pane,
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
    #[cfg(target_os = "linux")]
    recovery: Option<upload::Recovery>,
    #[cfg(target_os = "linux")]
    selected_port: Option<embedded_lab::desktop::ports::Port>,
    /// Toolbar destination: the USB board on `selected_port` instead of the simulator.
    #[cfg(target_os = "linux")]
    on_board: bool,
    #[cfg(target_os = "linux")]
    port_popover: Option<ports::Watch>,
    #[cfg(target_os = "linux")]
    upload: Option<upload::InlineUpload>,
    #[cfg(target_os = "linux")]
    serial_connect: Option<serial_port::QuickConnect>,
    notice: String,
    draft_due: Option<Instant>,
    closing: bool,
    dev: bool,
    ai_disabled: bool,
    save_chats: bool,
    confirm_hardware: bool,
    restart: bool,

    undo_review: Option<(Project, Project)>,
    last_wiring: Option<Box<canvas::Review>>,
    bridge: bridge::Bridge,
    libraries: libraries::Pane,
    catalog: catalog::Pane,
}

impl App {
    fn new(book: Result<Book>) -> Result<Self> {
        let book = book?;
        let project = Project::new("Sketch");
        let mut app = Self {
            panes: Default::default(),
            agent: Default::default(),
            chats: Default::default(),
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
            #[cfg(target_os = "linux")]
            recovery: None,
            #[cfg(target_os = "linux")]
            selected_port: None,
            #[cfg(target_os = "linux")]
            on_board: false,
            #[cfg(target_os = "linux")]
            port_popover: None,
            #[cfg(target_os = "linux")]
            upload: None,
            #[cfg(target_os = "linux")]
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
            last_wiring: None,
            bridge: Default::default(),
            libraries: Default::default(),
            catalog: Default::default(),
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
            if let Err(e) = app.agent.keys.load(&app.book) {
                app.notice = format!("Saved API keys unavailable. {e}");
            }
        }
        if let Some(draft) = app.book.draft()? {
            app.install(draft)?;
            app.clean.files.clear();
            app.draft_due = None;
            if let Err(e) = app.chats.draft_recovered(&app.book, &app.project) {
                app.notice = format!("Earlier chats unavailable. {e}");
            }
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
        self.libraries.revision += 1;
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
        // A download belongs to the project it was started in.
        self.catalog.cancel();
        self.last_wiring = None;
        self.saved = saved;
        self.clean = self.project.clone();
        self.reset_monitor(self.wiring);
        self.panes.reset_draft();
        self.agent.reset();
        self.chats.project_opened(&self.project, saved);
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
        self.move_chats();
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
        let snapshot = self.project.snapshot(&self.board, simulate, probe);
        self.begin_snapshot(ctx, snapshot);
    }
    fn ask_build_live(&mut self, ctx: &Context) {
        if !self.finish_fields() {
            return;
        }
        let snapshot = self.project.snapshot_live(&self.board);
        self.begin_snapshot(ctx, snapshot);
    }
    fn begin_snapshot(&mut self, ctx: &Context, snapshot: Result<Snapshot>) {
        match snapshot {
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
                self.approve_build(ctx, b)
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
    fn approve_build(&mut self, ctx: &Context, snapshot: Snapshot) {
        if self.book.trusted(&self.project, &self.board) {
            self.start_build(ctx, snapshot)
        } else {
            self.dialog = Some(Dialog::Build(snapshot, None))
        }
    }
    #[cfg(not(target_os = "linux"))]
    fn upload_busy(&self) -> bool {
        false
    }
    fn start_build(&mut self, ctx: &Context, snapshot: Snapshot) {
        #[cfg(target_os = "linux")]
        let for_upload = snapshot.for_upload;
        let result = self.monitor.start(snapshot, ctx.clone());
        #[cfg(target_os = "linux")]
        if for_upload && result.is_ok() {
            self.monitor.show = true;
            self.monitor.tab = 0;
            self.upload = Some(upload::InlineUpload::Building);
        }
        self.report(result);
    }
    /// Points Run and the Serial monitor at the simulator, releasing any USB serial session.
    fn use_simulator(&mut self) {
        #[cfg(target_os = "linux")]
        if std::mem::take(&mut self.on_board) && self.monitor.release_physical() {
            self.notice = "Released USB serial port · running in the simulator".into();
        }
    }
    fn matches_snapshot(&self, snapshot: &Snapshot) -> bool {
        self.board == snapshot.board && self.project == snapshot.project
    }
    fn shortcuts(&mut self, ctx: &Context) {
        let idle = !self.monitor.busy();
        let ctrl = |key, extra| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | extra, key));
        let plain = |key| ctrl(key, Modifiers::NONE);
        let shift = |key| ctrl(key, Modifiers::SHIFT);
        #[cfg(target_os = "linux")]
        if idle && plain(Key::U) {
            self.on_board = true;
            self.ask_upload(ctx);
            return;
        }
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
        } else if shift(Key::I) {
            self.open_libraries(None);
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
        } else if idle && ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F5)) {
            self.use_simulator();
            self.ask_build(ctx, true, None)
        } else if idle && ctx.input(|i| i.key_pressed(Key::F5)) {
            self.use_simulator();
            self.ask_build_live(ctx)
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
                modal = modal.frame(
                    Frame::popup(&ctx.style())
                        .inner_margin(Margin::symmetric(16, 16))
                        .corner_radius(4)
                        .fill(theme::PANEL)
                        .stroke(theme::SEP),
                );
            }
            Dialog::FileName { .. } | Dialog::Build(..) | Dialog::Setup(_) | Dialog::Board(_) => {
                modal = modal.frame(
                    Frame::popup(&ctx.style())
                        .inner_margin(0)
                        .corner_radius(4)
                        .fill(theme::PANEL)
                        .stroke(theme::SEP),
                );
            }
            #[cfg(target_os = "linux")]
            Dialog::Ports(_) | Dialog::SerialConnect(_) | Dialog::Upload(_) | Dialog::InterruptedUpload(_) => {
                modal = modal.frame(
                    Frame::popup(&ctx.style())
                        .inner_margin(0)
                        .corner_radius(4)
                        .fill(theme::PANEL)
                        .stroke(theme::SEP),
                );
            }
            Dialog::Open(_) => {
                modal = modal.frame(Frame::popup(&ctx.style()).inner_margin(20).corner_radius(3));
            }
            _ => {}
        }
        if modal.show(ctx, |ui| self.dialog_body(ui, &mut dialog)).inner {
            self.dialog = Some(dialog)
        } else if matches!(dialog, Dialog::ApiKey { .. }) {
            // Undo history in the text field state would otherwise keep key copies.
            ctx.data_mut(|data| data.remove::<eframe::egui::text_edit::TextEditState>(Id::new("api-key")));
        }
    }
    fn dialog_button(ui: &mut Ui, label: &str, width: f32, primary: bool, color: Color32) -> Response {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = if primary { theme::BORDER } else { theme::rgb(0x222326) };
        widgets.hovered.weak_bg_fill = theme::rgb(if primary { 0x46484c } else { 0x292a2d });
        widgets.hovered.expansion = 0.;
        let button = Button::new(RichText::new(label).color(color)).corner_radius(2);
        ui.add_sized([width, 30.], button)
    }
    fn close_dialog(&mut self, ui: &mut Ui, ctx: &Context, error: &mut Option<String>) -> bool {
        let dirty = self.dirty();
        let busy = self.monitor.busy() || self.agent.busy();
        use theme::{INK, MUTED, rgb};
        let offer_save = dirty || !self.saved;
        ui.set_width(if offer_save || busy || error.is_some() { 402. } else { 260. });
        ui.spacing_mut().item_spacing = vec2(8., 8.);
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(vec2(19., 18.), Sense::hover());
            let at = |x, y| icon.min + vec2(x, y);
            let p = ui.painter();
            let stroke = Stroke::new(1.4_f32, MUTED);
            if offer_save {
                p.add(Shape::closed_line(
                    vec![at(2., 2.), at(13., 2.), at(16., 5.), at(16., 16.), at(2., 16.)],
                    stroke,
                ));
                p.add(Shape::line(vec![at(6., 2.), at(6., 7.), at(12., 7.), at(12., 2.)], stroke));
                p.add(Shape::line(vec![at(5., 16.), at(5., 10.), at(13., 10.), at(13., 16.)], stroke));
            } else {
                p.add(Shape::line(vec![at(9., 2.), at(2., 2.), at(2., 16.), at(9., 16.)], stroke));
                p.line_segment([at(6., 9.), at(16., 9.)], stroke);
                p.add(Shape::line(vec![at(12., 5.), at(16., 9.), at(12., 13.)], stroke));
            }
            let title = if offer_save { "Save changes before quitting?" } else { "Quit SiFlux?" };
            ui.label(RichText::new(title).size(14.).color(INK));
        });
        if offer_save || busy || error.is_some() {
            Frame::NONE.inner_margin(Margin { left: 27, ..Default::default() }).show(ui, |ui| {
                if offer_save {
                    let status = if dirty { "has unsaved changes." } else { "hasn't been saved yet." };
                    ui.add(
                        Label::new(RichText::new(format!("{} {status}", self.project.main())).color(MUTED)).wrap(),
                    );
                }
                if busy {
                    ui.colored_label(Color32::LIGHT_RED, "Active operations will be cancelled.");
                }
                if let Some(message) = error.as_deref() {
                    ui.add(Label::new(RichText::new(message).size(12.5).color(Color32::LIGHT_RED)).wrap());
                }
            });
        }
        ui.add_space(11.);
        let (save, quit, cancel) = ui
            .horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let save = offer_save && Self::dialog_button(ui, "Save and quit", 125., true, INK).clicked();
                    let quit =
                        if offer_save {
                            Self::dialog_button(ui, "Don’t save", 102., false, rgb(0xd8b3ae)).on_hover_text(
                                if dirty { "Quit and keep a recovery draft" } else { "Quit without saving" },
                            )
                        } else {
                            Self::dialog_button(ui, "Quit", 73., true, INK)
                        }
                        .clicked();
                    let cancel = Self::dialog_button(ui, "Cancel", 73., false, MUTED)
                        .on_hover_text("Return to SiFlux (Esc)")
                        .clicked();
                    (save, quit, cancel)
                })
                .inner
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
    fn file_name_dialog(
        &mut self,
        ui: &mut Ui,
        original: Option<&str>,
        name: &mut String,
        error: &mut String,
        focus: &mut bool,
    ) -> bool {
        use theme::{INK, MUTED, SEP, rgb, text};
        let rename = original.is_some();
        ui.set_width(408.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 39.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(header, CornerRadius { nw: 3, ne: 3, ..Default::default() }, rgb(0x1e1f22));
        p.hline(header.x_range(), header.bottom() - 0.5, SEP);
        let at = |x: f32, y| header.left_center() + vec2(14. + x, y);
        let stroke = Stroke::new(1.35_f32, MUTED);
        p.add(Shape::closed_line(
            vec![at(2., -7.5), at(9., -7.5), at(14., -2.5), at(14., 7.5), at(2., 7.5)],
            stroke,
        ));
        p.add(Shape::line(vec![at(9., -7.5), at(9., -2.5), at(14., -2.5)], stroke));
        p.line_segment([at(5., 2.), at(11., 2.)], stroke);
        if rename {
            p.line_segment([at(5., 5.), at(11., 5.)], stroke);
        } else {
            p.line_segment([at(8., -1.), at(8., 5.)], stroke);
        }
        text(p, at(26., 0.), Align2::LEFT_CENTER, if rename { "Rename file" } else { "New file" }, 13., INK);

        Frame::NONE
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(380.);
                let background = ui.painter().add(Shape::Noop);
                let field = ui.add(
                    TextEdit::singleline(name)
                        .frame(false)
                        .hint_text("File name")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 10))
                        .char_limit(256),
                );
                if std::mem::take(focus) {
                    field.request_focus();
                }
                if field.changed() {
                    error.clear();
                }
                let border = if !error.is_empty() {
                    rgb(0xcf7976)
                } else if field.has_focus() {
                    rgb(0x86898f)
                } else {
                    rgb(0x67696e)
                };
                ui.painter().set(
                    background,
                    epaint::RectShape::new(
                        field.rect,
                        2.,
                        theme::FIELD,
                        Stroke::new(1_f32, border),
                        StrokeKind::Inside,
                    ),
                );
                if !error.is_empty() {
                    ui.add_space(7.);
                    ui.add(Label::new(RichText::new(error.as_str()).size(12.).color(rgb(0xff9794))).wrap());
                }
                ui.add_space(12.);
                let (submit, cancel) = ui
                    .horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let action = if rename { "Rename" } else { "Create" };
                            let submit = Self::dialog_button(ui, action, 73., true, INK).clicked();
                            let cancel = Self::dialog_button(ui, "Cancel", 73., false, MUTED).clicked();
                            (submit, cancel)
                        })
                        .inner
                    })
                    .inner;
                if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
                    return false;
                }
                if !(submit || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    return true;
                }
                let result = if name.is_empty() {
                    Err("Enter a file name.".into())
                } else {
                    self.project.with_file_name(original, name)
                };
                match result {
                    Err(e) => {
                        *error = e.to_string();
                        field.request_focus();
                        true
                    }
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
                            if self.active == old {
                                self.active.clone_from(name);
                            }
                        } else {
                            self.active.clone_from(name);
                            self.wiring = false;
                        }
                        self.editor.session += 1;
                        false
                    }
                }
            })
            .inner
    }
    fn build_dialog(&mut self, ui: &mut Ui, snapshot: &Snapshot, error: &mut Option<String>) -> bool {
        use theme::{INK, MUTED, SEP, rgb, text};
        if !self.matches_snapshot(snapshot) {
            self.notice = "Snapshot changed. Review the new request.".into();
            return false;
        }
        let operation = if snapshot.project.standalone_only() {
            "Build only · standalone project"
        } else if snapshot.live && snapshot.project.graph.is_none() {
            match embedded_lab::desktop::esp_uart_mode(&snapshot.board) {
                Some(embedded_lab::desktop::EspUartMode::TxOnly) => {
                    "Run live in QEMU · S2 prototype (UART TX only)"
                }
                Some(embedded_lab::desktop::EspUartMode::BidirectionalFifoFull) => {
                    "Run live in QEMU · bidirectional UART0 (FIFO-full RX)"
                }
                Some(embedded_lab::desktop::EspUartMode::Bidirectional) => {
                    "Run live in QEMU · bidirectional UART0"
                }
                None => "Run live in simavr · interactive UART",
            }
        } else if snapshot.requirement == embedded_lab::desktop::Requirement::Esp && snapshot.simulate {
            if snapshot.board == "esp32s2" {
                "Simulate GPIO & UART TX · S2 prototype with S3 CPU model"
            } else {
                "Simulate GPIO & bidirectional UART in QEMU"
            }
        } else if snapshot.probing {
            "Build and sample GPIO / UART"
        } else if snapshot.simulate && snapshot.board == "esp32s2" {
            "Check GPIO13 in the experimental S2 prototype (S3 CPU model, limited peripherals)"
        } else if snapshot.simulate && embedded_lab::desktop::check_pin(&snapshot.board) == Some("GPIO13") {
            "Build and check GPIO13 registers in QEMU (experimental)"
        } else if snapshot.simulate {
            "Build and simulate"
        } else {
            "Build only"
        };
        #[cfg(target_os = "linux")]
        let operation = if snapshot.for_upload { "Build for upload review" } else { operation };
        ui.set_width(496.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let (header, _) = ui.allocate_exact_size(vec2(496., 41.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(header, CornerRadius { nw: 3, ne: 3, ..Default::default() }, rgb(0x1e1f22));
        p.hline(header.x_range(), header.bottom() - 0.5, SEP);
        let at = |x, y| header.min + vec2(x, y);
        let stroke = Stroke::new(1.35_f32, MUTED);
        p.add(Shape::closed_line(
            vec![
                at(25., 13.),
                at(32., 15.5),
                at(32., 20.),
                at(31., 23.5),
                at(28., 26.5),
                at(25., 28.),
                at(22., 26.5),
                at(19., 23.5),
                at(18., 20.),
                at(18., 15.5),
            ],
            stroke,
        ));
        p.add(Shape::line(vec![at(22., 20.), at(24., 22.), at(28., 18.)], stroke));
        text(p, at(43., 20.5), Align2::LEFT_CENTER, "Trust this project?", 14., INK);
        let (cancel, remember, once) = Frame::NONE
            .inner_margin(Margin::symmetric(16, 15))
            .show(ui, |ui| {
                ui.set_width(464.);
                let main = snapshot.project.main();
                let board = format!("Board · {}", snapshot.board);
                let width =
                    |s: &str, size| ui.painter().layout_no_wrap(s.into(), FontId::monospace(size), INK).size().x;
                let inline =
                    width(&main, 13.) + width(&board, 12.) + width(operation, 13.) + 24. <= ui.available_width();
                ui.horizontal(|ui| {
                    ui.colored_label(TEAL, &main);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if inline {
                            ui.colored_label(INK, operation);
                            ui.label(RichText::new("·").size(12.).color(MUTED));
                        }
                        ui.label(RichText::new(board).size(12.).color(MUTED));
                    });
                });
                if !inline {
                    ui.add_space(5.);
                    ui.add(Label::new(RichText::new(operation).color(INK)).wrap());
                }
                let graph = snapshot.project.graph.as_ref().filter(|_| snapshot.simulate);
                let mut files = snapshot.project.firmware().filter(|(name, _)| **name != main).peekable();
                let libraries = &snapshot.project.libraries;
                if files.peek().is_some() || graph.is_some() || !libraries.is_empty() {
                    ui.add_space(6.);
                    ScrollArea::both().max_height(220.).auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        for (name, _) in files {
                            ui.colored_label(TEAL, name);
                        }
                        for library in libraries {
                            let state = if library.edited.is_some() { "edited copy" } else { "original" };
                            ui.horizontal(|ui| {
                                ui.colored_label(TEAL, format!("libraries/{}", library.dir));
                                ui.label(RichText::new(format!("{} · {state}", library.label())).color(MUTED));
                            });
                        }
                        if let Some(graph) = graph {
                            ui.monospace(format!("{graph:#}"));
                        }
                    });
                }
                if !snapshot.warnings.is_empty() {
                    ui.add_space(6.);
                    ui.colored_label(theme::AMBER, "Review library includes before trusting:");
                    ScrollArea::vertical().id_salt("library-warnings").max_height(120.).show(ui, |ui| {
                        for warning in &snapshot.warnings {
                            ui.add(Label::new(RichText::new(warning).size(12.).color(INK)).wrap());
                        }
                    });
                }
                if snapshot.project.standalone_only() {
                    ui.add_space(6.);
                    ui.add(Label::new(crate::project::ESP_ADC_SIMULATION_LIMIT).wrap());
                }
                ui.add_space(12.);
                ui.horizontal(|ui| {
                    let amber = theme::AMBER;
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
                    let at = |x, y| icon.min + vec2(x, y);
                    let stroke = Stroke::new(1.35_f32, amber);
                    ui.painter().add(Shape::closed_line(vec![at(9., 2.), at(17., 16.), at(1., 16.)], stroke));
                    ui.painter().line_segment([at(9., 6.), at(9., 11.)], stroke);
                    ui.painter().circle_filled(at(9., 13.5), 0.85, amber);
                    ui.label(RichText::new("Build tools run locally without a sandbox.").size(12.).color(amber));
                });
                ui.add_space(15.);
                ui.label(
                    RichText::new("Saved trust applies only to this version and board.").size(12.).color(MUTED),
                );
                if let Some(message) = error.as_deref() {
                    ui.add_space(7.);
                    ui.add(Label::new(RichText::new(message).color(Color32::LIGHT_RED)).wrap());
                }
                ui.add_space(16.);
                let (remember, once) = if snapshot.simulate || snapshot.probing {
                    ("Trust and run", "Run once")
                } else {
                    ("Trust and build", "Build once")
                };
                ui.horizontal(|ui| {
                    let cancel = Self::dialog_button(ui, "Cancel", 73., false, MUTED).clicked();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let once = Self::dialog_button(ui, once, 102., true, INK).clicked();
                        let remember = Self::dialog_button(ui, remember, 141., false, MUTED).clicked();
                        (cancel, remember, once)
                    })
                    .inner
                })
                .inner
            })
            .inner;
        if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        if !remember && !once {
            return true;
        }
        if remember && let Err(e) = self.book.trust(&snapshot.project, &snapshot.board) {
            *error = Some(format!("Could not save trust. {e}"));
            ui.ctx().request_repaint();
            return true;
        }
        self.start_build(ui.ctx(), snapshot.clone());
        false
    }
    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        let mut keep = true;
        if !matches!(
            dialog,
            Dialog::Close(_)
                | Dialog::Open(_)
                | Dialog::FileName { .. }
                | Dialog::Build(..)
                | Dialog::Setup(_)
                | Dialog::Board(_)
        ) && {
            #[cfg(target_os = "linux")]
            {
                !matches!(
                    dialog,
                    Dialog::Ports(_) | Dialog::SerialConnect(_) | Dialog::Upload(_) | Dialog::InterruptedUpload(_)
                )
            }
            #[cfg(not(target_os = "linux"))]
            {
                true
            }
        } {
            ui.set_width(510.);
        }
        match dialog {
            Dialog::Close(error) => return self.close_dialog(ui, &ctx, error),
            Dialog::EditLibrary { .. }
            | Dialog::RemoveLibrary(_)
            | Dialog::RevertLibrary(_)
            | Dialog::ConfirmDownload(_)
            | Dialog::ConfirmLibrary { .. } => return self.library_dialog(ui, dialog),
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
            Dialog::FileName { original, name, error, focus } => {
                return self.file_name_dialog(ui, original.as_deref(), name, error, focus);
            }
            Dialog::History(history) => return history.show(ui),
            #[cfg(target_os = "linux")]
            Dialog::Ports(ports) => {
                let before = self.selected_port.clone();
                let open = ports.show(ui, &mut self.selected_port);
                if self.selected_port != before {
                    if self.selected_port.is_some() {
                        self.on_board = true;
                    } else {
                        self.use_simulator();
                    }
                }
                return open;
            }
            #[cfg(target_os = "linux")]
            Dialog::SerialConnect(flow) => return flow.show(ui, self),
            #[cfg(target_os = "linux")]
            Dialog::Upload(flow) => return flow.show(ui, self),
            #[cfg(target_os = "linux")]
            Dialog::InterruptedUpload(attempt) => {
                let width = 508.;
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                ports::modal_header(ui, width, "Upload interrupted", None, ports::HeaderIcon::Warning);
                return Frame::NONE
                    .inner_margin(Margin::symmetric(16, 14))
                    .show(ui, |ui| {
                        ui.set_width(width - 32.);
                        ui.spacing_mut().item_spacing = vec2(8., 10.);
                        ui.label("Firmware state is uncertain. SiFlux removed the temporary upload files. No upload was retried.");
                        ui.label(
                            RichText::new("Refresh USB ports and identify the board again. Review a known-good build and all flash regions before approving a new upload.")
                                .color(theme::MUTED),
                        );
                        ui.add_space(4.);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ports::action_button(ui, "Acknowledge", true, true).clicked() {
                                    if attempt.acknowledge().is_err() {
                                        self.notice =
                                            "Could not clear the upload warning. Close other SiFlux jobs and restart."
                                                .into();
                                    }
                                    return false;
                                }
                                true
                            })
                            .inner
                        })
                        .inner
                    })
                    .inner;
            }
            Dialog::Setup(status) => return status.show(ui),
            Dialog::Board(picker) => return picker.show(ui, self),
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
            Dialog::BridgeAccess { connection, client } => {
                let connection = *connection;
                ui.heading("Allow MCP client?");
                ui.add(
                    Label::new(format!(
                        "“{client}” (name reported by the client) asks to read “{}”: its board, firmware files and \
                         wiring. Its AI provider receives that data. It can propose changes, which open here for \
                         review. Nothing changes without your approval, and it cannot build, run or upload.",
                        self.project.name
                    ))
                    .wrap(),
                );
                ui.label("Access lasts until the client disconnects or another project opens.");
                ui.horizontal(|ui| {
                    if ui.button("Allow").clicked() {
                        self.decide_bridge(connection, true);
                        keep = false;
                    }
                    if ui.button("Deny").clicked() {
                        self.decide_bridge(connection, false);
                        keep = false;
                    }
                });
            }
            Dialog::Preferences { dev, ai_disabled, save_chats, confirm_hardware, bridge } => {
                ui.heading("Preferences");
                ui.checkbox(ai_disabled, "Disable AI features");
                ui.label("Stops assistant requests and usage checks, clears the open chat and unsent messages, and hides AI controls. Saved chats and project files stay unchanged.");
                ui.add_enabled_ui(!*ai_disabled, |ui| {
                    ui.checkbox(save_chats, "Save chats on this computer");
                    ui.add(
                        Label::new(format!(
                            "Keeps the last {} chats of each project, plus pinned ones, as plain text in your private sketchbook. Never inside the project. Turning this off leaves saved chats in place.",
                            store::chats::LIMIT
                        ))
                        .wrap(),
                    );
                    ui.checkbox(bridge, "MCP bridge for external clients");
                    ui.add(
                        Label::new(
                            "Lets Claude Desktop, Cursor and other MCP clients run `siflux mcp` to read the open project after you allow each connection, and send changes for review here. Only your user account can connect, through a private socket. No builds, runs or hardware.",
                        )
                        .wrap(),
                    );
                    let status = match (&self.bridge.error, self.bridge.path()) {
                        (Some(error), _) => error.clone(),
                        (None, Some(path)) => format!(
                            "Listening at {} · {} connected",
                            path.display(),
                            self.bridge.connections()
                        ),
                        (None, None) => "Off".into(),
                    };
                    ui.add(Label::new(RichText::new(status).color(theme::MUTED)).wrap());
                    if ui.button("Copy client setup").on_hover_text("MCP server entry for this SiFlux binary").clicked() {
                        ui.ctx().copy_text(bridge::setup());
                        self.notice = "Client setup copied".into();
                    }
                });
                ui.separator();
                ui.label("Physical boards");
                ui.checkbox(confirm_hardware, "Confirm before physical upload & serial");
                ui.add(
                    Label::new(
                        "Shows target port, reset warning and firmware SHA-256 hashes before every upload or serial connection. Recommended for critical hardware.",
                    )
                    .wrap(),
                );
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
                    match self.apply_preferences(*dev, *ai_disabled, *save_chats, *confirm_hardware, *bridge) {
                        Ok(()) => {
                            self.notice = "Ready".into();
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
            Dialog::ApiKey { provider, key, remember, error } => {
                let provider = *provider;
                ui.heading(format!("{} API key", provider.label()));
                ui.add(
                    Label::new(format!(
                        "Create a key at {}. SiFlux sends it only to {}",
                        provider.key_page(),
                        provider.destination()
                    ))
                    .wrap(),
                );
                let field = ui.add(
                    TextEdit::singleline(&mut **key)
                        .id(Id::new("api-key"))
                        .password(true)
                        .hint_text(if self.agent.key().is_some() { "Paste a new key" } else { "Paste key" })
                        .char_limit(512)
                        .desired_width(f32::INFINITY),
                );
                if field.changed() {
                    error.clear();
                }
                ui.checkbox(remember, "Remember on this computer");
                ui.add(
                    Label::new(
                        "Remembered keys are stored unencrypted in the private sketchbook (mode 0600). Otherwise the key is forgotten when SiFlux exits.",
                    )
                    .wrap(),
                );
                if !error.is_empty() {
                    ui.colored_label(theme::rgb(0xf0b4b6), &*error);
                }
                ui.horizontal(|ui| {
                    let existing = self.agent.keys.get(provider).cloned();
                    if ui.button("Save").clicked() {
                        let secret = if key.trim().is_empty() {
                            existing.ok_or_else(|| "Paste a key first.".into())
                        } else {
                            keys::Secret::new(key)
                        };
                        let saved = secret.and_then(|secret| {
                            let changed =
                                self.agent.keys.get(provider).map(keys::Secret::expose) != Some(secret.expose());
                            self.agent.keys.set(provider, secret, *remember, &self.book)?;
                            Ok(changed)
                        });
                        match saved {
                            Ok(changed) => {
                                if changed && self.agent.provider == provider {
                                    self.agent.catalog.reset();
                                }
                                keep = false;
                            }
                            Err(e) => *error = e.to_string(),
                        }
                    }
                    if self.agent.keys.get(provider).is_some() && ui.button("Remove key").clicked() {
                        match self.agent.keys.remove(provider, &self.book) {
                            Ok(()) => {
                                if self.agent.provider == provider {
                                    self.agent.catalog.reset();
                                }
                                keep = false;
                            }
                            Err(e) => *error = e.to_string(),
                        }
                    }
                });
            }
            Dialog::Replace(p, saved) => {
                ui.heading("Discard unsaved changes?");
                if ui.button("Discard and continue").clicked() {
                    let r = self.replace(p.clone(), *saved);
                    self.report(r);
                    keep = false;
                }
            }
            Dialog::Build(snapshot, error) => return self.build_dialog(ui, snapshot, error),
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
        if ui.button("Cancel").clicked() || ctx.input(|i| i.key_pressed(Key::Escape)) {
            keep = false;
        }
        keep
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        #[cfg(target_os = "linux")]
        self.monitor.disconnect_physical();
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
        #[cfg(target_os = "linux")]
        {
            self.poll_inline_upload(ctx);
            self.poll_quick_serial(ctx);
            if std::mem::take(&mut self.monitor.connect_requested) && self.dialog.is_none() {
                self.ask_serial_connect(ctx);
            }
        }
        if first && self.monitor.analyzer.available() {
            self.monitor.analyzer.prioritize(&self.board, &self.panes.layout.pins.watch);
        }
        if running
            && !self.monitor.busy()
            && std::mem::take(&mut self.monitor.contacts.restart)
            && self.dialog.is_none()
            && !self.stale()
        {
            if self.monitor.live_plain {
                self.ask_build_live(ctx);
            } else {
                self.ask_build(ctx, true, None);
            }
        }
        if running && !self.monitor.busy() && self.monitor.result["measurement"].is_object() {
            self.panes.section = 1;
        }
        let mut close = !self.closing && ctx.input(|i| i.viewport().close_requested());
        #[cfg(target_os = "linux")]
        if close && self.stop_active_upload() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            close = false;
        }
        if close && (self.dirty() || self.monitor.busy() || self.upload_busy()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Close(None));
        }
        #[cfg(target_os = "linux")]
        self.poll_upload_recovery();
        self.poll_agent(ctx);
        self.poll_bridge(ctx);
        self.poll_libraries(ctx);
        self.poll_catalog(ctx);
        if self.dialog.is_none() && self.agent.pending.is_none() && !self.canvas.choosing_pin() {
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
