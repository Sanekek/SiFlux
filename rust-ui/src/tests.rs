mod added_boards;
mod analog;
mod assistant;
mod boards;
mod build;
mod changes;
mod chats;
mod circuit;
mod debugger;
mod device;
mod dialogs;
mod editor;
mod files;
mod inspector;
mod language;
mod libraries;
mod palette;
mod preferences;
mod project;
mod run;
mod runs;
mod session;
mod shell;
#[cfg(not(target_os = "linux"))]
mod unavailable;
#[cfg(target_os = "linux")]
mod uploads;
mod wiring;

use crate::{
    App, Book, Dialog, Project,
    app::preferences::Choices,
    assistant::runs::Action,
    device::{board_picker, upload},
    run::Monitor,
    setup, theme,
};
use eframe::egui::*;
use serde_json::{Value, json};

use embedded_lab::{
    desktop::{Board, Family, packages},
    platform::{Dir, create_dir},
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::{
        PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

// A forked child briefly inherits locked directory descriptors until exec.
// The process-spawning transport test takes the write side so it cannot race
// another test between dropping and reopening a sketchbook. Share one read
// guard per test thread so a fixture pair cannot deadlock a waiting writer.
pub(crate) static BOOKS: RwLock<()> = RwLock::new(());
thread_local! {
    static BOOK_GUARD: RefCell<(usize, Option<RwLockReadGuard<'static, ()>>)> =
        const { RefCell::new((0, None)) };
}

/// Whether SiFlux can simulate ESP32 boards here. Where it cannot, it says so instead of asking for trust.
const SIMULATES_ESP32: bool = cfg!(target_os = "linux");

thread_local! {
    static TOOLS: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The tool folder for this test, instead of the one on this computer.
pub(crate) fn tools() -> Option<PathBuf> {
    TOOLS.with_borrow(Clone::clone)
}

/// Keeps all tests with a sketchbook away while it exists, for what they share in this process, such as added
/// boards. Afterwards there are none.
pub(crate) struct Alone(#[expect(dead_code)] RwLockWriteGuard<'static, ()>);

impl Alone {
    pub(crate) fn new() -> Self {
        let guard = BOOKS.write().unwrap_or_else(PoisonError::into_inner);
        BOOK_GUARD.with_borrow_mut(|state| {
            assert_eq!(state.0, 0, "take it before the first sketchbook");
            state.0 = 1;
        });
        Self(guard)
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        embedded_lab::desktop::added::load(Path::new("nothing"));
        BOOK_GUARD.with_borrow_mut(|state| state.0 = 0);
    }
}

pub(crate) struct Fixture(pub(crate) PathBuf);

impl Fixture {
    pub(crate) fn new() -> Self {
        BOOK_GUARD.with(|state| {
            let mut state = state.borrow_mut();
            if state.0 == 0 {
                state.1 = Some(BOOKS.read().unwrap_or_else(PoisonError::into_inner));
            }
            state.0 += 1;
        });
        static N: AtomicUsize = AtomicUsize::new(0);
        // macOS keeps its temporary folder behind a link, which a sketchbook refuses. Windows may
        // shorten its name.
        let base = Dir::open(&std::env::temp_dir()).unwrap().location().unwrap();
        let path = base.join(format!("SiFlux µ {} {}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        create_dir(&path).unwrap();
        crate::assistant::keys::tests::Fake::empty();
        Self(path)
    }
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
    pub(crate) fn root(&self) -> PathBuf {
        self.0.join("Book with spaces")
    }
    fn app(&self) -> App {
        App::new(Ok(self.book())).unwrap()
    }
    /// A folder beside this one, because ESP8266 and ESP32 need short paths without shell characters on Windows.
    pub(crate) fn plain(&self) -> PathBuf {
        let name = self.0.file_name().unwrap().to_str().unwrap();
        self.0.with_file_name(name.replace("SiFlux µ ", "t").replace(' ', "-"))
    }
    /// Pretend that nothing is installed. Returns where it would be.
    fn forget_tools(&self) -> PathBuf {
        TOOLS.set(Some(self.plain()));
        self.plain()
    }
    /// Pretend that every compiler is installed. Nothing can really run.
    pub(crate) fn install_tools(&self) -> PathBuf {
        let root = self.forget_tools();
        create_dir(&root).unwrap();
        for name in ["ready", "data/package_index.json"] {
            fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            fs::write(root.join(name), []).unwrap();
        }
        fs::write(embedded_lab::desktop::tool(&root, "arduino-cli"), []).unwrap();
        for (folder, family) in [("esp32", Family::Esp32), ("esp8266", Family::Esp8266)] {
            create_dir(&root.join(folder)).unwrap();
            fs::write(root.join(folder).join("archives.json"), packages::note(family)).unwrap();
        }
        root
    }
    pub(crate) fn book(&self) -> Book {
        Book::new(&self.root()).unwrap()
    }
}

fn remove_fixture_dir(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match fs::remove_dir_all(path) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5 | 32 | 145))
                    && Instant::now() < deadline =>
            {
                // Background build/assistant threads may still be closing handles as `app` drops.
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) if std::thread::panicking() => {
                eprintln!("fixture cleanup failed for {}: {e}", path.display());
                return;
            }
            Err(e) => panic!("failed to remove fixture dir {}: {e}", path.display()),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if tools() == Some(self.plain()) {
            TOOLS.set(None);
        }
        if self.plain().exists() {
            remove_fixture_dir(&self.plain());
        }
        remove_fixture_dir(&self.0);
        BOOK_GUARD.with(|state| {
            let mut state = state.borrow_mut();
            state.0 -= 1;
            if state.0 == 0 {
                state.1 = None;
            }
        });
    }
}

/// Links `path` to `target`. On Windows this needs developer mode or an administrator.
pub(crate) fn symlink(target: impl AsRef<Path>, path: impl AsRef<Path>) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, path);
    #[cfg(windows)]
    return if target.as_ref().is_dir() {
        std::os::windows::fs::symlink_dir(target, path)
    } else {
        std::os::windows::fs::symlink_file(target, path)
    };
}

/// A board with its settings, as `esp32s3:PSRAM=opi`.
pub(crate) fn named(text: &str) -> Board {
    text.parse().unwrap()
}

/// Removes a link to a folder, which Windows treats as a folder.
fn remove_link(path: &Path) {
    if cfg!(windows) { fs::remove_dir(path) } else { fs::remove_file(path) }.unwrap();
}

/// Nobody else can read this file: through its mode, or on Windows through its folder's rules.
pub(crate) fn assert_private(file: &Path) {
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&file.metadata().unwrap().permissions()) & 0o777, 0o600);
    #[cfg(windows)]
    assert!(embedded_lab::platform::Dir::open(file.parent().unwrap()).unwrap().is_private().unwrap());
}

fn edit_draft(app: &mut App) {
    app.project.files.get_mut(&app.active).unwrap().push_str("// draft");
}

pub(super) fn desktop() -> (Fixture, App, Context) {
    let fixture = Fixture::new();
    let app = fixture.app();
    (fixture, app, context())
}

fn context() -> Context {
    let ctx = Context::default();
    theme::setup(&ctx);
    ctx
}

pub(super) fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

pub(super) fn frame(app: &mut App, ctx: &Context, events: Vec<Event>) -> FullOutput {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        app.layout(ctx);
        app.dialog(ctx);
        if !app.closing {
            app.update_draft(ctx);
        }
    })
}

pub(super) fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

pub(super) fn click_events(pos: Pos2) -> [Event; 3] {
    [Event::PointerMoved(pos), pointer(pos, true), pointer(pos, false)]
}

fn click(app: &mut App, ctx: &Context, pos: Pos2) {
    for event in click_events(pos) {
        frame(app, ctx, vec![event]);
    }
}

pub(super) fn text_shapes(output: FullOutput) -> impl Iterator<Item = (String, Rect, Rect)> {
    output.shapes.into_iter().filter_map(|s| match s.shape {
        Shape::Text(t) => {
            Some((t.galley.text().to_owned(), Rect::from_min_size(t.pos, t.galley.size()), s.clip_rect))
        }
        _ => None,
    })
}

fn labels(output: FullOutput) -> String {
    text_shapes(output).map(|(s, ..)| s).collect::<Vec<_>>().join("\n")
}

pub(super) fn dialog_labels(app: &mut App, ctx: &Context) -> String {
    frame(app, ctx, vec![]);
    labels(frame(app, ctx, vec![]))
}

/// Frames until the Circuit tab shows this text. Its results come from other threads.
fn circuit_shows(app: &mut App, ctx: &Context, expected: &str) -> String {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let text = dialog_labels(app, ctx);
        assert!(!text.contains("use of widget ID"), "{text}");
        if text.contains(expected) && !text.contains("Calculating…") && !text.contains("Solving…") {
            return text;
        }
        assert!(Instant::now() < until, "missing {expected} in {text}");
        std::thread::yield_now();
    }
}

fn sidebar_click(app: &mut App, ctx: &Context, label: &str) {
    frame(app, ctx, vec![]);
    let rect = ctx.read_response(Id::new(("sidebar", label))).unwrap().rect;
    click(app, ctx, rect.center());
}

/// Clicks an icon above the wiring.
fn tool_click(app: &mut App, ctx: &Context, name: &str) {
    frame(app, ctx, vec![]);
    let tool = ctx.read_response(Id::new(("circuit-tool", name))).unwrap();
    assert!(tool.enabled(), "{name} is disabled");
    click(app, ctx, tool.rect.center());
}

pub(super) fn dialog_click(app: &mut App, ctx: &Context, label: &str) {
    frame(app, ctx, vec![]);
    let pos = text_shapes(frame(app, ctx, vec![]))
        .find_map(|(s, r, _)| (s == label).then(|| r.center()))
        .unwrap_or_else(|| panic!("Missing dialog control {label}"));
    click(app, ctx, pos);
}

/// The × of a window, which is above everything else.
fn close_button(app: &mut App, ctx: &Context) -> Pos2 {
    frame(app, ctx, vec![]);
    text_shapes(frame(app, ctx, vec![])).filter(|(text, ..)| text == "×").last().expect("no window").1.center()
}

fn close_window(app: &mut App, ctx: &Context) {
    let close = close_button(app, ctx);
    click(app, ctx, close);
}

/// Lets external apps connect, or not any more. The switch is beside the ×.
fn click_switch(app: &mut App, ctx: &Context) {
    let close = close_button(app, ctx);
    click(app, ctx, close - vec2(36., 0.));
}

fn save_sketch(book: &Book, name: &str) {
    let mut project = Project::new("Sketch");
    project.rename(name).unwrap();
    book.save(&project, None).unwrap();
}

fn answer() -> Value {
    json!({"summary":"Hello!","files":[],"parts":[],"remove":[],"connect":[],"disconnect":[],"action":"none","contact":0})
}

fn finish_reply(app: &mut App, ctx: &Context) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.busy() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
        app.poll_agent(ctx);
    }
}

fn right_click(app: &mut App, ctx: &Context, pos: Pos2) -> String {
    frame(app, ctx, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
    dialog_labels(app, ctx)
}

fn clipboard_click(app: &mut App, ctx: &Context, action: &str) -> String {
    let pos = text_shapes(frame(app, ctx, vec![]))
        .find_map(|(label, rect, _)| (label == action).then(|| rect.center()))
        .unwrap_or_else(|| panic!("Missing {action}"));
    clipboard_at(app, ctx, pos)
}

fn clipboard_at(app: &mut App, ctx: &Context, pos: Pos2) -> String {
    for event in click_events(pos) {
        for command in frame(app, ctx, vec![event]).platform_output.commands {
            if let OutputCommand::CopyText(text) = command {
                return text;
            }
        }
    }
    panic!("No clipboard output at {pos:?}");
}

fn confirm_board(app: &mut App, ctx: &Context) {
    let pos =
        text_shapes(frame(app, ctx, vec![])).filter(|(s, ..)| s == "Select board").last().unwrap().1.center();
    click(app, ctx, pos);
}
