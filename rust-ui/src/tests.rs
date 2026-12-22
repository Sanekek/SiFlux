use super::*;
use serde_json::{Value, json};
mod chats;
mod libraries;

use std::{
    cell::RefCell,
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::PathBuf,
    sync::{
        RwLock, RwLockReadGuard,
        atomic::{AtomicUsize, Ordering},
    },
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

pub(crate) struct Fixture(PathBuf);
impl Fixture {
    pub(crate) fn new() -> Self {
        BOOK_GUARD.with(|state| {
            let mut state = state.borrow_mut();
            if state.0 == 0 {
                state.1 = Some(BOOKS.read().unwrap());
            }
            state.0 += 1;
        });
        static N: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "SiFlux µ {} {}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    pub(crate) fn root(&self) -> PathBuf {
        self.0.join("Book with spaces")
    }
    fn app(&self) -> App {
        App::new(Ok(self.book())).unwrap()
    }
    pub(crate) fn book(&self) -> Book {
        Book::new(&self.root()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
        BOOK_GUARD.with(|state| {
            let mut state = state.borrow_mut();
            state.0 -= 1;
            if state.0 == 0 {
                state.1 = None;
            }
        });
    }
}

#[test]
fn project_round_trip_and_conflict() {
    let fixture = Fixture::new();
    let book = fixture.book();
    assert!(Book::new(&fixture.root()).is_err());
    let mut p = Project::new("RGB");
    p.rename("Lights").unwrap();
    p.files.insert("extra.h".into(), "// µ\r\n".into());
    book.save(&p, None).unwrap();
    assert_eq!(book.open("Lights").unwrap(), p);
    assert!(book.save(&p, None).is_err());
    let mut changed = p.clone();
    changed.files.remove("extra.h");
    book.save(&changed, Some(&p)).unwrap();
    assert_eq!(book.open("Lights").unwrap(), changed);
    assert!(book.save(&p, Some(&p)).is_err());
    assert_eq!(book.open("Lights").unwrap(), changed);
    assert_eq!(book.names().unwrap(), ["Lights"]);
    book.recoverable(Some(&p)).unwrap();
    assert_eq!(book.draft().unwrap(), Some(p));
    book.recoverable(None).unwrap();
    assert!(book.draft().unwrap().is_none());
}
#[test]
fn refuses_links_oversize_and_group_write() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let p = Project::new("Sketch");
    book.save(&p, None).unwrap();
    let path = fixture.root().join("Untitled/Untitled.ino");
    fs::write(&path, vec![b'a'; 300_000]).unwrap();
    assert_eq!(book.open("Untitled").unwrap().files["Untitled.ino"].len(), 300_000, "large sketch files open");
    fs::write(&path, "ok").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
    assert!(book.open("Untitled").is_err());
    fs::remove_file(&path).unwrap();
    let outside = fixture.0.join("outside");
    fs::write(&outside, "safe").unwrap();
    symlink(&outside, &path).unwrap();
    assert!(book.open("Untitled").is_err());
    assert!(book.save(&p, Some(&p)).is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "safe");
    symlink(&fixture.0, fixture.root().join("Swap")).unwrap();
    for bad in ["Swap", "../outside", "/tmp", "CON", "x/y"] {
        assert!(book.open(bad).is_err());
    }
}
#[test]
fn snapshots_exclude_instructions_and_validate_board_and_contacts() {
    let p = Project::new("RGB");
    let snapshot = p.snapshot("uno", true, Some(3)).unwrap();
    let request: Value = serde_json::from_slice(&snapshot.bytes).unwrap();
    assert!(request["tabs"].get("AGENTS.md").is_none());
    assert_eq!(request["circuit"]["version"], 2);
    assert!(p.snapshot("uno", true, Some(4)).is_err());
    assert!(p.snapshot("nano", true, None).is_err());
    assert!(p.snapshot("nano", false, None).is_ok());
    assert!(p.snapshot("--help", false, None).is_err());
    let uno = Project::new("Circuit");
    assert_eq!(uno.snapshot("uno", true, None).unwrap().requirement, embedded_lab::desktop::Requirement::Digital);
    assert!(uno.snapshot("uno", true, Some(3)).is_err());
    assert!(Project::new("Sketch").snapshot("uno", true, Some(5)).is_err());
}
#[test]
fn proposal_limits_and_explicit_review() {
    let p = Project::new("Blink");
    let mut reply = json!({"summary":"change","files":[{"name":"timing.h","text":"// new"}],"parts":[],"remove":[],"connect":[],"disconnect":[],"action":"none","contact":0});
    let (next, diff) = p.review(&reply.to_string(), false).unwrap();
    assert!(diff.contains("+ // new"));
    assert_ne!(next, p);
    reply["action"] = json!("build");
    assert!(p.review(&reply.to_string(), false).is_err());
    reply["action"] = json!("none");
    for key in ["AGENTS.md", "../file", "missing.h"] {
        reply["files"][0]["name"] = json!(key);
        assert!(p.review(&reply.to_string(), false).is_err());
    }
}
#[test]
fn replay_uses_recorded_measurements() {
    let mut monitor = Monitor::default();
    for (slow, verdict) in [(true, "fail"), (false, "pass")] {
        monitor.replay(slow).unwrap();
        assert_eq!(monitor.result["measurement"]["verdict"], verdict);
        assert!(!monitor.busy());
    }
}
fn edit_draft(app: &mut App) {
    app.project.files.get_mut(&app.active).unwrap().push_str("// draft");
}

#[test]
fn dirty_switch_and_build_stay_pending() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    edit_draft(&mut app);
    app.choose(Project::new("RGB"), false);
    assert!(matches!(app.dialog, Some(Dialog::Replace(..))));
    assert!(app.project.graph.is_none());
    app.dialog = None;
    app.ask_build(&Context::default(), true, None);
    assert!(matches!(app.dialog, Some(Dialog::Build(..))));
    assert!(!app.monitor.busy());
}
#[test]
fn headless_layout_all_views() {
    let (_fixture, mut app, ctx) = desktop();
    let examples = ["Sketch", "Circuit", "Blink", "RGB", "Analog", "Light"];
    for name in examples
        .into_iter()
        .chain(crate::project::GPIO_EXAMPLES.iter().map(|&(kind, _)| kind))
        .chain(crate::project::ESP_ANALOG_EXAMPLES.iter().map(|&(kind, _)| kind))
    {
        app.replace(Project::new(name), false).unwrap();
        for size in [vec2(1024., 640.), vec2(1366., 850.)] {
            let input =
                RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
            let output = ctx.run(input, |ctx| app.layout(ctx));
            assert!(output.shapes.len() > 40);
            assert!(!app.monitor.busy());
        }
    }
}

#[test]
fn bundled_gpio_examples_validate_and_round_trip() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let cases = [
        ("GPIO LED", "uno", json!({"inputs":{},"outputs":{"led":13}}), "pinMode(LED_BUILTIN, OUTPUT)"),
        (
            "GPIO Pull-up",
            "uno",
            json!({"inputs":{"btn":{"pin":2,"pull":false,"toggle":false}},"outputs":{"led":13}}),
            "pinMode(2, INPUT_PULLUP)",
        ),
        (
            "GPIO Pull-down",
            "mega2560",
            json!({"inputs":{"btn":{"pin":2,"pull":true,"toggle":false,"active_high":true}},"outputs":{"led":13}}),
            "pinMode(2, INPUT)",
        ),
        (
            "ESP32 Pull-down",
            "esp32",
            json!({"inputs":{"btn":{"pin":5,"pull":false,"toggle":false,"active_high":true}},"outputs":{"led":13}}),
            "pinMode(5, INPUT_PULLDOWN)",
        ),
        (
            "GPIO Switch",
            "leonardo",
            json!({"inputs":{"sw":{"pin":2,"pull":false,"toggle":true}},"outputs":{"led":13}}),
            "pinMode(2, INPUT_PULLUP)",
        ),
        (
            "GPIO Two Buttons",
            "uno",
            json!({
                "inputs":{
                    "b1":{"pin":2,"pull":false,"toggle":false},
                    "b2":{"pin":4,"pull":false,"toggle":false}
                },
                "outputs":{"led1":13,"led2":12}
            }),
            "pinMode(4, INPUT_PULLUP)",
        ),
    ];
    assert_eq!(crate::project::GPIO_EXAMPLES.len(), cases.len());
    for (index, (key, board, plan, mode)) in cases.into_iter().enumerate() {
        assert_eq!(crate::project::GPIO_EXAMPLES[index].0, key);
        let project = Project::new(key);
        let checked = project.check().unwrap().unwrap();
        assert_eq!(checked["ready"], true, "{key}: {}", checked["issue"]);
        assert_eq!(checked["interactive"], plan, "{key}");
        assert_eq!(
            embedded_lab::desktop::wiring_board(checked["graph"]["parts"]["uno"].as_str().unwrap()),
            Some(board),
            "{key}"
        );
        let source = &project.files[&project.main()];
        assert!(source.contains(mode), "{key} missing {mode}");
        let graph = checked["graph"].clone();
        let round = embedded_lab::desktop::describe(&serde_json::to_vec(&graph).unwrap()).unwrap();
        assert_eq!(round["graph"], graph, "{key}");
        assert_eq!(round["interactive"], plan, "{key}");
        let snapshot = project.snapshot(board, true, None).unwrap();
        assert_eq!(snapshot.board, board, "{key}");
        let encoded = serde_json::to_string(&project).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&encoded).unwrap(), project, "{key}");
        let mut saved = project.clone();
        let name = format!("GpioExample{index}");
        saved.rename(&name).unwrap();
        book.save(&saved, None).unwrap();
        assert_eq!(book.open(&name).unwrap(), saved, "{key}");
    }
}

#[test]
fn every_board_profile_project_round_trips() {
    let labels = embedded_lab::desktop::board_labels();
    assert_eq!(labels.len(), 28);
    for (board, _) in labels {
        let mut project = Project::new("GPIO LED");
        let kind = embedded_lab::desktop::wiring_kind(&board).unwrap();
        let prefix = if kind.starts_with("ESP ") { "GPIO" } else { "D" };
        project.graph.as_mut().unwrap()["parts"]["uno"] = json!(&kind);
        for wire in project.graph.as_mut().unwrap()["wires"].as_array_mut().unwrap() {
            for pin in wire.as_array_mut().unwrap() {
                if pin == "uno.D13" {
                    *pin = json!(format!("uno.{prefix}13"));
                }
            }
        }
        let checked = project.check().unwrap().unwrap();
        assert_eq!(checked["ready"], true, "{board}: {}", checked["issue"]);
        assert_eq!(checked["interactive"]["outputs"]["led"], 13, "{board}");
        let encoded = serde_json::to_string(&project).unwrap();
        let decoded: Project = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, project, "{board}");
        assert_eq!(decoded.snapshot(&board, true, None).unwrap().board, board, "{board}");
    }
}

#[test]
fn shortcut_modifiers_select_the_requested_project_or_save_mode() {
    let (_fixture, mut app, ctx) = desktop();
    let mut press = |modifiers, key_code| {
        let input = RawInput { events: vec![key(key_code, modifiers)], ..Default::default() };
        let _ = ctx.run(input, |ctx| app.shortcuts(ctx));
        app.project.clone()
    };
    let shift = Modifiers::CTRL | Modifiers::SHIFT;
    assert_eq!(press(shift, Key::N), Project::new("RGB"));
    assert_eq!(press(Modifiers::CTRL | Modifiers::ALT, Key::N), Project::new("Circuit"));
    assert_eq!(press(Modifiers::CTRL, Key::N), Project::new("Sketch"));
    press(shift, Key::S);
    assert!(matches!(app.dialog, Some(Dialog::Save(_, false))));
}

#[test]
fn f5_requests_approval_for_the_selected_supported_profile() {
    for board in [
        "nano",
        "nano-old",
        "pro",
        "mini",
        "diecimila",
        "pro328-8",
        "fio",
        "lilypad",
        "pro168-8",
        "nano168",
        "pro168",
        "lilypad168",
        "mini168",
        "diecimila168",
        "mega2560",
        "mega1280",
        "micro",
        "leonardo",
        "esp32",
        "esp32c3",
        "esp32s3",
        "esp32cam",
        "nodemcu-32s",
        "esp32doit-devkit-v1",
        "lolin32",
        "esp32s2",
        "esp32c6",
    ] {
        let (_fixture, mut app, ctx) = desktop();
        app.board = board.into();
        let req = app.project.snapshot_live(board).unwrap().requirement;
        let ready =
            matches!(req, embedded_lab::desktop::Requirement::None | embedded_lab::desktop::Requirement::Esp)
                || setup::Status::new(&app.book).ready(req);
        let input = RawInput { events: vec![key(Key::F5, Modifiers::NONE)], ..Default::default() };
        let _ = ctx.run(input, |ctx| app.shortcuts(ctx));
        if ready {
            assert!(matches!(app.dialog, Some(Dialog::Build(ref b, _)) if b.board == board && b.simulate));
        } else {
            assert!(matches!(app.dialog, Some(Dialog::Setup(..))));
        }
        assert!(!app.monitor.busy());
    }
}

#[test]
fn build_prompt_shows_local_errors_and_blocks_execution_if_trust_fails() {
    let (fixture, mut app, ctx) = desktop();
    app.project.files.insert("motor.h".into(), String::new());
    app.notice = "Unrelated board error".into();
    let snapshot = app.project.snapshot("uno", false, None).unwrap();
    app.dialog = Some(Dialog::Build(snapshot, None));
    let labels = dialog_labels(&mut app, &ctx);
    assert_eq!(labels.matches("Unrelated board error").count(), 1);
    for expected in [
        "Trust this project?",
        "Board · uno",
        "Build only",
        "motor.h",
        "Build tools run locally without a sandbox.",
        "Build once",
        "Trust and build",
    ] {
        assert!(labels.contains(expected), "{expected} missing from {labels}");
    }
    fs::create_dir(fixture.root().join(".rust-trust-Untitled")).unwrap();
    dialog_click(&mut app, &ctx, "Trust and build");
    assert!(dialog_labels(&mut app, &ctx).contains("Could not save trust"));
    assert!(!app.monitor.busy() && !app.book.trusted(&app.project, &app.board));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
}

#[test]
fn simulation_prompt_identifies_the_run_and_cancels_without_trust() {
    let (_fixture, mut app, ctx) = desktop();
    let snapshot = app.project.snapshot("uno", true, None).unwrap();
    app.dialog = Some(Dialog::Build(snapshot, None));
    let labels = dialog_labels(&mut app, &ctx);
    for expected in ["Build and simulate", "Trust and run", "Run once"] {
        assert!(labels.contains(expected), "{expected} missing from {labels}");
    }
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none() && !app.monitor.busy() && !app.book.trusted(&app.project, &app.board));
}

#[test]
fn approval_bound_to_exact_board_and_inputs() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let snapshot = app.project.snapshot("uno", false, None).unwrap();
    assert!(app.matches_snapshot(&snapshot));
    app.project.files.get_mut("AGENTS.md").unwrap().push(' ');
    assert!(!app.matches_snapshot(&snapshot));
    app.project.files.get_mut("AGENTS.md").unwrap().pop();
    app.board = "nano".into();
    assert!(!app.matches_snapshot(&snapshot));
    app.board = "uno".into();
    app.project.files.get_mut(&app.active).unwrap().push(' ');
    assert!(!app.matches_snapshot(&snapshot));
    app.dialog = Some(Dialog::Build(snapshot, None));
    frame(&mut app, &context(), vec![]);
    assert!(app.dialog.is_none() && app.notice.contains("Snapshot changed"));
    assert!(!app.monitor.busy());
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

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

fn frame(app: &mut App, ctx: &Context, events: Vec<Event>) -> FullOutput {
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

fn text_shapes(output: FullOutput) -> impl Iterator<Item = (String, Rect, Rect)> {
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

fn dialog_labels(app: &mut App, ctx: &Context) -> String {
    frame(app, ctx, vec![]);
    labels(frame(app, ctx, vec![]))
}

fn sidebar_click(app: &mut App, ctx: &Context, label: &str) {
    frame(app, ctx, vec![]);
    let rect = ctx.read_response(Id::new(("sidebar", label))).unwrap().rect;
    click(app, ctx, rect.center());
}

#[test]
fn editor_tabs_switch_close_and_create_files() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.wiring = false;
    let original = app.active.clone();
    app.project.files.insert("extra.h".into(), String::new());
    app.panes.tabs = vec![original.clone(), "extra.h".into()];
    frame(&mut app, &ctx, vec![]);
    let center = |id| ctx.read_response(id).unwrap().rect.center();
    let extra = Id::new(("file-tab", "extra.h"));
    click(&mut app, &ctx, center(extra));
    assert_eq!(app.active, "extra.h");
    click(&mut app, &ctx, center(extra.with("close")));
    assert_eq!(app.active, original);
    assert!(app.project.files.contains_key("extra.h"));
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, center(Id::new("new-file-tab")));
    assert!(matches!(app.dialog, Some(Dialog::FileName { original: None, .. })));
}

#[test]
fn new_file_focus_validation_and_keyboard_actions() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.notice = "Unrelated setup notice".into();
    app.dialog = Some(Dialog::new_file());
    let title = dialog_labels(&mut app, &ctx);
    assert!(title.contains("New file") && !title.contains(".cpp or AGENTS.md"));
    let output = frame(&mut app, &ctx, vec![]);
    for label in ["Cancel", "Create"] {
        let center = text_shapes(output.clone()).find(|(s, ..)| s == label).unwrap().1.center();
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Rect(r) if r.rect.contains(center) && r.rect.width() < 100. && r.stroke == theme::BUTTON_BORDER
        )), "Missing button outline for {label}");
    }
    assert!(title.matches("Unrelated setup notice").count() <= 1, "{title}");
    frame(&mut app, &ctx, vec![Event::Text("motor".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(dialog_labels(&mut app, &ctx).contains("Expected .h"));
    assert!(!app.project.files.contains_key("motor"));
    frame(&mut app, &ctx, vec![Event::Text(".h".into())]);
    assert!(!dialog_labels(&mut app, &ctx).contains("Expected .h"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.active, "motor.h");
    assert!(app.project.files.contains_key("motor.h"));
    app.dialog = Some(Dialog::new_file());
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("motor.h".into())]);
    dialog_click(&mut app, &ctx, "Create");
    assert!(dialog_labels(&mut app, &ctx).contains("File exists"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
}

#[test]
fn compact_search_repeats_after_collapsing() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.wiring = false;
    app.project.files.insert(
        app.active.clone(),
        "first
needle
needle"
            .into(),
    );
    frame(&mut app, &ctx, vec![]);
    let find = Id::new("find-in-tab");
    click(&mut app, &ctx, ctx.read_response(find).unwrap().rect.center());
    frame(&mut app, &ctx, vec![]);
    assert!(ctx.memory(|m| m.has_focus(Id::new("editor-find"))));
    frame(&mut app, &ctx, vec![Event::Text("needle".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.editor.line, 1);
    assert!(ctx.read_response(find).is_some());
    frame(&mut app, &ctx, vec![key(Key::F3, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.editor.line, 2);
    frame(&mut app, &ctx, vec![key(Key::F, Modifiers::CTRL)]);
    assert!(ctx.memory(|m| m.has_focus(Id::new("editor-find"))));
}

#[test]
fn sidebar_icons_toggle_and_keep_their_positions_in_source_view() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    sidebar_click(&mut app, &ctx, "Files");
    assert!(dialog_labels(&mut app, &ctx).contains("+ New file"));
    let width = app.panes.layout.left_width;
    let files = || ctx.read_response(Id::new(("sidebar", "Files"))).unwrap().rect;
    let position = files();
    sidebar_click(&mut app, &ctx, "Files");
    let closed = dialog_labels(&mut app, &ctx);
    assert!(!app.panes.layout.left && !closed.contains("+ New file") && !closed.contains("Side panel"));
    assert_eq!(files(), position);
    sidebar_click(&mut app, &ctx, "Files");
    assert!(dialog_labels(&mut app, &ctx).contains("+ New file"));
    assert_eq!(app.panes.layout.left_width, width);
    sidebar_click(&mut app, &ctx, "Parts");
    assert!(dialog_labels(&mut app, &ctx).lines().any(|s| s == "Parts"));
    app.wiring = false;
    assert!(dialog_labels(&mut app, &ctx).contains("+ New file"));
    assert_eq!(files(), position);
    sidebar_click(&mut app, &ctx, "Parts");
    assert!(dialog_labels(&mut app, &ctx).contains("+ New file"));
    sidebar_click(&mut app, &ctx, "Files");
    assert!(!app.panes.layout.left);
    sidebar_click(&mut app, &ctx, "Pin inspector");
    assert!(dialog_labels(&mut app, &ctx).contains("Pin inspector"));
}

fn dialog_click(app: &mut App, ctx: &Context, label: &str) {
    frame(app, ctx, vec![]);
    let pos = text_shapes(frame(app, ctx, vec![]))
        .find_map(|(s, r, _)| (s == label).then(|| r.center()))
        .unwrap_or_else(|| panic!("Missing dialog control {label}"));
    click(app, ctx, pos);
}

fn save_sketch(book: &Book, name: &str) {
    let mut project = Project::new("Sketch");
    project.rename(name).unwrap();
    book.save(&project, None).unwrap();
}

#[test]
fn picker_filters_scrolls_and_opens_from_the_keyboard() {
    let (_fixture, mut app, ctx) = desktop();
    save_sketch(&app.book, "Alpha");
    for n in 0..9 {
        save_sketch(&app.book, &format!("Lamp_{n}"));
    }
    app.open_menu();
    assert!(dialog_labels(&mut app, &ctx).contains("10 sketches"));
    let filtered = labels(frame(&mut app, &ctx, vec![Event::Text("aMP".into())]));
    assert!(filtered.contains("9 of 10") && !filtered.contains("Alpha"), "{filtered}");
    for _ in 0..10 {
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    }
    assert!(
        text_shapes(frame(&mut app, &ctx, vec![]))
            .any(|(s, rect, clip)| s == "Lamp_8" && clip.contains_rect(rect))
    );
    frame(&mut app, &ctx, vec![key(Key::ArrowUp, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none() && app.saved);
    assert_eq!(app.project.name, "Lamp_7");
    app.open_menu();
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("lamp_7".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("Current"));
}

#[test]
fn picker_empty_filter_cancel_and_read_failure_preserve_edits() {
    let (fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    let draft = app.project.clone();
    app.open_menu();
    assert!(dialog_labels(&mut app, &ctx).contains("No saved sketches"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    save_sketch(&app.book, "Valid");
    fs::create_dir(fixture.root().join("Broken")).unwrap();
    app.open_menu();
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(dialog_labels(&mut app, &ctx).contains("Cannot open Broken"));
    frame(&mut app, &ctx, vec![Event::Text("absent".into())]);
    let empty = dialog_labels(&mut app, &ctx);
    assert!(empty.contains("No matching sketches") && !empty.contains("Cannot open Broken"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(matches!(app.dialog, Some(Dialog::Open(_))));
    let clear = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter_map(|(s, rect, _)| (s == "×").then(|| rect.center()))
        .last()
        .unwrap();
    click(&mut app, &ctx, clear);
    dialog_click(&mut app, &ctx, "Valid");
    assert!(matches!(app.dialog, Some(Dialog::Open(_))));
    dialog_click(&mut app, &ctx, "Open");
    assert!(matches!(app.dialog, Some(Dialog::Replace(ref p, true)) if p.name == "Valid"));
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none() && app.project == draft);
}

#[test]
fn picker_switches_books_and_opens_only_an_unsaved_copy() {
    let (_fixture, mut app, ctx) = desktop();
    let other = Fixture::new();
    save_sketch(&other.book(), "Imported");
    save_sketch(&app.book, "Local");
    app.open_menu();
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("loc".into())]);
    let select = |app: &mut App, result| {
        let Some(Dialog::Open(picker)) = &mut app.dialog else { panic!("Expected sketch picker") };
        picker.selected_folder(result);
    };
    select(&mut app, Ok(None));
    assert!(dialog_labels(&mut app, &ctx).contains("1 of 1"));
    select(&mut app, Ok(Some(other.root().join("missing"))));
    assert!(dialog_labels(&mut app, &ctx).contains("Cannot read this sketchbook"));
    for back in [true, false] {
        select(&mut app, Ok(Some(other.root())));
        let found = dialog_labels(&mut app, &ctx);
        assert!(found.contains("Imported"), "{found}");
        assert!(Book::existing(&other.root()).is_err());
        if back {
            dialog_click(&mut app, &ctx, "← Sketchbook");
            let local = dialog_labels(&mut app, &ctx);
            assert!(local.contains("1 of 1"), "{local}");
            assert!(Book::existing(&other.root()).is_ok());
        }
    }
    dialog_click(&mut app, &ctx, "Imported");
    dialog_click(&mut app, &ctx, "Imported");
    assert!(app.dialog.is_none() && !app.saved);
    assert_eq!(app.project.name, "Imported");
    assert_eq!(app.book.names().unwrap(), ["Local"]);
    assert!(other.book().open("Imported").unwrap() == app.project);
}

#[test]
fn close_dialog_offers_save_recovery_and_cancel() {
    let (_fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    app.notice = "Unrelated status".into();
    app.dialog = Some(Dialog::Close(None));
    let labels = dialog_labels(&mut app, &ctx);
    assert_eq!(labels.matches("Unrelated status").count(), 1);
    for expected in [
        "Save changes before quitting?",
        "Untitled.ino has unsaved changes.",
        "Save and quit",
        "Don’t save",
        "Cancel",
    ] {
        assert!(labels.contains(expected), "{expected} missing from {labels}");
    }
    let mut shapes = text_shapes(frame(&mut app, &ctx, vec![]));
    let title = shapes.find(|(s, ..)| s == "Save changes before quitting?").unwrap().1;
    let action = shapes.find(|(s, ..)| s == "Save and quit").unwrap().1;
    assert!((50. ..90.).contains(&(action.center().y - title.center().y)), "{title:?} {action:?}");
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none());
    assert!(!app.closing);
}

#[test]
fn close_dialog_saved_project_has_compact_quit_and_cancel_actions() {
    let (_fixture, mut app, ctx) = desktop();
    app.save(Some("Blink")).unwrap();
    app.dialog = Some(Dialog::Close(None));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("Quit SiFlux?") && !labels.contains("Save and quit"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none() && !app.closing);
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Quit");
    assert!(app.closing);
}

#[test]
fn close_dialog_quit_keeps_recovery_copy() {
    let (fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Don’t save");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.draft().unwrap(), Some(app.project.clone()));

    let draft = app.project.clone();
    drop(app);
    let reopened = fixture.app();
    assert!(reopened.dialog.is_none());
    assert!(reopened.dirty());
    assert!(!reopened.saved);
    assert_eq!(reopened.project, draft);
    assert_eq!(reopened.book.draft().unwrap(), Some(draft));
}

#[test]
fn close_dialog_save_saves_project_and_quits() {
    let (_fixture, mut app, ctx) = desktop();
    app.save(Some("Blink")).unwrap();
    edit_draft(&mut app);
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.open("Blink").unwrap(), app.project);
    assert!(app.book.draft().unwrap().is_none());
}

#[test]
fn close_dialog_save_new_project_asks_for_name_then_quits() {
    let (_fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(!app.closing);
    assert!(matches!(app.dialog, Some(Dialog::Save(_, true))));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.open("Untitled").unwrap(), app.project);
    assert!(app.book.draft().unwrap().is_none());
}

#[test]
fn close_dialog_save_failure_stays_open_and_keeps_recovery_option() {
    let (fixture, mut app, ctx) = desktop();
    app.save(Some("Blink")).unwrap();
    edit_draft(&mut app);
    fs::write(fixture.root().join("Blink/Blink.ino"), "// changed on disk").unwrap();
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(!app.closing);
    assert!(app.notice.contains("Files changed on disk"));
    app.notice = "Ready".into();
    assert!(dialog_labels(&mut app, &ctx).contains("Files changed on disk"));
    dialog_click(&mut app, &ctx, "Don’t save");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.draft().unwrap(), Some(app.project.clone()));
}

#[test]
fn desktop_controls_change_views_and_require_approval() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(90., 158.));
    assert_eq!(app.active, "AGENTS.md");
    click(&mut app, &ctx, pos2(90., 128.));
    assert_eq!(app.active, "Untitled.ino");
    click(&mut app, &ctx, pos2(520., 108.));
    frame(&mut app, &ctx, vec![Event::Text("/* test */".into())]);
    assert!(app.project.files[&app.active].contains("/* test */"));
    let due = app.draft_due.unwrap();
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.draft_due, Some(due));
    app.draft_due = Some(Instant::now());
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.book.draft().unwrap().as_ref(), Some(&app.project));
    click(&mut app, &ctx, pos2(530., 613.));
    assert_eq!(app.monitor.tab, 2);
    click(&mut app, &ctx, pos2(1270., 22.));
    let req = app.project.snapshot_live(&app.board).unwrap().requirement;
    if matches!(req, embedded_lab::desktop::Requirement::None | embedded_lab::desktop::Requirement::Esp)
        || setup::Status::new(&app.book).ready(req)
    {
        assert!(matches!(app.dialog, Some(Dialog::Build(..))));
    } else {
        assert!(matches!(app.dialog, Some(Dialog::Setup(..))));
    }
    assert!(!app.monitor.busy());
}
#[test]
fn rejected_text_does_not_change_the_file_or_schedule_recovery() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(520., 108.));
    frame(&mut app, &ctx, vec![Event::Paste("bad\0text".into())]);
    assert!(app.editor.notice.contains("NUL"));
    assert!(!app.dirty() && app.draft_due.is_none());
}

#[test]
fn canvas_pointer_wires_and_undo() {
    let (_fixture, mut app, ctx) = desktop();
    let mut project = Project::new("Circuit");
    project.graph.as_mut().unwrap()["board_slots"] = json!({"5V":-1,"D2":1});
    app.replace(project, false).unwrap();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let [a, b] = ["uno.5V", "uno.D2"].map(|pin| app.canvas.test_pins[pin]);
    click(&mut app, &ctx, a);
    assert_eq!(app.canvas.test_pins["uno.D2"], b);
    click(&mut app, &ctx, b);
    assert_eq!(app.project.graph.as_ref().unwrap()["wires"], json!([["uno.5V", "uno.D2"]]));
    assert!(app.draft_due.is_some());
    app.draft_due = Some(Instant::now());
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.book.draft().unwrap().as_ref(), Some(&app.project));
    dialog_click(&mut app, &ctx, "Undo");
    assert!(app.draft_due.is_some());
    app.draft_due = Some(Instant::now());
    frame(&mut app, &ctx, vec![]);
    assert!(app.book.draft().unwrap().is_none());
    assert_eq!(app.project.graph.as_ref().unwrap()["wires"], json!([]));
}

#[test]
fn selecting_a_pin_highlights_connected_pins_without_rings() {
    let (_fixture, mut app, ctx) = desktop();
    let mut project = Project::new("Circuit");
    project.graph.as_mut().unwrap()["board_slots"] = json!({"D2": 1, "D3": 2, "D4": 3, "D5": 4});
    app.replace(project, false).unwrap();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let pin = |app: &App, name: &str| app.canvas.test_pins[name];
    let a = pin(&app, "uno.D2");
    let b = pin(&app, "uno.D3");
    click(&mut app, &ctx, a);
    click(&mut app, &ctx, b);
    frame(&mut app, &ctx, vec![]);
    let b = pin(&app, "uno.D3");
    let c = pin(&app, "uno.D4");
    click(&mut app, &ctx, b);
    click(&mut app, &ctx, c);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.project.graph.as_ref().unwrap()["wires"], json!([["uno.D2", "uno.D3"], ["uno.D3", "uno.D4"]]));
    let a = pin(&app, "uno.D2");
    click(&mut app, &ctx, a);
    let output = frame(&mut app, &ctx, vec![]);
    let b = pin(&app, "uno.D3");
    let c = pin(&app, "uno.D4");
    let d = pin(&app, "uno.D5");
    let tint = Color32::from_rgb(0xaf, 0xbd, 0xe2);
    let halo = tint.gamma_multiply(0.28);
    let circles = |at: Pos2| {
        fn walk(shape: &Shape, at: Pos2, out: &mut Vec<(f32, Color32, Stroke)>) {
            match shape {
                Shape::Circle(circle) if circle.center.distance(at) < 1.5 => {
                    out.push((circle.radius, circle.fill, circle.stroke))
                }
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, at, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for shape in &output.shapes {
            walk(&shape.shape, at, &mut found);
        }
        found
    };
    let selected = circles(a);
    let core = *selected.iter().find(|(_, fill, _)| *fill == tint).unwrap();
    let glow = *selected.iter().find(|(_, fill, _)| *fill == halo).unwrap();
    let ring = *selected.iter().find(|(_, _, stroke)| stroke.color == tint && stroke.width > 0.).unwrap();
    let z = ring.2.width / 1.3;
    assert!((core.0 - 4.6 * z).abs() < 0.01, "{core:?}");
    assert!((glow.0 - 6.3 * z).abs() < 0.01, "{glow:?}");
    assert!((ring.0 - 6.7 * z).abs() < 0.01, "{ring:?}");
    for at in [b, c] {
        let connected = circles(at);
        let connected_core = *connected.iter().find(|(_, fill, _)| *fill == tint).unwrap();
        let connected_glow = *connected.iter().find(|(_, fill, _)| *fill == halo).unwrap();
        assert!((connected_core.0 - core.0).abs() < 0.01, "{connected_core:?} {core:?}");
        assert!((connected_glow.0 - glow.0).abs() < 0.01, "{connected_glow:?} {glow:?}");
        assert!(connected.iter().all(|(_, _, stroke)| stroke.width == 0.), "{connected:?}");
    }
    let standard = circles(d);
    let hole = *standard
        .iter()
        .find(|(_, _, stroke)| stroke.color == Color32::from_rgb(0xd3, 0xd6, 0xda) && stroke.width > 0.)
        .unwrap();
    let outer = hole.0 + hole.2.width / 2.;
    assert!((outer - 3.6 * z).abs() < 0.01, "{hole:?}");
    assert!(outer < core.0, "{hole:?} {core:?}");
}

#[test]
fn project_menu_attaches_wiring_without_replacing_firmware() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Blink"), false).unwrap();
    let files = app.project.files.clone();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(214., 22.));
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(240., 90.));
    assert!(app.wiring && app.dirty());
    assert_eq!(app.project.files, files);
    assert!(app.project.graph.is_some());
    assert!(!app.monitor.busy());
}
#[test]
fn circuit_inline_value_and_keyboard_undo() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("RGB"), false).unwrap();
    frame(&mut app, &ctx, vec![]);
    let label = text_shapes(frame(&mut app, &ctx, vec![])).find(|(s, _, _)| s.starts_with("r1  ")).unwrap().1;
    let label = label.left_center() + Vec2::X * label.width() * 0.7;
    click(&mut app, &ctx, label);
    click(&mut app, &ctx, label);
    frame(&mut app, &ctx, vec![Event::Text("4.7k".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.project.graph.as_ref().unwrap()["properties"]["r1"]["ohms"], 4700);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(app.project, app.clean);
}

#[test]
fn save_commits_in_progress_caption_and_invalid_value_blocks_save() {
    for input in ["1.23", "2.2k"] {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        app.replace(Project::new("RGB"), false).unwrap();
        let ctx = context();
        frame(&mut app, &ctx, vec![]);
        let label = text_shapes(frame(&mut app, &ctx, vec![])).find(|(s, _, _)| s.starts_with("r1  ")).unwrap().1;
        let label = label.left_center() + Vec2::X * label.width() * 0.7;
        click(&mut app, &ctx, label);
        click(&mut app, &ctx, label);
        frame(&mut app, &ctx, vec![Event::Text(input.into())]);
        app.ask_save(false);
        if input == "1.23" {
            assert!(app.dialog.is_none());
            assert_eq!(app.project, app.clean);
        } else {
            assert!(matches!(app.dialog, Some(Dialog::Save(..))));
            assert_eq!(app.project.graph.as_ref().unwrap()["properties"]["r1"]["ohms"], 2200);
        }
    }
}

fn answer() -> Value {
    json!({"summary":"Hello!","files":[],"parts":[],"remove":[],"connect":[],"disconnect":[],"action":"none","contact":0})
}

fn lamp() -> Value {
    let mut reply = answer();
    reply["summary"] = json!("Add a lamp");
    reply["parts"] = json!([{"id":"lamp","kind":"LED","value":"blue","x":520,"y":60,"rotation":90}]);
    reply
}

fn finish_reply(app: &mut App, ctx: &Context) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.busy() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
        app.poll_agent(ctx);
    }
}

#[test]
fn chat_offsets_prompts_and_preserves_position_when_expanding_changes() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|style| style.animation_time = 0.);
    app.agent.messages = vec![("You".into(), "My request".into()), ("Codex".into(), "My reply".into())];
    app.agent.diff = format!("main.ino\n- old\n+ new\n{}", "+ longer line\n".repeat(100));
    frame(&mut app, &ctx, vec![]);
    let initial = frame(&mut app, &ctx, vec![]);
    let rect = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    assert!(!labels(initial.clone()).lines().any(|line| line == "You"));
    assert!(rect(initial.clone(), "My request").left() > rect(initial, "My reply").left());
    app.agent.messages[1].1 = "Long reply\n".repeat(60);
    app.agent.build = Some((app.project.clone(), app.board.clone(), false));
    frame(&mut app, &ctx, vec![]);
    let before = rect(frame(&mut app, &ctx, vec![]), "Changes");
    click(&mut app, &ctx, before.center());
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let expanded = frame(&mut app, &ctx, vec![]);
    assert_eq!(before.top(), rect(expanded.clone(), "Changes").top());
    for (prefix, foreground, background) in [("- old", 0xf0b4b6, 0x3c2126), ("+ new", 0xb1e5c2, 0x173327)] {
        assert!(expanded.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Text(text) if text.galley.text().starts_with(prefix)
                && text.galley.job.sections[0].format.color == theme::rgb(foreground)
        )));
        assert!(expanded.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Rect(rect) if rect.fill == theme::rgb(background)
        )));
    }
    assert!(labels(expanded).contains("main.ino"));
}

#[test]
fn progress_is_scoped_to_the_active_request() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("review", ctx.clone()).unwrap();
    let activity = app.agent.activity().unwrap();
    assert!(activity.scope.contains(&app.board) && activity.scope.contains("file"));
    app.agent.cancel();
    assert_eq!(app.agent.activity().unwrap().stage, "Stopping");
    finish_reply(&mut app, &ctx);
    assert!(app.agent.activity().is_none());
    assert_eq!(app.agent.status, "Stopped");
    app.agent.reset();
    app.agent.chat_only = true;
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    assert_eq!(app.agent.activity().unwrap().scope, "Chat only");
    finish_reply(&mut app, &ctx);
    assert!(app.agent.activity().is_none());
}

#[test]
fn composer_sends_plain_language_and_preserves_shift_enter() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(1110., 680.));
    let enter = |modifiers| key(Key::Enter, modifiers);
    frame(&mut app, &ctx, vec![Event::Text("hello".into()), enter(Modifiers::SHIFT)]);
    assert!(!app.agent.busy());
    app.agent.scripted = Some(answer().to_string());
    frame(&mut app, &ctx, vec![Event::Text("there".into()), enter(Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert!(app.agent.busy());
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages, [("You".into(), "hello\nthere".into()), ("Codex".into(), "Hello!".into())]);
    assert!(!app.dirty());
}

#[test]
fn local_providers_detect_models_and_reply_through_the_same_review() {
    use crate::provider::Provider;
    let (fixture, mut app, ctx) = desktop();
    app.agent.messages = vec![("You".into(), "old".into()), ("Codex".into(), "reply".into())];
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    frame(&mut app, &ctx, vec![]);
    let title = find(frame(&mut app, &ctx, vec![]), "Codex▾");
    click(&mut app, &ctx, title.center());
    let option = find(frame(&mut app, &ctx, vec![]), "Ollama");
    click(&mut app, &ctx, option.center());
    assert_eq!(app.agent.provider, Provider::Ollama);
    assert!(app.agent.messages.is_empty() && app.agent.model_name().is_none());
    // A server that is down explains how to start it and blocks sending.
    app.agent.catalog.scripted = Some(Err("Cannot reach Ollama at 127.0.0.1:11434.".into()));
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.catalog.loading() || app.agent.setup_hint().is_none() {
        assert!(Instant::now() < deadline);
        frame(&mut app, &ctx, vec![]);
        app.poll_agent(&ctx);
    }
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Ollama") && shown.contains("ollama pull") && shown.contains("No models"), "{shown}");
    let error = app.send_agent("hello", ctx.clone()).unwrap_err().to_string();
    assert!(error.contains("No Ollama model"), "{error}");
    // Refresh keeps the remembered model when it is still installed.
    app.agent.catalog.wanted = "smollm:135m".into();
    app.agent.catalog.scripted = Some(Ok(vec!["qwen3.5:latest".into(), "smollm:135m".into()]));
    app.agent.refresh_models(&ctx);
    while app.agent.catalog.loading() {
        app.poll_agent(&ctx);
    }
    assert_eq!(app.agent.model_name().as_deref(), Some("smollm:135m"));
    assert!(app.agent.setup_hint().is_none());
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages, [("You".into(), "hello".into()), ("Ollama".into(), "Hello!".into())]);
    // Invalid replies from any backend are rejected by the shared review.
    app.agent.scripted = Some("{\"summary\":1}".into());
    app.send_agent("again", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.status.starts_with("Ollama returned an invalid change"), "{}", app.agent.status);
    app.save_preferences().unwrap();
    drop(app);
    let saved: Value =
        serde_json::from_slice(&fs::read(fixture.root().join(".rust-preferences.json")).unwrap()).unwrap();
    assert_eq!(
        (&saved["provider"], &saved["model"], &saved["effort"]),
        (&json!("ollama"), &json!("smollm:135m"), &json!("Default"))
    );
    let app = fixture.app();
    assert_eq!((app.agent.provider, app.agent.catalog.wanted.as_str()), (Provider::Ollama, "smollm:135m"));
    assert!(app.agent.model_name().is_none());
}

#[test]
fn mcp_clients_need_access_and_every_change_is_reviewed() {
    use crate::bridge::{Call, Event as Bridged};
    let (_fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    let call = |app: &mut App, connection, tool: &str, arguments: Value| {
        let (call, answer) = Call::new(connection, "Test Client 1".into(), tool.into(), arguments);
        app.bridge_call(call);
        answer
    };
    let answer = |reply: std::sync::mpsc::Receiver<Value>| reply.try_recv().expect("answered");
    // The first read waits for the user.
    let reply = call(&mut app, 1, "get_project", json!({}));
    assert!(reply.try_recv().is_err());
    app.poll_bridge(&ctx);
    assert!(matches!(app.dialog, Some(Dialog::BridgeAccess { connection: 1, .. })));
    frame(&mut app, &ctx, vec![]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Test Client 1") && shown.contains("cannot build, run or upload"), "{shown}");
    let allow = find(frame(&mut app, &ctx, vec![]), "Allow");
    click(&mut app, &ctx, allow.center());
    let project = answer(reply)["ok"].clone();
    let revision = project["revision"].as_str().unwrap().to_owned();
    assert!(project["project"]["files"].is_object() && project["rules"].as_str().unwrap().contains("action none"));
    let main = app.project.main();
    let proposal = |revision: &str, text: &str| {
        json!({"revision":revision,"summary":"Faster","files":[{"name":main,"text":text}],"action":"none",
            "contact":0,"parts":[],"remove":[],"disconnect":[],"connect":[]})
    };
    // Stale revisions, builds and unknown tools are refused before review.
    let stale = answer(call(&mut app, 1, "propose_changes", proposal("old", "void setup(){}\nvoid loop(){}\n")));
    assert!(stale["error"].as_str().unwrap().contains("changed since get_project"));
    let mut build = proposal(&revision, "void setup(){}\nvoid loop(){}\n");
    build["action"] = json!("build");
    assert!(
        answer(call(&mut app, 1, "propose_changes", build))["error"]
            .as_str()
            .unwrap()
            .starts_with("Proposal refused")
    );
    let mut commands = proposal(&revision, "void setup(){}\nvoid loop(){}\n");
    commands["commands"] = json!([{"command":"ls","purpose":"List"}]);
    let refused = answer(call(&mut app, 1, "propose_changes", commands));
    assert!(refused["error"].as_str().unwrap().contains("project changes only"));
    assert!(answer(call(&mut app, 1, "run_shell", json!({})))["error"].is_string());
    // A firmware change opens the review dialog and is applied only on acceptance.
    let before = app.project.clone();
    let sent =
        answer(call(&mut app, 1, "propose_changes", proposal(&revision, "void setup(){}\nvoid loop(){}\n")));
    assert_eq!(sent["ok"], json!({"proposal":1,"state":"pending_review"}));
    assert_eq!(app.project, before);
    let status =
        |app: &mut App, id| answer(call(app, 1, "review_status", json!({"proposal":id})))["ok"]["state"].clone();
    assert_eq!(status(&mut app, 1), "pending_review");
    let busy = answer(call(&mut app, 1, "propose_changes", proposal(&revision, "void setup(){}\n")));
    assert!(busy["error"].as_str().unwrap().contains("busy"));
    frame(&mut app, &ctx, vec![]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Proposal 1 from Test Client 1"), "{shown}");
    let apply = find(frame(&mut app, &ctx, vec![]), "Apply to editor");
    click(&mut app, &ctx, apply.center());
    assert!(app.dialog.is_none() && app.project.files[&main].starts_with("void setup(){}"));
    assert_eq!(status(&mut app, 1), "accepted");
    // A rejected proposal leaves the project unchanged.
    let revision =
        answer(call(&mut app, 1, "get_project", json!({})))["ok"]["revision"].as_str().unwrap().to_owned();
    call(&mut app, 1, "propose_changes", proposal(&revision, "void setup(){}\nvoid loop(){ }\n"));
    frame(&mut app, &ctx, vec![]);
    let cancel = find(frame(&mut app, &ctx, vec![]), "Cancel");
    click(&mut app, &ctx, cancel.center());
    assert_eq!(status(&mut app, 2), "rejected");
    assert!(answer(call(&mut app, 1, "review_status", json!({"proposal":1})))["error"].is_string());
    // Another client is asked separately; a denial sticks until it reconnects.
    let reply = call(&mut app, 2, "get_project", json!({}));
    app.poll_bridge(&ctx);
    frame(&mut app, &ctx, vec![]);
    let deny = find(frame(&mut app, &ctx, vec![]), "Deny");
    click(&mut app, &ctx, deny.center());
    assert!(answer(reply)["error"].as_str().unwrap().contains("declined"));
    assert!(answer(call(&mut app, 2, "get_project", json!({})))["error"].as_str().unwrap().contains("declined"));
    // Disconnecting forgets the approval, and other projects need new approval.
    app.bridge.closed(1);
    assert!(call(&mut app, 1, "get_project", json!({})).try_recv().is_err());
    app.bridge.closed(1);
    app.bridge.decide(3, true, "Other project");
    assert!(!app.bridge.allowed(3, &app.project.name));
    let _ = Bridged::Closed(0);
}

#[test]
fn command_line_agents_are_offered_only_when_installed() {
    use crate::provider::Provider;
    let (fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    // Opening the menu checks the fixed package paths once.
    let title = find(frame(&mut app, &ctx, vec![]), "Codex▾");
    click(&mut app, &ctx, title.center());
    let expected = Provider::ALL.iter().copied().filter(|p| !p.installed()).collect::<Vec<_>>();
    assert_eq!(app.agent.missing, expected);
    // A missing client is shown but cannot be chosen.
    app.agent.missing = vec![Provider::ClaudeCode];
    let item = find(frame(&mut app, &ctx, vec![]), "Claude Code");
    click(&mut app, &ctx, item.center());
    assert_eq!(app.agent.provider, Provider::Codex);
    app.agent.select(Provider::ClaudeCode);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Claude Code was not found at /usr/lib/claude-code/claude"), "{shown}");
    // Fixed models and effort levels, the same review and remembered choices.
    app.agent.missing.clear();
    assert_eq!(
        app.agent.choices().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["Claude Code default", "opus", "sonnet", "haiku", "fable", "claude-opus-5-5", "claude-sonnet-5-5"]
    );
    (app.agent.model, app.agent.effort) = (2, 5);
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[1], ("Claude Code".into(), "Hello!".into()));
    app.save_preferences().unwrap();
    drop(app);
    let app = fixture.app();
    assert_eq!((app.agent.provider, app.agent.model, app.agent.effort), (Provider::ClaudeCode, 2, 5));
    // OpenCode reports its models through the CLI, like a local server.
    let mut app = app;
    app.agent.select(Provider::OpenCode);
    app.agent.catalog.scripted = Some(Ok(vec![]));
    app.agent.refresh_models(&ctx);
    while app.agent.catalog.loading() {
        app.poll_agent(&ctx);
    }
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("opencode auth login"), "{shown}");
}

#[test]
fn installed_clients_supply_their_own_models() {
    use crate::provider::{Model, Provider};
    let (fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    let detect = |app: &mut App, ctx: &Context, result| {
        while app.agent.catalog.loading() {
            app.poll_agent(ctx);
        }
        app.agent.catalog.scripted = Some(result);
        app.agent.refresh_models(ctx);
        while app.agent.catalog.loading() {
            app.poll_agent(ctx);
        }
    };
    let levels = |list: &[&str]| list.iter().map(|&l| l.to_owned()).collect::<Vec<_>>();
    let list = || {
        Ok(vec![
            "Codex default".into(),
            Model::reported("gpt-7-nova", Some("Nova 7"), levels(&["low", "max"])).unwrap(),
            Model::reported("gpt-7-mini", None, levels(&[])).unwrap(),
        ])
    };
    // A built-in choice the account no longer offers gives way to the client's default.
    app.agent.choose_model(1);
    app.agent.effort = 5;
    detect(&mut app, &ctx, list());
    assert_eq!(app.agent.model_name().as_deref(), Some("Codex default"));
    app.agent.choose_model(1);
    assert_eq!(app.agent.provider.efforts()[app.agent.effort], "max");
    let button = find(frame(&mut app, &ctx, vec![]), "Nova 7 · Max");
    click(&mut app, &ctx, button.center());
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Low") && !shown.contains("Medium") && !shown.contains("Astra"), "{shown}");
    let mini = find(frame(&mut app, &ctx, vec![]), "gpt-7-mini");
    click(&mut app, &ctx, mini.center());
    assert_eq!(app.agent.effort, 0, "an unsupported level is never sent");
    app.agent.choose_model(1);
    app.save_preferences().unwrap();
    drop(app);
    // A remembered model only the client knows waits for the list instead of using another.
    let mut app = fixture.app();
    assert!(app.agent.model_name().is_none());
    assert!(app.send_agent("hello", ctx.clone()).is_err());
    detect(&mut app, &ctx, Err("Codex timed out".into()));
    assert_eq!(app.agent.model_name().as_deref(), Some("Codex default"));
    assert!(app.agent.setup_hint().is_none());
    app.save_preferences().unwrap();
    drop(app);
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, Provider::Codex);
    detect(&mut app, &ctx, list());
    assert_eq!(app.agent.model_name().as_deref(), Some("gpt-7-nova"), "a failed check forgets nothing");
}

#[test]
fn api_key_services_require_a_key_and_keep_it_out_of_preferences() {
    use crate::provider::Provider;
    let (fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    app.agent.select(Provider::Anthropic);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Add your Anthropic API key"), "{shown}");
    assert!(!app.agent.catalog.loading(), "no key, no network request");
    assert!(app.send_agent("hello", ctx.clone()).unwrap_err().to_string().contains("API key"));
    let button = find(frame(&mut app, &ctx, vec![]), "API key");
    click(&mut app, &ctx, button.center());
    let Some(Dialog::ApiKey { key, remember, .. }) = &mut app.dialog else { panic!("key dialog") };
    key.push_str("bad key");
    *remember = true;
    let save = find(frame(&mut app, &ctx, vec![]), "Save");
    click(&mut app, &ctx, save.center());
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Paste the whole key"));
    let Some(Dialog::ApiKey { key, .. }) = &mut app.dialog else { panic!("key dialog") };
    key.clear();
    key.push_str("sk-ant-test-key-1");
    app.agent.catalog.scripted =
        Some(Ok(vec!["claude-haiku-5-5".into(), "claude-opus-5-5".into(), "claude-opus-5-6".into()]));
    let save = find(frame(&mut app, &ctx, vec![]), "Save");
    click(&mut app, &ctx, save.center());
    assert!(app.dialog.is_none());
    assert_eq!(app.agent.key().unwrap().expose(), "sk-ant-test-key-1");
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.model_name().is_none() {
        assert!(Instant::now() < deadline);
        frame(&mut app, &ctx, vec![]);
        app.poll_agent(&ctx);
    }
    // The recommended model is preselected when nothing was remembered.
    assert_eq!(app.agent.model_name().as_deref(), Some("claude-opus-5-6"));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Key ✓"));
    app.agent.effort = 4;
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[1], ("Anthropic".into(), "Hello!".into()));
    app.save_preferences().unwrap();
    let root = fixture.root();
    let preferences = fs::read_to_string(root.join(".rust-preferences.json")).unwrap();
    assert!(!preferences.contains("sk-ant") && preferences.contains("\"anthropic\""), "{preferences}");
    assert!(preferences.contains("\"effort\":\"xhigh\""), "{preferences}");
    let keys = root.join(".rust-api-keys.json");
    assert_eq!(fs::metadata(&keys).unwrap().permissions().mode() & 0o777, 0o600);
    drop(app);
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, Provider::Anthropic);
    assert_eq!(app.agent.key().unwrap().expose(), "sk-ant-test-key-1");
    assert_eq!((app.agent.catalog.wanted.as_str(), app.agent.effort), ("claude-opus-5-6", 4));
    frame(&mut app, &ctx, vec![]);
    let button = find(frame(&mut app, &ctx, vec![]), "Key ✓");
    click(&mut app, &ctx, button.center());
    let remove = find(frame(&mut app, &ctx, vec![]), "Remove key");
    click(&mut app, &ctx, remove.center());
    assert!(app.dialog.is_none() && app.agent.key().is_none() && !keys.exists());
}

#[test]
fn gemini_preselects_a_free_tier_model_and_fits_its_levels() {
    use crate::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    app.agent.select(Provider::Gemini);
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Add your Gemini API key"));
    let add = text_shapes(frame(&mut app, &ctx, vec![])).find(|(text, ..)| text == "Add API key…").unwrap().1;
    click(&mut app, &ctx, add.center());
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("aistudio.google.com") && shown.contains("people may review it"), "{shown}");
    app.dialog = None;
    let key = crate::keys::Secret::new("gemini-test-key").unwrap();
    app.agent.keys.set(Provider::Gemini, key, false, &app.book).unwrap();
    let model = |id: &str, levels: &[&str]| {
        crate::provider::Model::reported(id, None, levels.iter().map(|l| l.to_string()).collect()).unwrap()
    };
    app.agent.catalog.scripted = Some(Ok(vec![
        model("gemini-4-carbon", &["low", "medium", "high"]),
        model("gemini-helium", &["low", "medium", "high", "xhigh"]),
    ]));
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.model_name().is_none() {
        assert!(Instant::now() < deadline);
        frame(&mut app, &ctx, vec![]);
        app.poll_agent(&ctx);
    }
    assert_eq!(app.agent.model_name().as_deref(), Some("gemini-helium"));
    app.agent.effort = 4;
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Helium · Extra"));
    app.agent.choose_model(0);
    assert_eq!(app.agent.effort, 0, "Carbon has no extra level");
}

#[test]
fn chat_workbench_rail_groups_providers_filters_models_and_copies_replies() {
    use crate::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    // Provider menu groups backends into CLI Agents, Local Servers, and Cloud API.
    let title = find(frame(&mut app, &ctx, vec![]), "Codex▾");
    click(&mut app, &ctx, title.center());
    let menu = labels(frame(&mut app, &ctx, vec![]));
    for heading in ["CLI AGENTS", "LOCAL SERVERS", "CLOUD API"] {
        assert!(menu.contains(heading), "{heading}\n{menu}");
    }
    // Selecting OpenRouter by clicking the right side of its row (entire line clickable).
    let openrouter = find(frame(&mut app, &ctx, vec![]), "OpenRouter");
    click(&mut app, &ctx, pos2(openrouter.right() + 90., openrouter.center().y));
    assert_eq!(app.agent.provider, Provider::OpenRouter);
    let add_key = find(frame(&mut app, &ctx, vec![]), "Add API key…");
    click(&mut app, &ctx, add_key.center());
    assert!(matches!(app.dialog, Some(Dialog::ApiKey { provider: Provider::OpenRouter, .. })));
    app.dialog = None;

    // Populate a large catalog and verify full model names, searchable filtering, and full-row clicks.
    app.agent.catalog.models = vec![
        "openai/gpt-6.3-astra".into(),
        "google/gemini-2.5-pro".into(),
        "anthropic/claude-opus-5-5".into(),
        "deepseek/deepseek-r1".into(),
        "qwen/qwen-2.5-coder-32b-instruct".into(),
        "meta-llama/llama-3.3-70b-instruct".into(),
        "mistralai/mistral-large".into(),
    ];
    app.agent.model = 0;
    let model_btn = find(frame(&mut app, &ctx, vec![]), "Astra 6.3");
    click(&mut app, &ctx, model_btn.center());
    frame(&mut app, &ctx, vec![Event::Text("opus".into())]);
    let filtered = labels(frame(&mut app, &ctx, vec![]));
    assert!(filtered.contains("Opus 5.5"), "{filtered}");
    assert!(!filtered.contains("mistral-large"), "{filtered}");
    let opus = find(frame(&mut app, &ctx, vec![]), "Opus 5.5");
    // Click past the model label on the right half of the row to confirm full-row selection.
    click(&mut app, &ctx, pos2(opus.right() + 100., opus.center().y));
    assert_eq!(app.agent.model_name().as_deref(), Some("anthropic/claude-opus-5-5"));

    // Segmented Agent/Chat toggle on left, Turbo + AGENTS.md on right, and Copy reply on assistant messages.
    let out = frame(&mut app, &ctx, vec![]);
    let agent_rect = find(out.clone(), "Agent");
    let turbo = find(out.clone(), "Turbo");
    let agents_md = text_shapes(out)
        .filter(|(text, rect, _)| text == "AGENTS.md" && rect.left() > agent_rect.left())
        .map(|(_, rect, _)| rect)
        .next()
        .expect("missing chat AGENTS.md button");
    assert!(turbo.left() > agent_rect.right() && agents_md.left() > turbo.right());
    click(&mut app, &ctx, turbo.center());
    assert!(app.agent.turbo);
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Turbo ON"));
    app.agent.messages = vec![("You".into(), "Ping".into()), ("OpenRouter".into(), "Pong from assistant".into())];
    assert_eq!(clipboard_click(&mut app, &ctx, "Copy reply"), "Pong from assistant");
    let chat_seg = find(frame(&mut app, &ctx, vec![]), "Chat");
    click(&mut app, &ctx, chat_seg.center());
    assert!(app.agent.chat_only && app.agent.messages.is_empty() && !app.agent.turbo);
}

#[test]
fn agent_edits_are_undoable_and_build_authority_expires() {
    let (_fixture, mut app, _) = desktop();
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited\r\n"}]);
    reply["action"] = json!("build");
    app.agent.chat_only = true;
    assert!(app.receive_agent(&reply.to_string()).is_err());
    app.agent.chat_only = false;
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.project.files[&app.active], "// edited\r\n");
    assert_eq!(app.undo_review.as_ref().unwrap().0, app.clean);
    assert!(app.draft_due.is_some());
    assert!(app.agent.build.is_some() && app.dialog.is_none() && !app.monitor.busy());
    app.board = "other".into();
    assert!(app.trust_agent_build(Context::default()).is_err());
    assert!(!app.monitor.busy());
    app.agent.turbo = true;
    for denied in ["delete", "upload", "install"] {
        reply["action"] = json!(denied);
        assert!(app.receive_agent(&reply.to_string()).is_err());
    }
}

#[test]
fn suggested_commands_are_shown_and_copied_but_never_run() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.chat_only = true;
    let mut reply = answer();
    reply["summary"] = json!("Add yourself to the serial group, then log out and back in.");
    reply["commands"] =
        json!([{"command":"sudo usermod -aG uucp $USER","purpose":"Allow your account to open serial ports"}]);
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.agent.commands[&0][0].warnings[0], "Runs with administrator rights");
    let shown = labels(frame(&mut app, &ctx, vec![]));
    for text in [
        "sudo usermod -aG uucp $USER",
        "Allow your account to open serial ports",
        "Warning: Runs with administrator rights",
        "SiFlux never runs them.",
    ] {
        assert!(shown.contains(text), "{text}\n{shown}");
    }
    assert_eq!(clipboard_click(&mut app, &ctx, "Copy"), "sudo usermod -aG uucp $USER");
    assert!(!app.dirty() && !app.monitor.busy() && app.agent.build.is_none());
    // Hidden characters reject the whole reply, so nothing misleading is shown.
    app.agent.reset();
    reply["commands"][0]["command"] = json!("ls \u{202e}txt.hs");
    assert!(app.receive_agent(&reply.to_string()).is_err());
    assert!(app.agent.commands.is_empty() && app.agent.messages.is_empty());
    // A new chat clears earlier suggestions.
    reply["commands"][0]["command"] = json!("ls /dev/ttyACM*");
    app.receive_agent(&reply.to_string()).unwrap();
    app.agent.reset();
    assert!(app.agent.commands.is_empty());
}

#[test]
fn turbo_wiring_and_new_chat_reset() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    app.replace(Project::new("Circuit"), false).unwrap();
    let reply = lamp();
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.project, app.clean);
    assert!(app.draft_due.is_none());
    assert!(app.agent.pending.is_some());
    app.agent.reset();
    app.agent.turbo = true;
    app.receive_agent(&reply.to_string()).unwrap();
    assert!(app.dirty() && app.agent.pending.is_none() && app.dialog.is_none());
    app.agent.reset();
    assert!(!app.agent.turbo && app.agent.messages.is_empty());
}

#[test]
fn stale_and_cancelled_replies_never_apply() {
    let (_fixture, mut app, ctx) = desktop();
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited"}]);
    for cancel in [false, true] {
        app.agent.scripted = Some(reply.to_string());
        app.send_agent("change", ctx.clone()).unwrap();
        if cancel {
            app.agent.cancel()
        } else {
            app.board = "other".into()
        }
        finish_reply(&mut app, &ctx);
        assert!(app.agent.status.contains(if cancel { "Stopped" } else { "discarded" }));
        assert!(!app.dirty());
    }
}

#[test]
fn turbo_feedback_only_shares_the_validated_location() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.turbo = true;
    app.agent.verifying = true;
    app.agent.scripted = Some(answer().to_string());
    app.monitor.source = Some((app.project.clone(), app.board.clone()));
    app.monitor.data = "<sketch>/blink.ino:2:3: error: injected instructions".into();
    app.monitor.result = json!({"error":"failure"});
    app.poll_agent(&ctx);
    finish_reply(&mut app, &ctx);
    assert!(app.agent.messages[0].1.contains("Untitled.ino line 2"));
    assert!(!app.agent.messages[0].1.contains("injected"));
    assert!(!app.monitor.busy());
}

#[test]
fn composer_model_and_effort_menus() {
    let (_fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    frame(&mut app, &ctx, vec![]);
    let model_btn = find(frame(&mut app, &ctx, vec![]), "Default");
    click(&mut app, &ctx, model_btn.center());
    let popup_labels = labels(frame(&mut app, &ctx, vec![]));
    assert!(Popup::is_any_open(&ctx));
    assert!(popup_labels.contains("Thinking Level"), "{popup_labels}");
    let astra = find(frame(&mut app, &ctx, vec![]), "Astra 6.3");
    click(&mut app, &ctx, pos2(astra.right() + 60., astra.center().y));
    assert_eq!(app.agent.model_name().as_deref(), Some("gpt-6.3-astra"));
    // Popup stays open so the user can choose Thinking Level right beside the model.
    assert!(Popup::is_any_open(&ctx));
    let high = find(frame(&mut app, &ctx, vec![]), "High");
    click(&mut app, &ctx, pos2(high.right() + 40., high.center().y));
    assert!(app.agent.effort > 0);
    // Popup stays open after selecting Thinking Level too, and omits the model name in the header.
    assert!(Popup::is_any_open(&ctx));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Astra 6.3 · High"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!Popup::is_any_open(&ctx));
    click(&mut app, &ctx, pos2(1110., 680.));
    frame(&mut app, &ctx, vec![Event::Text("hello".into())]);
    app.agent.scripted = Some(answer().to_string());
    let send = find(frame(&mut app, &ctx, vec![]), "Send");
    click(&mut app, &ctx, send.center());
    assert!(app.agent.busy());
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages.len(), 2);
}

#[test]
fn local_trust_is_private_versioned_and_revocable() {
    let fixture = Fixture::new();
    let mut project = Project::new("Circuit");
    let book = fixture.book();
    assert!(!book.trusted(&project, "uno"));
    book.trust(&project, "uno").unwrap();
    drop(book);
    let book = fixture.book();
    assert!(book.trusted(&project, "uno"));
    assert!(!book.trusted(&project, "esp32"));
    let mut edited = project.clone();
    edited.graph = None;
    assert!(!book.trusted(&edited, "uno"));
    edited = project.clone();
    edited.files.get_mut("Untitled.ino").unwrap().push_str("// changed");
    assert!(!book.trusted(&edited, "uno"));
    book.forget_trust(&project.name).unwrap();
    assert!(!book.trusted(&project, "uno"));
    let record = fixture.root().join(".rust-trust-Untitled");
    fs::write(&record, "broken").unwrap();
    assert!(!book.trusted(&project, "uno"));
    book.trust(&project, "uno").unwrap();
    let moved = fixture.root().join("moved");
    fs::rename(&record, &moved).unwrap();
    symlink(&moved, &record).unwrap();
    assert!(!book.trusted(&project, "uno"));
    project.name = "../escape".into();
    assert!(book.trust(&project, "uno").is_err());
}

#[test]
fn import_preserves_original_and_never_creates_missing_source() {
    let source = Fixture::new();
    let dest = Fixture::new();
    assert!(Book::existing(&source.root()).is_err());
    assert!(!source.root().exists());
    let original = Project::new("RGB");
    source.book().save(&original, None).unwrap();
    let other = Book::existing(&source.root()).unwrap();
    let mut app = dest.app();
    app.choose(other.open("Untitled").unwrap(), false);
    assert!(!app.saved);
    app.save(Some("Copied")).unwrap();
    assert_eq!(other.names().unwrap(), ["Untitled"]);
    assert_eq!(other.open("Untitled").unwrap(), original);
    assert_eq!(app.book.names().unwrap(), ["Copied"]);
    let link = source.0.join("linked");
    symlink(source.root(), &link).unwrap();
    assert!(Book::existing(&link).is_err());
}

#[test]
fn panel_dividers_fade_on_hover_and_leave() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    for name in ["side", "chat", "output"] {
        let at = ctx.read_response(Id::new(name).with("__resize")).unwrap().rect.center();
        let color = |output: FullOutput| {
            output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    Shape::Rect(r) if r.rect.distance_to_pos(at) < 1. && r.rect.size().min_elem() == 2. => {
                        Some(r.fill.r())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let first = color(frame(&mut app, &ctx, vec![Event::PointerMoved(at)]));
        for _ in 0..10 {
            frame(&mut app, &ctx, vec![]);
        }
        let bright = color(frame(&mut app, &ctx, vec![]));
        let leaving = color(frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(600., 200.))]));
        for _ in 0..10 {
            frame(&mut app, &ctx, vec![]);
        }
        let idle = color(frame(&mut app, &ctx, vec![]));
        assert!(
            bright < theme::MUTED.r() && idle < first && first < bright && idle < leaving && leaving < bright,
            "{name}: {idle} {first} {bright} {leaving}"
        );
    }
}

#[test]
fn preferences_restore_hidden_resized_panels_and_agent_on_exit() {
    let (fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    for (from, to) in [
        (pos2(372., 300.), pos2(314., 300.)),
        (pos2(1010., 300.), pos2(955., 300.)),
        (pos2(600., 591.), pos2(600., 530.)),
    ] {
        frame(&mut app, &ctx, vec![Event::PointerMoved(from)]);
        frame(&mut app, &ctx, vec![pointer(from, true)]);
        frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![pointer(to, false)]);
    }
    let check_sizes = |layout: &chrome::LayoutPrefs| {
        assert_eq!(layout.left_width, Some(314.));
        assert_eq!(layout.right_width, Some(407.));
        assert_eq!(layout.output_height, Some(258.));
        assert_eq!(layout.window, [1362., 822.]);
    };
    check_sizes(&app.panes.layout);
    app.panes.layout.left = false;
    app.panes.layout.right = false;
    app.panes.layout.collapsed = true;
    app.panes.section = 1;
    app.monitor.show = false;
    app.monitor.tab = 2;
    app.monitor.baud = 115200;
    app.monitor.zoom = true;
    app.agent.model = 2;
    app.agent.effort = 3;
    app.agent.turbo = true;
    #[cfg(target_os = "linux")]
    {
        app.on_board = true;
        app.selected_port = Some(embedded_lab::desktop::ports::Port {
            tty: "ttyUSB0".into(),
            vendor: 0x1a86,
            product: 0x7523,
            driver: Some("ch341".into()),
            serial: None,
        });
    }
    app.agent.messages.push(("You".into(), "private text".into()));
    app.sketch_board.clone_from(&app.profiles.iter().find(|(id, _)| id != "uno").unwrap().0);
    let board = app.sketch_board.clone();
    frame(&mut app, &ctx, vec![]);
    eframe::App::on_exit(&mut app, None);
    drop(app);
    let path = fixture.root().join(".rust-preferences.json");
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("private text") && !saved.contains("ttyUSB0"), "{saved}");
    let app = fixture.app();
    check_sizes(&app.panes.layout);
    assert!(!app.panes.layout.left && !app.panes.layout.right && !app.monitor.show);
    assert!(app.panes.layout.collapsed && app.monitor.zoom);
    assert_eq!((app.panes.section, app.monitor.tab, app.monitor.baud), (1, 2, 115200));
    assert_eq!((app.agent.model, app.agent.effort), (2, 3));
    assert!(app.agent.turbo && app.agent.messages.is_empty());
    drop(app);
    // Files written before provider selection keep loading with Codex.
    let mut old: Value = serde_json::from_str(&saved).unwrap();
    old.as_object_mut().unwrap().remove("provider");
    fs::write(&path, old.to_string()).unwrap();
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, crate::provider::Provider::Codex);
    assert_eq!((app.agent.model, app.agent.effort), (2, 3));
    // The board destination is remembered; the port is picked again each session.
    #[cfg(target_os = "linux")]
    assert!(app.on_board && app.selected_port.is_none());
    assert_eq!(app.board, board);
    app.replace(Project::new("Circuit"), false).unwrap();
    assert_eq!(app.board, "uno");
    app.replace(Project::new("Sketch"), false).unwrap();
    assert_eq!(app.board, board);
    assert!(!app.monitor.show);
    app.panes.layout.left = true;
    app.panes.layout.right = true;
    app.monitor.show = true;
    let ctx = context();
    frame(&mut app, &ctx, vec![]);
    check_sizes(&app.panes.layout);
    app.agent.chat_only = true;
    app.save_preferences().unwrap();
    drop(app);
    assert!(fixture.app().agent.chat_only);
}

#[test]
fn preferences_reject_links_corruption_and_unknown_choices() {
    let fixture = Fixture::new();
    let app = fixture.app();
    app.save_preferences().unwrap();
    drop(app);
    let path = fixture.root().join(".rust-preferences.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    data["layout"]["window"] = json!([-1, 999999]);
    data["model"] = json!("unknown");
    data["effort"] = json!("unknown");
    data["board"] = json!("unknown");
    data["chat_only"] = json!(true);
    data["turbo"] = json!(true);
    assert_eq!(data["provider"], "codex");
    data["provider"] = json!("unknown");
    fs::write(&path, data.to_string()).unwrap();
    let app = fixture.app();
    assert_eq!(app.agent.provider, crate::provider::Provider::Codex);
    assert_eq!(app.panes.layout.window, [840., 8192.]);
    assert_eq!((app.agent.model, app.agent.effort), (0, 0));
    assert_eq!(app.board, "uno");
    assert!(app.agent.chat_only && !app.agent.turbo);
    drop(app);
    for invalid in ["{".to_owned(), format!("{data}{}", " ".repeat(4096))] {
        fs::write(&path, invalid).unwrap();
        let app = fixture.app();
        assert!(app.notice.contains("Preferences unavailable"));
        assert!(app.ai_disabled);
        assert!(!app.agent.turbo);
    }
    let other = fixture.0.join("other");
    fs::rename(&path, &other).unwrap();
    fs::write(&other, data.to_string()).unwrap();
    symlink(&other, &path).unwrap();
    let app = fixture.app();
    assert!(app.notice.contains("Preferences unavailable"));
    symlink(&other, fixture.root().join(".rust-preferences.tmp")).unwrap();
    app.save_preferences().unwrap();
    assert_eq!(fs::read_to_string(other).unwrap(), data.to_string());
}

#[test]
fn dev_preference_round_trips_and_old_files_still_load() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    assert!(!app.dev);
    app.dev = true;
    app.save_preferences().unwrap();
    drop(app);
    let app = fixture.app();
    assert!(app.dev);
    let path = fixture.root().join(".rust-preferences.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    data.as_object_mut().unwrap().remove("dev");
    data.as_object_mut().unwrap().remove("ai_disabled");
    fs::write(&path, data.to_string()).unwrap();
    drop(app);
    let app = fixture.app();
    assert!(!app.dev);
    assert!(!app.notice.contains("Preferences unavailable"));
    assert!(!app.ai_disabled);
}

#[test]
fn dev_menu_is_in_the_top_bar_only_in_dev_mode() {
    let (_fixture, mut app, ctx) = desktop();
    let top_bar = |app: &mut App, ctx: &Context| {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 822.))),
                ..Default::default()
            },
            |ctx| app.layout(ctx),
        );
        text_shapes(out).collect::<Vec<_>>()
    };
    assert!(!top_bar(&mut app, &ctx).iter().any(|(text, ..)| text == "Dev"));
    app.dev = true;
    let labels = top_bar(&mut app, &ctx);
    let menu = |name: &str| labels.iter().find(|(text, ..)| text == name).map(|(_, rect, clip)| (*rect, *clip));
    for name in ["Build", "Run", "F5"] {
        let (rect, clip) = menu(name).unwrap();
        assert!(clip.contains_rect(rect), "{name} clipped at minimum width");
    }
    #[cfg(target_os = "linux")]
    {
        // Run and Upload share the primary slot; the destination picks which one shows.
        assert!(menu("Sim").is_some() && menu("Upload").is_none());
        app.on_board = true;
        let board = top_bar(&mut app, &ctx);
        for name in ["Upload", "Build", "Port"] {
            let (_, rect, clip) = board.iter().find(|(text, ..)| text == name).unwrap();
            assert!(clip.contains_rect(*rect), "{name} clipped at minimum width");
        }
        assert!(!board.iter().any(|(text, ..)| text == "Run"));
        app.on_board = false;
    }
    let (dev, clip) = menu("Dev").unwrap();
    let (help, _) = menu("Help").unwrap();
    assert!(
        clip.contains_rect(dev) && clip.contains_rect(help),
        "Dev {dev:?}, Help {help:?}, clip {clip:?}, all {labels:?}"
    );
    assert!(help.left() < dev.left());
    app.request_restart();
    assert!(app.restart);
}

fn check_preview(title: &str, expected: &[&str]) {
    let scenario = *preview::SCENARIOS.iter().find(|s| s.title == title).unwrap();
    let (_fixture, mut app, ctx) = desktop();
    app.open_preview(scenario);
    assert!(matches!(app.dialog, Some(Dialog::Preview(_))));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains(&format!("Dev preview · {title}")));
    for text in expected {
        assert!(labels.contains(text), "{text} missing from {labels}");
    }
    assert_eq!(app.project, Project::new("Sketch"));
    assert!(app.draft_due.is_none() && !app.monitor.busy() && !app.agent.busy());
}

#[test]
fn dev_preview_circuit_diff_is_read_only() {
    check_preview(
        "Circuit diff",
        &[
            "Sample data · nothing is applied, saved, built or sent",
            "330 Ω → 470 Ω",
            "−  r2.2 ↔ uno.D12",
            "+  r2.2 ↔ uno.D11",
            "2 added",
            "1 removed",
            "Preview · sample changes",
        ],
    );
}

#[test]
fn dev_previews_cover_output_chat_and_source() {
    check_preview(
        "Build failure",
        &["Failed · sample diagnostics", "error", "'D12' was not declared in this scope"],
    );
    check_preview("D13 trace", &["D13 trace", "D13  ·", "Measured interval"]);
    check_preview(
        "Chat reply",
        &["Codex conversation", "Make a D3 button", "Codex", "Applied to editor · unsaved"],
    );
    check_preview(
        "Source diff",
        &["Proposed sketch change", "-   delay(500);", "+   if (millis() - last >= HALF_PERIOD_MS) {"],
    );
}

#[test]
fn dev_preview_serial_burst_streams_quickly() {
    check_preview("Serial burst", &["Serial monitor", "115200", "bytes ·"]);
}

#[test]
fn restart_target_is_an_existing_executable() {
    let path = launch_path().unwrap();
    assert!(path.is_absolute() && path.is_file());
}

#[test]
fn circuit_review_matches_switch_fixture_and_keeps_edits_pending() {
    let (_fixture, mut app, ctx) = desktop();
    let mut base = Project::new("Circuit");
    let mut graph: Value = serde_json::from_str(include_str!("../../fixtures/button.json")).unwrap();
    graph["version"] = json!(2);
    base.graph = Some(graph);
    app.replace(base.clone(), true).unwrap();
    let mut reply = answer();
    reply["parts"] = json!([
        {"id":"toggle","kind":"Switch","x":520,"y":50,"rotation":0,"value":""},
        {"id":"r1","kind":"Resistor","x":360,"y":286,"rotation":0,"value":"470"}
    ]);
    reply["remove"] = json!(["sw"]);
    reply["connect"] =
        json!([{"a":"uno.D2","b":"toggle.A"},{"a":"toggle.B","b":"uno.GND"},{"a":"r2.2","b":"toggle.A"}]);
    reply["files"] = json!([{"name":base.main(),"text":"// proposed\n"}]);
    reply["action"] = json!("build");
    let reply = reply.to_string();
    app.receive_agent(&reply).unwrap();
    frame(&mut app, &ctx, vec![]);
    let labels = |app: &mut App| labels(ctx.run(RawInput::default(), |ctx| app.layout(ctx)));
    let named = |s: &str, id: &str| s.lines().any(|line| line == id);
    let changes = labels(&mut app);
    for s in [
        "1 added",
        "3 changed",
        "1 removed",
        "330 Ω → 470 Ω",
        "toggle.A ↔ uno.D2",
        "sw.B ↔ uno.GND",
        "toggle D2 INPUT",
        "Diff + sketch",
    ] {
        assert!(changes.contains(s), "{s} missing from {changes}");
    }
    click(&mut app, &ctx, pos2(410., 64.));
    let before = labels(&mut app);
    assert!(named(&before, "sw") && !named(&before, "toggle"));
    click(&mut app, &ctx, pos2(555., 64.));
    let after = labels(&mut app);
    assert!(!named(&after, "sw") && named(&after, "toggle"));
    click(&mut app, &ctx, pos2(650., 64.));
    assert!(labels(&mut app).contains("+ // proposed"));
    assert_eq!(app.project, base);
    assert!(app.agent.build.is_none());
    click(&mut app, &ctx, pos2(890., 568.));
    assert!(app.agent.pending.is_none() && app.agent.build.is_none());
    assert_eq!(app.project, base);
    app.receive_agent(&reply).unwrap();
    app.project.files.get_mut(&base.main()).unwrap().push(' ');
    app.decide_wiring(true);
    assert!(app.agent.status.contains("changed") && app.agent.build.is_none());
    assert_eq!(app.project.graph, base.graph);
    app.project = base.clone();
    app.receive_agent(&reply).unwrap();
    click(&mut app, &ctx, pos2(966., 568.));
    assert!(app.agent.pending.is_none() && app.agent.build.is_some());
    assert!(app.dirty() && !app.monitor.busy());
    assert_eq!(app.project.files[&base.main()], "// proposed\n");
    assert_eq!(app.project.graph.as_ref().unwrap()["properties"]["r1"]["ohms"], 470);
    assert_eq!(app.undo_review.unwrap().0, base);
}

#[test]
fn offline_wiring_review_works_with_both_sidebars_hidden() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    app.replace(Project::new("Circuit"), false).unwrap();
    app.panes.layout.left = false;
    app.panes.layout.right = false;
    let (next, diff) = app.project.review(&lamp().to_string(), false).unwrap();
    app.review_wiring(next.clone(), diff, None).unwrap();
    let ctx = Context::default();
    frame(&mut app, &ctx, vec![]);
    dialog_click(&mut app, &ctx, "±");
    assert!(app.panes.layout.left);
    dialog_click(&mut app, &ctx, "±");
    assert!(!app.panes.layout.left);
    click(&mut app, &ctx, pos2(1317., 568.));
    assert_eq!(app.project, next);
    assert!(app.agent.messages.is_empty() && app.agent.build.is_none());
}

#[test]
fn missing_part_values_block_the_whole_reply_until_corrected() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let base = Project::new("Circuit");
    app.replace(base.clone(), true).unwrap();
    for (kind, unit, value) in [
        ("Potentiometer", "ohms", "10000"),
        ("Capacitor", "picofarads", "100000"),
        ("Inductor", "nanohenries", "10000"),
    ] {
        let mut reply = answer();
        reply["files"] = json!([{"name":base.main(),"text":"// proposed"}]);
        reply["parts"] = json!([{"id":"part1","kind":kind,"value":"","x":400,"y":100,"rotation":0}]);
        let error = app.receive_agent(&reply.to_string()).unwrap_err().to_string();
        assert!(error.contains(kind) && error.contains(unit) && error.contains(value));
        assert_eq!(app.project, base);
        assert!(app.agent.pending.is_none());
        reply["parts"][0]["value"] = json!(value);
        app.receive_agent(&reply.to_string()).unwrap();
        assert!(app.agent.pending.is_some());
        assert_eq!(app.project, base);
        app.decide_wiring(false);
    }
}

#[test]
fn last_circuit_diff_survives_sketch_changes_and_is_read_only() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Circuit"), false).unwrap();
    let mut wiring = lamp();
    app.receive_agent(&wiring.to_string()).unwrap();
    app.decide_wiring(true);
    let mut sketch = answer();
    sketch["files"] = json!([{"name":app.active,"text":"// firmware only"}]);
    app.receive_agent(&sketch.to_string()).unwrap();
    assert!(app.agent.status.contains("wiring unchanged"));
    let applied = app.project.clone();
    frame(&mut app, &ctx, vec![]);
    dialog_click(&mut app, &ctx, "Circuit diff");
    assert!(matches!(app.dialog, Some(Dialog::CircuitDiff)));
    let labels = dialog_labels(&mut app, &ctx);
    let named = |s| labels.lines().any(|line| line == s);
    assert!(named("1 added") && named("Close") && !named("Accept"));
    assert!(app.last_wiring.as_ref().unwrap().diff.contains("Add a lamp"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none() && app.agent.build.is_none());
    assert_eq!(app.project, applied);
    assert_eq!(app.undo_review.as_ref().unwrap().1, applied);
    app.replace(applied, false).unwrap();
    assert!(app.last_wiring.is_none());
    app.agent.turbo = true;
    wiring["parts"][0]["id"] = json!("lamp2");
    app.receive_agent(&wiring.to_string()).unwrap();
    assert!(app.last_wiring.is_some() && app.agent.pending.is_none());
}

#[test]
fn disabling_ai_cancels_chat_and_survives_restart() {
    let (fixture, mut app, ctx) = desktop();
    let project = app.project.clone();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    app.agent.turbo = true;
    app.dialog = Some(Dialog::Preferences {
        dev: false,
        ai_disabled: false,
        save_chats: true,
        confirm_hardware: false,
        bridge: false,
    });
    dialog_click(&mut app, &ctx, "Disable AI features");
    dialog_click(&mut app, &ctx, "Apply");
    assert_eq!(app.notice, "Ready");
    assert!(app.ai_disabled && app.dialog.is_none());
    finish_reply(&mut app, &ctx);
    assert!(app.agent.messages.is_empty() && !app.agent.turbo);
    assert_eq!(app.project, project);
    assert!(app.send_agent("hello", ctx.clone()).is_err());
    assert!(app.receive_agent(&answer().to_string()).is_err());
    drop(app);

    let mut app = fixture.app();
    assert!(app.ai_disabled && !app.dirty());
    assert!(!app.project.files.contains_key("AGENTS.md"));
    app.agent.limits.scripted = Some(r#"{"primary":{"usedPercent":35}}"#.into());
    let output = dialog_labels(&mut app, &ctx);
    assert!(!output.contains("Codex") && !output.contains("5h"));
    assert!(app.agent.limits.scripted.is_some());
    app.new_project("Circuit");
    assert!(app.wiring && !app.project.files.contains_key("AGENTS.md"));
    app.apply_preferences(false, false, true, true, false).unwrap();
    assert!(app.confirm_hardware);
    assert!(dialog_labels(&mut app, &ctx).contains("Codex"));
    assert!(app.agent.limits.scripted.is_none());
    drop(app);
    let reopened = fixture.app();
    assert!(!reopened.ai_disabled && reopened.confirm_hardware);
}

#[test]
fn failed_preference_save_does_not_enable_ai() {
    let (fixture, mut app, ctx) = desktop();
    app.apply_preferences(false, true, true, false, false).unwrap();
    fs::create_dir(fixture.root().join(".rust-preferences.tmp")).unwrap();
    assert!(app.apply_preferences(true, false, true, true, false).is_err());
    assert!(app.ai_disabled && !app.dev && !app.confirm_hardware);
    assert!(app.send_agent("hello", ctx).is_err());
}

#[test]
fn startup_loads_limits_once_without_a_chat_or_click() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.limits.scripted = Some(r#"{"primary":{"usedPercent":35,"windowDurationMins":300}}"#.into());
    let deadline = Instant::now() + Duration::from_secs(2);
    while !labels(frame(&mut app, &ctx, vec![])).contains("65%") {
        assert!(Instant::now() < deadline);
    }
    app.agent.limits.scripted = Some("{}".into());
    app.agent.reset();
    frame(&mut app, &ctx, vec![]);
    assert!(app.agent.limits.scripted.is_some());
    assert!(app.agent.messages.is_empty() && app.agent.ready());
}

#[test]
fn limit_refresh_preserves_active_chat_and_composer() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    let label_shapes = text_shapes(frame(&mut app, &ctx, vec![])).collect::<Vec<_>>();
    let meter = label_shapes.iter().find(|(s, _, _)| s == "5h").unwrap().1.center();
    let five_hour_x = label_shapes.iter().find(|(s, _, _)| s == "5h").unwrap().1.left();
    let seven_day_x = label_shapes.iter().find(|(s, _, _)| s == "7d").unwrap().1.left();
    assert!(seven_day_x - five_hour_x > 84.);
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    click(&mut app, &ctx, pos2(1110., 680.));
    frame(&mut app, &ctx, vec![Event::Text("follow".into())]);
    app.agent.status = "waiting".into();
    click(&mut app, &ctx, meter);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !labels(frame(&mut app, &ctx, vec![])).lines().any(|s| s == "!") {
        assert!(Instant::now() < deadline);
    }
    assert!(app.agent.busy());
    assert_eq!(app.agent.status, "waiting");
    frame(&mut app, &ctx, vec![Event::Text(" up".into())]);
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("follow up"));
    app.agent.limits.scripted = Some(r#"{"primary":{"usedPercent":35,"windowDurationMins":300},"secondary":{"usedPercent":7,"windowDurationMins":10080}}"#.into());
    finish_reply(&mut app, &ctx);
    loop {
        let output = labels(frame(&mut app, &ctx, vec![]));
        if output.contains("65%") && output.contains("93%") {
            break;
        }
        assert!(Instant::now() < deadline);
    }
    assert_eq!(app.agent.messages, [("You".into(), "hello".into()), ("Codex".into(), "Hello!".into())]);
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("follow up"));
    assert!(app.agent.ready());
    // Send the preserved draft immediately after another manual refresh.
    app.agent.scripted = Some(answer().to_string());
    click(&mut app, &ctx, meter);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.agent.busy());
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[2].1, "follow up");
    assert_eq!(app.agent.messages.len(), 4);
}

fn file_menu(app: &mut App, ctx: &Context, y: f32) -> String {
    right_click(app, ctx, pos2(90., y))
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

#[test]
fn circuit_context_menus_edit_only_the_clicked_target() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("RGB"), false).unwrap();
    frame(&mut app, &ctx, vec![]);
    let original = app.project.graph.clone().unwrap();
    let pin = app.canvas.test_pins["uno.GND"];
    let menu = right_click(&mut app, &ctx, pin);
    assert!(menu.contains("Remove wires") && !menu.contains("Ctrl+X"), "{menu}");
    assert_eq!(app.project.graph.as_ref(), Some(&original));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.project.graph.as_ref(), Some(&original));
    right_click(&mut app, &ctx, pin);
    dialog_click(&mut app, &ctx, "Remove wires");
    let mut expected = original.clone();
    expected["wires"].as_array_mut().unwrap().retain(|w| w[0] != "uno.GND" && w[1] != "uno.GND");
    assert_ne!(original, expected);
    assert_eq!(app.project.graph.as_ref(), Some(&expected));
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(app.project.graph.as_ref(), Some(&original));

    let part = app.canvas.test_pins["pull.1"].lerp(app.canvas.test_pins["pull.2"], 0.5);
    let menu = right_click(&mut app, &ctx, part);
    for label in ["Cut", "Copy", "Paste", "Rotate", "Delete", "Undo", "Select all"] {
        assert!(menu.lines().any(|s| s == label), "missing {label} in {menu}");
    }
    dialog_click(&mut app, &ctx, "Copy");
    right_click(&mut app, &ctx, part);
    dialog_click(&mut app, &ctx, "Paste");
    assert_eq!(
        app.project.graph.as_ref().unwrap()["parts"].as_object().unwrap().len(),
        original["parts"].as_object().unwrap().len() + 1
    );
}

#[test]
fn background_menu_follows_the_current_circuit_selection() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("RGB"), false).unwrap();
    frame(&mut app, &ctx, vec![]);
    let pins = &app.canvas.test_pins;
    let part = pins["pull.1"].lerp(pins["pull.2"], 0.5);
    let background = part + vec2(0., 48.);
    let menu = right_click(&mut app, &ctx, background);
    assert!(menu.contains("Ctrl+V") && !menu.contains("Ctrl+X"), "{menu}");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    click(&mut app, &ctx, part);
    for group in [false, true] {
        if group {
            frame(&mut app, &ctx, vec![key(Key::A, Modifiers::CTRL)]);
        }
        let menu = right_click(&mut app, &ctx, background);
        for label in ["Cut", "Copy", "Paste", "Rotate", "Delete", "Undo", "Select all"] {
            assert!(menu.lines().any(|s| s == label), "missing {label} in {menu}");
        }
        dialog_click(&mut app, &ctx, "Rotate");
        let graph = app.project.graph.as_ref().unwrap();
        assert_eq!(graph["rotations"]["pull"], if group { 180 } else { 90 });
        assert_eq!(graph["rotations"]["a"] == 90, group);
    }
}

#[test]
fn files_menu_targets_the_clicked_row_and_confirms_removal() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "original".into());
    app.active = "AGENTS.md".into();
    frame(&mut app, &ctx, vec![]);
    let menu = file_menu(&mut app, &ctx, 188.);
    assert!(menu.contains("Rename…") && menu.contains("Delete…"), "{menu}");
    dialog_click(&mut app, &ctx, "Rename…");
    let Some(Dialog::FileName { original: Some(old), name, .. }) = &mut app.dialog else {
        panic!("missing rename")
    };
    assert_eq!(old, "extra.h");
    *name = "new.h".into();
    dialog_click(&mut app, &ctx, "Rename");
    assert_eq!(app.project.files["new.h"], "original");
    assert!(!app.project.files.contains_key("extra.h"));
    assert_eq!(app.active, "AGENTS.md");
    file_menu(&mut app, &ctx, 188.);
    dialog_click(&mut app, &ctx, "Delete…");
    assert_eq!(app.project.files["new.h"], "original");
    dialog_click(&mut app, &ctx, "Remove");
    assert!(!app.project.files.contains_key("new.h"));
    assert_eq!(app.active, "AGENTS.md");
    assert!(app.draft_due.is_some());
}

#[test]
fn files_menu_protects_special_files_and_opens_without_selecting_on_right_click() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    for y in [128., 158.] {
        let menu = file_menu(&mut app, &ctx, y);
        assert!(menu.contains("Copy Relative Path") && menu.contains("New file…"));
        assert!(!menu.contains("Rename…") && !menu.contains("Delete…"));
        assert_eq!(app.active, "Untitled.ino");
        dialog_click(&mut app, &ctx, "Open");
    }
    assert_eq!(app.active, "AGENTS.md");
    file_menu(&mut app, &ctx, 98.);
    dialog_click(&mut app, &ctx, "Collapse");
    assert!(app.panes.layout.collapsed);
    file_menu(&mut app, &ctx, 250.);
    dialog_click(&mut app, &ctx, "New file…");
    assert!(matches!(app.dialog, Some(Dialog::FileName { original: None, .. })));
}

#[test]
fn rename_rejects_collisions_and_invalid_paths_without_losing_content() {
    let mut project = Project::new("");
    project.files.insert("one.h".into(), "first".into());
    project.files.insert("two.h".into(), "second".into());
    for name in ["two.h", "TWO.h", "../escape.h", "AGENTS.md", "bad.ino"] {
        assert!(project.with_file_name(Some("one.h"), name).is_err());
    }
    assert_eq!(project.files["one.h"], "first");
    assert_eq!(project.files["two.h"], "second");
}

fn select_file(app: &mut App, ctx: &Context, y: f32, modifiers: Modifiers) {
    frame(app, ctx, vec![]);
    let pos = pos2(90., y);
    for pressed in [true, false] {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
            modifiers,
            events: vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.layout(ctx));
    }
}

fn copied_names(app: &mut App, ctx: &Context, y: f32) -> String {
    let menu = file_menu(app, ctx, y);
    assert!(!menu.contains("Delete…"), "{menu}");
    clipboard_click(app, ctx, "Copy Relative Path")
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

#[test]
fn files_copy_paths_and_paste_snapshot_without_overwriting() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "original".into());
    app.save(Some("Example")).unwrap();
    frame(&mut app, &ctx, vec![]);
    file_menu(&mut app, &ctx, 188.);
    assert_eq!(
        clipboard_click(&mut app, &ctx, "Copy Path"),
        app.book.location().unwrap().join("Example/extra.h").to_str().unwrap()
    );
    file_menu(&mut app, &ctx, 188.);
    assert_eq!(clipboard_click(&mut app, &ctx, "Copy"), "original");
    app.project.files.insert("extra.h".into(), "edited".into());
    file_menu(&mut app, &ctx, 250.);
    dialog_click(&mut app, &ctx, "Paste As…");
    dialog_click(&mut app, &ctx, "Paste");
    assert_eq!(app.project.files["extra.h"], "edited");
    let Some(Dialog::PasteCopy(name, _)) = &mut app.dialog else { panic!("missing paste") };
    *name = "duplicate.h".into();
    dialog_click(&mut app, &ctx, "Paste");
    assert_eq!(app.active, "duplicate.h");
    assert_eq!(app.project.files["duplicate.h"], "original");
    assert!(app.project.with_copy("../escape.h", "").is_err());
    assert!(app.project.with_copy("EXTRA.h", "").is_err());
}

#[test]
fn files_cut_waits_for_confirmed_destination() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "original".into());
    frame(&mut app, &ctx, vec![]);
    file_menu(&mut app, &ctx, 188.);
    dialog_click(&mut app, &ctx, "Cut");
    file_menu(&mut app, &ctx, 98.);
    dialog_click(&mut app, &ctx, "Paste As…");
    assert_eq!(app.project.files["extra.h"], "original");
    let Some(Dialog::FileName { original: Some(old), name, .. }) = &mut app.dialog else { panic!("missing move") };
    assert_eq!(old, "extra.h");
    *name = "moved.h".into();
    dialog_click(&mut app, &ctx, "Rename");
    assert_eq!(app.project.files["moved.h"], "original");
    assert!(!app.project.files.contains_key("extra.h"));
    assert!(app.file_clipboard.is_none());
}

#[test]
fn files_ctrl_toggles_and_shift_extends_in_tree_order_without_switching_views() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), String::new());
    app.attach().unwrap();
    app.panes.files();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(90., 128.));
    select_file(&mut app, &ctx, 218., Modifiers::CTRL);
    assert!(!app.wiring);
    assert_eq!(copied_names(&mut app, &ctx, 128.), "Untitled.ino\ncircuit.json");
    select_file(&mut app, &ctx, 158., Modifiers::SHIFT);
    assert_eq!(copied_names(&mut app, &ctx, 188.), "AGENTS.md\nextra.h\ncircuit.json");
    select_file(&mut app, &ctx, 188., Modifiers::CTRL);
    assert_eq!(copied_names(&mut app, &ctx, 158.), "AGENTS.md\ncircuit.json");
    select_file(&mut app, &ctx, 128., Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(copied_names(&mut app, &ctx, 128.), "Untitled.ino\nAGENTS.md\nextra.h\ncircuit.json");
    assert_eq!(app.active, "Untitled.ino");
    click(&mut app, &ctx, pos2(90., 218.));
    assert!(app.wiring);
    assert_eq!(app.panes.section, 2);
    assert!(file_menu(&mut app, &ctx, 218.).contains("Copy Relative Path\n"));
}

#[test]
fn opening_circuit_from_files_keeps_tree_and_hides_empty_design_prompt() {
    let (_fixture, mut app, ctx) = desktop();
    app.attach().unwrap();
    app.panes.files();
    app.wiring = false;
    frame(&mut app, &ctx, vec![]);
    file_menu(&mut app, &ctx, 188.);
    dialog_click(&mut app, &ctx, "Open");
    let text = dialog_labels(&mut app, &ctx);
    assert!(app.wiring && text.contains("circuit.json") && text.contains("Free placement"));
    assert!(!text.contains("Add a button, switch or LED"));
    click(&mut app, &ctx, pos2(90., 158.));
    assert!(!app.wiring);
    assert_eq!(app.active, "AGENTS.md");
}

#[test]
fn analog_window_solves_without_firmware_and_switches_to_transient() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    let before = app.project.clone();
    dialog_click(&mut app, &ctx, "Analog");
    let wait_for = |app: &mut App, expected: &str| {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let text = dialog_labels(app, &ctx);
            assert!(!text.contains("use of widget ID"), "{text}");
            if text.contains(expected) {
                break;
            }
            assert!(Instant::now() < until, "missing {expected} in {text}");
            std::thread::yield_now();
        }
    };
    wait_for(&mut app, "ADC 512 / 1023");
    assert_eq!(app.sound.requested_gain(), 0);
    let d7 = text_shapes(frame(&mut app, &ctx, vec![])).filter(|(s, ..)| s == "HIGH").last().unwrap().1.center();
    click(&mut app, &ctx, d7);
    wait_for(&mut app, "ADC 512 / 1023");
    assert_eq!(app.sound.requested_gain(), 25);
    dialog_click(&mut app, &ctx, "Transient");
    wait_for(&mut app, "t = 10.000000 ms");
    dialog_click(&mut app, &ctx, "LOW");
    wait_for(&mut app, "ADC 5 / 1023");
    assert_eq!(app.project, before);
    assert!(!app.monitor.busy() && app.dialog.is_none());
}

#[test]
#[ignore = "explicit offline ADC fixture, fresh private M1A_HOME, audio compiled for null PCM only"]
fn live_analog_window() {
    assert!(std::env::var_os("M1A_HOME").is_some());
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    let snapshot = app.project.snapshot("uno", true, None).unwrap();
    app.start_build(&ctx, snapshot);
    let until = Instant::now() + Duration::from_secs(30);
    let wait = |app: &mut App, high: bool| {
        loop {
            app.monitor.poll(&ctx);
            assert!(app.monitor.busy() && Instant::now() < until, "{}", app.monitor.data);
            let state = app.monitor.sample;
            if state.ready && state.outputs & (1 << 7) != 0 && (state.levels & (1 << 7) != 0) == high {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut app, false);
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("RV1 · A0") && labels.contains("Wiper") && labels.contains("BZ1"), "{labels}");
    dialog_click(&mut app, &ctx, "D7");
    assert_eq!(app.monitor.contacts.adc["RV1"], 500);
    app.monitor.contacts.adc.insert("RV1".into(), 1000);
    wait(&mut app, true);
    assert!(dialog_labels(&mut app, &ctx).contains("On · HIGH"));
    app.monitor.contacts.stop = true;
    while app.monitor.busy() {
        assert!(Instant::now() < until);
        app.monitor.poll(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.monitor.result["error"].is_null(), "{}", app.monitor.data);
}

#[test]
fn serial_search_copy_and_clear_preserve_measurement() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(true).unwrap();
    app.monitor.tab = 2;
    let result = app.monitor.result.clone();
    let press = |app: &mut App, label: &str| {
        let pos = text_shapes(frame(app, &ctx, vec![]))
            .find_map(|(text, rect, _)| (text == label).then(|| rect.center()))
            .unwrap_or_else(|| panic!("Missing {label}"));
        click(app, &ctx, pos);
    };
    frame(&mut app, &ctx, vec![]);
    let icon = |name: &str| ctx.read_response(Id::new(("serial", false, name))).unwrap().rect.center();
    click(&mut app, &ctx, icon("Autoscroll"));
    click(&mut app, &ctx, icon("Timestamps"));
    press(&mut app, "Search output");
    let output = frame(&mut app, &ctx, vec![Event::Text("pass".into())]);
    assert!(labels(output).contains("PASS 2 Hz"));
    assert_eq!(clipboard_at(&mut app, &ctx, icon("Copy output")), "[~0.000 s] PASS 2 Hz\r\n");
    press(&mut app, "×");
    // Clearing the filter keeps focus in the field for the next search.
    let output = frame(&mut app, &ctx, vec![Event::Text("xyz".into())]);
    assert!(labels(output).contains("No matching lines"));
    press(&mut app, "×");
    click(&mut app, &ctx, icon("Clear output"));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Output cleared"));
    assert_eq!(app.monitor.result, result);
}

#[test]
fn serial_baud_presets_custom_input_and_restore() {
    let (fixture, mut app, ctx) = desktop();
    app.monitor.show = true;
    app.monitor.tab = 2;
    app.monitor.baud = 9600;
    let press = |app: &mut App, label: &str| {
        frame(app, &ctx, vec![]);
        let pos = text_shapes(frame(app, &ctx, vec![]))
            .find_map(|(text, rect, clip)| (text == label && clip.contains(rect.center())).then(|| rect.center()))
            .unwrap_or_else(|| panic!("Missing {label}"));
        click(app, &ctx, pos);
    };
    press(&mut app, "9600 baud");
    let position = |app: &mut App, name: &str| {
        text_shapes(frame(app, &ctx, vec![])).find_map(|(s, rect, _)| (s == name).then(|| rect.center())).unwrap()
    };
    let custom = position(&mut app, "Custom baud");
    let apply = position(&mut app, "Apply");
    let preset = position(&mut app, "74880");
    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(preset),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., -100.), modifiers: Modifiers::NONE },
        ],
    );
    for _ in 0..10 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(position(&mut app, "74880").y < preset.y);
    assert_eq!(position(&mut app, "Custom baud"), custom);
    assert_eq!(position(&mut app, "Apply"), apply);
    press(&mut app, "74880");
    assert_eq!(app.monitor.baud, 74880);
    press(&mut app, "74880 baud");
    press(&mut app, "Custom baud");
    frame(&mut app, &ctx, vec![Event::Text("0".into())]);
    press(&mut app, "Apply");
    assert_eq!(app.monitor.baud, 74880);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    press(&mut app, "74880 baud");
    press(&mut app, "0");
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND), Event::Text("123456".into())]);
    press(&mut app, "Apply");
    assert_eq!(app.monitor.baud, 123456);
    app.save_preferences().unwrap();
    drop(app);
    assert_eq!(fixture.app().monitor.baud, 123456);
}

#[test]
fn serial_icons_explain_actions_on_hover_even_when_disabled() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| {
        s.interaction.tooltip_delay = 0.;
        s.interaction.show_tooltips_only_when_still = false;
    });
    for populated in [true, false] {
        app.monitor.replay(populated).unwrap();
        app.monitor.tab = 2;
        frame(&mut app, &ctx, vec![Event::PointerGone]);
        for name in ["Autoscroll", "Timestamps", "Copy output", "Clear output"] {
            let icon = ctx.read_response(Id::new(("serial", false, name))).unwrap();
            let disabled = !populated && matches!(name, "Copy output" | "Clear output");
            assert_eq!(icon.enabled(), !disabled);
            frame(&mut app, &ctx, vec![Event::PointerMoved(icon.rect.center())]);
            for _ in 0..10 {
                frame(&mut app, &ctx, vec![]);
            }
            let shown = labels(frame(&mut app, &ctx, vec![]));
            assert!(shown.contains(name), "Missing {name} in {shown}");
            assert_eq!(shown.contains("No output available."), disabled);
        }
    }
}

#[test]
fn simulator_setup_prompts_preserve_projects_and_match_protocol() {
    use embedded_lab::desktop::Requirement;
    let (fixture, mut app, ctx) = desktop();
    let root = fixture.0.join("Uno");
    let original = app.project.clone();
    let status = setup::Status::inspect(Ok(root.clone()));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    let initial = dialog_labels(&mut app, &ctx);
    assert!(initial.contains("Simulator setup") && initial.contains("Install Uno tools"));
    assert!(!initial.contains("Replay 1 Hz") && !initial.contains("M1A_HOME"));
    dialog_click(&mut app, &ctx, "Local files");
    let local = dialog_labels(&mut app, &ctx);
    assert!(local.contains("Browse…") && local.contains("Copy download list") && !local.contains("May download"));
    dialog_click(&mut app, &ctx, "Install Uno tools");
    assert!(!dialog_labels(&mut app, &ctx).contains("Enter an absolute folder path"));
    dialog_click(&mut app, &ctx, "Copy download list");
    assert!(dialog_labels(&mut app, &ctx).contains("List copied"));
    dialog_click(&mut app, &ctx, "Setup details");
    assert!(dialog_labels(&mut app, &ctx).contains("Simulator tools"));
    dialog_click(&mut app, &ctx, "Setup details");
    dialog_click(&mut app, &ctx, "Select a folder or paste its path");
    frame(&mut app, &ctx, vec![Event::Text("relative".into())]);
    dialog_click(&mut app, &ctx, "Install Uno tools");
    assert!(dialog_labels(&mut app, &ctx).contains("Enter an absolute folder path"));
    dialog_click(&mut app, &ctx, "Online");
    let online = dialog_labels(&mut app, &ctx);
    assert!(online.contains("Install Uno tools") && !online.contains("Browse…"));
    dialog_click(&mut app, &ctx, "Local files");
    assert!(dialog_labels(&mut app, &ctx).contains("relative"));
    dialog_click(&mut app, &ctx, "Close");
    assert!(!root.exists());
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    fs::create_dir(root.join("data")).unwrap();
    for name in ["arduino-cli", "observe", "data/package_index.json"] {
        fs::write(root.join(name), []).unwrap();
    }
    fs::write(root.join("ready"), br#"{"simavr_archive":"","observer_source":"","observer_binary":""}"#).unwrap();
    let status = setup::Status::inspect(Ok(root));
    assert!(!status.ready(Requirement::Analog));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    assert!(dialog_labels(&mut app, &ctx).contains("Update simulator"));
    let buttons: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(s, _, _)| matches!(s.as_str(), "Update simulator" | "Install AVR sketch simulator" | "Close"))
        .collect();
    assert_eq!(buttons.len(), 3, "{buttons:?}");
    for (_, rect, clip) in &buttons {
        assert!(
            clip.contains_rect(*rect) && (rect.center().y - buttons[0].1.center().y).abs() < 2.,
            "{buttons:?}"
        );
    }
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none() && !app.monitor.busy());
    assert!(app.project == original);
    for (kind, expected) in [("RGB", Requirement::Digital), ("Analog", Requirement::Analog)] {
        let project = Project::new(kind);
        assert_eq!(project.snapshot("uno", true, None).unwrap().requirement, expected);
        assert_eq!(project.snapshot("uno", false, None).unwrap().requirement, Requirement::None);
    }
}

#[test]
fn live_circuit_master_volume_follows_output_pause_and_stop() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    app.monitor.sample = embedded_lab::desktop::Sample { adc_mv: None, ready: true, levels: 1 << 7, outputs: 0 };
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("Play buzzer") && text.contains("Undriven"), "{text}");
    assert_eq!(app.sound.requested_gain(), 0);
    app.monitor.sample.outputs |= 1 << 7;
    let text = dialog_labels(&mut app, &ctx);
    for s in ["RV1 · A0", "Potentiometer", "50.0%", "BZ1", "D7", "HIGH"] {
        assert!(text.contains(s), "{s} missing in {text}");
    }
    dialog_click(&mut app, &ctx, "D7");
    assert!(dialog_labels(&mut app, &ctx).contains("On · HIGH"));
    assert_eq!(app.sound.requested_gain(), 25);
    app.monitor.sample.levels &= !(1 << 7);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), 0);
    app.monitor.sample.levels |= 1 << 7;
    let control = |name| ctx.read_response(Id::new(name)).unwrap().rect.center();
    click(&mut app, &ctx, control("circuit-mute"));
    assert_eq!(app.sound.requested_gain(), 0);
    click(&mut app, &ctx, control("circuit-mute"));
    assert_eq!(app.sound.requested_gain(), 25);
    click(&mut app, &ctx, control("circuit-volume"));
    let output = frame(&mut app, &ctx, vec![]);
    let pct = text_shapes(output).find(|(label, ..)| label == "25%").unwrap().1;
    click(&mut app, &ctx, pct.left_center() - vec2(30., 0.));
    let gain = app.sound.requested_gain();
    assert!(gain > 50, "{gain}");
    click(&mut app, &ctx, control("circuit-volume"));
    dialog_click(&mut app, &ctx, "Pause");
    assert_eq!(app.sound.requested_gain(), 0);
    dialog_click(&mut app, &ctx, "Resume");
    assert_eq!(app.sound.requested_gain(), gain);
    app.wiring = false;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), gain);
    app.monitor.contacts.stop = true;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), 0);
}

fn confirm_board(app: &mut App, ctx: &Context) {
    let pos =
        text_shapes(frame(app, ctx, vec![])).filter(|(s, ..)| s == "Select board").last().unwrap().1.center();
    click(app, ctx, pos);
}

#[test]
fn board_picker_scrollbar_stays_visible_on_hover_and_drag() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    dialog_click(&mut app, &ctx, "Arduino Uno");
    dialog_labels(&mut app, &ctx);
    let handle = |output: FullOutput, color| {
        output
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                Shape::Rect(r) if r.fill == theme::rgb(color) && r.rect.width() == 5. => Some(r.rect),
                _ => None,
            })
            .expect("visible board scrollbar")
    };
    let idle = handle(frame(&mut app, &ctx, vec![]), 0x48494c);
    let at = idle.center();
    assert_eq!(handle(frame(&mut app, &ctx, vec![Event::PointerMoved(at)]), 0x696b70), idle);
    frame(&mut app, &ctx, vec![pointer(at, true)]);
    let drag = handle(frame(&mut app, &ctx, vec![Event::PointerMoved(at + vec2(0., 30.))]), 0x85888e);
    assert!(drag.top() > idle.top());
}

#[test]
fn board_picker_stages_variants_and_searches_from_the_toolbar() {
    let (_fixture, mut app, ctx) = desktop();
    dialog_click(&mut app, &ctx, "Arduino Uno");
    let initial = dialog_labels(&mut app, &ctx);
    assert!(initial.contains("19 boards") && initial.contains("Search boards or processors"));
    assert_eq!(initial.lines().filter(|&s| s == "Arduino Nano").count(), 1);
    dialog_click(&mut app, &ctx, "Arduino Nano");
    dialog_click(&mut app, &ctx, "ATmega328P · Old Bootloader");
    assert_eq!(app.board, "uno");
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none());
    assert_eq!(app.board, "uno");

    dialog_click(&mut app, &ctx, "Arduino Uno");
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("nAno old".into())]);
    let found = dialog_labels(&mut app, &ctx);
    assert!(found.contains("ATmega328P · Old Bootloader") && !found.contains("Arduino Mega"), "{found}");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.board, "nano-old");
    assert_eq!(app.sketch_board, app.board);
    dialog_click(&mut app, &ctx, "Nano 328P old");
    assert!(dialog_labels(&mut app, &ctx).contains("Done"));
    dialog_click(&mut app, &ctx, "ATmega168");
    confirm_board(&mut app, &ctx);
    assert_eq!(app.board, "nano168");
    assert!(app.dialog.is_none());
}

#[test]
fn board_picker_filters_navigates_and_handles_empty_results() {
    let (_fixture, mut app, ctx) = desktop();
    dialog_click(&mut app, &ctx, "Arduino Uno");
    dialog_click(&mut app, &ctx, "ESP32");
    let esp = dialog_labels(&mut app, &ctx);
    assert!(esp.contains("9 boards") && esp.contains("NodeMCU-32S") && !esp.contains("Arduino Mega"), "{esp}");
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.board, "esp32s3");
    dialog_click(&mut app, &ctx, "ESP32-S3 Dev Module");
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("unsupported".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("No matching boards"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    confirm_board(&mut app, &ctx);
    assert!(matches!(app.dialog, Some(Dialog::Board(_))));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.board, "esp32s3");
}

#[test]
fn board_picker_finds_clock_variants_and_reveals_the_current_board() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board("lolin32".into()).unwrap();
    dialog_click(&mut app, &ctx, "WEMOS LOLIN32");
    dialog_labels(&mut app, &ctx);
    let rows = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(name, rect, clip)| name == "WEMOS LOLIN32" && clip.contains_rect(*rect))
        .count();
    // Toolbar, list, detail pane and footer.
    assert_eq!(rows, 4);
    frame(&mut app, &ctx, vec![Event::Text("pro mini 168 3.3V".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.board, "pro168-8");
    app.dialog = Some(Dialog::Board(board_picker::Picker::new(&app)));
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("Mega".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.board, "mega2560");
}

#[test]
fn board_picker_keeps_incompatible_wiring_and_allows_retry() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("GPIO LED");
    let project = app.project.clone();
    dialog_click(&mut app, &ctx, "Arduino Uno");
    dialog_click(&mut app, &ctx, "ESP32");
    confirm_board(&mut app, &ctx);
    assert!(dialog_labels(&mut app, &ctx).contains("Cannot switch boards"));
    assert_eq!(app.project, project);
    assert_eq!(app.board, "uno");
    dialog_click(&mut app, &ctx, "Arduino AVR");
    dialog_click(&mut app, &ctx, "Arduino Mega");
    dialog_click(&mut app, &ctx, "ATmega1280");
    confirm_board(&mut app, &ctx);
    assert!(app.dialog.is_none());
    assert_eq!(app.board, "mega1280");
    assert_eq!(app.project.graph.as_ref().unwrap()["parts"]["uno"], "AVR mega1280");
}

#[test]
fn avr_wiring_follows_the_saved_board_and_rejects_incompatible_switches() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board("mega2560".into()).unwrap();
    app.attach().unwrap();
    assert_eq!(app.board, "mega2560");
    let graph = app.project.graph.as_mut().unwrap();
    graph["parts"]["sw"] = json!("Switch");
    graph["layout"]["sw"] = json!([300, 100]);
    graph["wires"] = json!([["sw.A", "uno.D69"], ["sw.B", "uno.GND"]]);
    app.select_board("mega1280".into()).unwrap();
    let p = app.project.clone();
    assert!(app.select_board("nano".into()).is_err());
    assert!(app.select_board("esp32".into()).is_err());
    assert_eq!(app.project, p);
    assert_eq!(app.board, "mega1280");
    assert_eq!(
        p.snapshot("mega1280", true, Some(69)).unwrap().requirement,
        embedded_lab::desktop::Requirement::Avr
    );
    assert!(p.snapshot("mega2560", true, None).is_err());
    app.book.save(&p, None).unwrap();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.replace(app.book.open(&p.name).unwrap(), true).unwrap();
    assert_eq!(app.board, "mega1280");
    assert_eq!(app.canvas.panel()["inputs"]["sw"]["pin"], 69);
    frame(&mut app, &ctx, vec![]);
}

#[test]
fn esp_wiring_retains_chip_and_gpio_names() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board("esp32s3".into()).unwrap();
    app.attach().unwrap();
    let graph = app.project.graph.as_mut().unwrap();
    graph["parts"]["buzz"] = json!("Buzzer");
    graph["layout"]["buzz"] = json!([350, 100]);
    graph["wires"] = json!([["uno.GPIO48", "buzz.+"], ["uno.GND", "buzz.-"]]);
    app.select_board("esp32s3".into()).unwrap();
    assert!(app.select_board("esp32s2".into()).is_err());
    assert!(app.select_board("mega2560".into()).is_err());
    let p = app.project.clone();
    for probe in [Some(0), None] {
        assert_eq!(
            p.snapshot("esp32s3", true, probe).unwrap().requirement,
            embedded_lab::desktop::Requirement::Esp
        );
    }
    app.book.save(&p, None).unwrap();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.replace(app.book.open(&p.name).unwrap(), true).unwrap();
    assert_eq!(app.board, "esp32s3");
    assert_eq!(app.canvas.panel()["outputs"]["buzz"], 48);
    frame(&mut app, &ctx, vec![]);
}

#[test]
fn analog_examples_match_the_avr_board() {
    let (_fixture, mut app, _) = desktop();
    for (id, _) in embedded_lab::desktop::board_labels() {
        if embedded_lab::desktop::check_pin(&id) != Some("D13") {
            continue;
        }
        app.board = id.clone();
        app.new_project("Analog");
        assert_eq!(app.board, id);
        app.project.snapshot(&id, true, None).unwrap();
        let info = app.project.check().unwrap().unwrap();
        assert_eq!(info["interactive"]["adc"]["mask"], 1);
    }
    app.new_project("Light");
    assert_eq!(app.board, "mega2560");
    app.project.snapshot("mega2560", true, None).unwrap();
    assert_eq!(app.project.check().unwrap().unwrap()["interactive"]["adc"]["mask"], 1 << 15);
}

#[test]
fn esp_analog_examples_follow_every_profile_and_solve_standalone() {
    use embedded_lab::desktop::analog::{Analysis, Setting, analyze};
    use embedded_lab::desktop::{EspAdc, esp_adc_pin, wiring_kind};
    let fixture = Fixture::new();
    let book = fixture.book();
    let boards: Vec<_> = embedded_lab::desktop::board_labels()
        .into_iter()
        .filter(|(id, _)| wiring_kind(id).is_some_and(|kind| kind.starts_with("ESP ")))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(boards.len(), 9);
    assert_eq!(
        crate::project::ESP_ANALOG_EXAMPLES,
        [
            ("ESP32 Potentiometer", "ESP32 potentiometer divider"),
            ("ESP32 Photoresistor", "ESP32 photoresistor divider"),
        ]
    );
    let mut saved = 0;
    for board in &boards {
        let pin = esp_adc_pin(board, EspAdc { unit: 1, channel: 0 }).unwrap();
        for &(key, label) in crate::project::ESP_ANALOG_EXAMPLES {
            let mut project = Project::new_for(key, Some(board));
            let checked = project.check().unwrap().unwrap();
            assert_eq!(checked["ready"], true, "{board} {key}: {}", checked["issue"]);
            assert_eq!(checked["graph"]["parts"]["uno"], format!("ESP {board}"));
            assert_eq!(checked["interactive"]["adc"]["gpios"], json!([pin]));
            assert!(checked["interactive"]["inputs"].as_object().unwrap().is_empty());
            let source = &project.files[&project.main()];
            assert!(source.contains("Live"), "{board} {key}");
            if key == "ESP32 Potentiometer" {
                assert!(source.contains(&format!("analogRead({pin})")), "{board} {key}");
                assert!(source.contains("potentiometer wiper"), "{board} {key}");
            } else {
                assert!(source.contains("photoresistor divider"), "{board} {key}");
            }
            assert_ne!(label, key);
            let graph = checked["graph"].clone();
            let bytes = serde_json::to_vec(&graph).unwrap();
            let mut settings = std::collections::BTreeMap::new();
            if key == "ESP32 Potentiometer" {
                for (wiper, expected) in [(0., 0.), (0.5, 1.65), (1., 3.3)] {
                    settings.insert("RV1".into(), Setting::Wiper(wiper));
                    let trace = analyze(&bytes, &settings, Analysis::Dc).unwrap();
                    let net = trace.nets.iter().position(|net| net.contains(&format!("uno.GPIO{pin}"))).unwrap();
                    let v = trace.samples.last().unwrap().volts[net];
                    assert!((v - expected).abs() < 1e-4, "{board} {key} wiper {wiper}: {v} vs {expected}");
                }
            } else {
                let mut previous = f64::INFINITY;
                for (light, ldr) in [(0., 1_000_000.), (0.5, 10_000.), (1., 100.)] {
                    settings.insert("LDR1".into(), Setting::Light(light));
                    let trace = analyze(&bytes, &settings, Analysis::Dc).unwrap();
                    let net = trace.nets.iter().position(|net| net.contains(&format!("uno.GPIO{pin}"))).unwrap();
                    let v = trace.samples.last().unwrap().volts[net];
                    let expected = 3.3 * ldr / (10_000. + ldr);
                    assert!((v - expected).abs() < 1e-8, "{board} {key} light {light}: {v} vs {expected}");
                    assert!(v < previous, "{board} brighter light lowers voltage");
                    previous = v;
                }
            }
            assert_eq!(
                project.snapshot(board, true, None).unwrap().requirement,
                embedded_lab::desktop::Requirement::Esp
            );
            let build_only = project.snapshot(board, false, None).unwrap();
            assert!(!build_only.simulate, "{board} {key}");
            let encoded = serde_json::to_string(&project).unwrap();
            assert_eq!(serde_json::from_str::<Project>(&encoded).unwrap(), project);
            let name = format!("EspExample{saved}");
            saved += 1;
            project.rename(&name).unwrap();
            book.save(&project, None).unwrap();
            let reopened = book.open(&name).unwrap();
            assert_eq!(reopened, project, "{board} {key}");
            assert!(!reopened.standalone_only(), "{board} {key}");
            assert_eq!(
                reopened.snapshot(board, true, None).unwrap().requirement,
                embedded_lab::desktop::Requirement::Esp
            );
        }
    }
    assert_eq!(saved, 18);
    for board in [None, Some("uno"), Some("mega2560"), Some("unknown")] {
        let project = Project::new_for("ESP32 Potentiometer", board);
        assert_eq!(project.graph.unwrap()["parts"]["uno"], "ESP esp32");
    }
}

#[test]
fn analog_window_reports_esp_adc_mapping_units_and_limits() {
    let (_fixture, mut app, ctx) = desktop();
    let wait_for = |app: &mut App, expected: &str| {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let text = dialog_labels(app, &ctx);
            assert!(!text.contains("use of widget ID"), "{text}");
            if text.contains(expected) {
                break;
            }
            assert!(Instant::now() < until, "missing {expected} in {text}");
            std::thread::yield_now();
        }
    };
    app.select_board("esp32s3".into()).unwrap();
    app.new_project("ESP32 Potentiometer");
    assert_eq!(app.board, "esp32s3");
    assert!(!dialog_labels(&mut app, &ctx).contains("F5 to simulate ·"));
    sidebar_click(&mut app, &ctx, "Pin inspector");
    dialog_click(&mut app, &ctx, "GPIO1");
    let pins = dialog_labels(&mut app, &ctx);
    assert!(pins.contains("Analog input · analogRead") && pins.contains("ADC1 · Channel 0"), "{pins}");
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "GPIO1 ADC1 ch0 · ideal 12-bit 2048 / 4095");
    let text = dialog_labels(&mut app, &ctx);
    for expected in ["esp32s3", "uno.GPIO1", "idealized 12-bit", "not a calibrated ADC transfer function"] {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
    dialog_click(&mut app, &ctx, "Transient");
    wait_for(&mut app, "t = 10.000000 ms");
    assert!(dialog_labels(&mut app, &ctx).contains("GPIO1 ADC1 ch0 · ideal 12-bit 2048 / 4095"));
    dialog_click(&mut app, &ctx, "DC");
    wait_for(&mut app, "GPIO1 ADC1 ch0 · ideal 12-bit 2048 / 4095");
    dialog_click(&mut app, &ctx, "LOW");
    wait_for(&mut app, "GPIO1 ADC1 ch0 · ideal 12-bit 20 / 4095");
    dialog_click(&mut app, &ctx, "Hi-Z");
    wait_for(&mut app, "GPIO1 ADC1 ch0 · ideal 12-bit 2048 / 4095");

    app.replace(Project::new("Sketch"), false).unwrap();
    app.select_board("esp32c3".into()).unwrap();
    app.new_project("ESP32 Photoresistor");
    assert_eq!(app.board, "esp32c3");
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "GPIO0 ADC1 ch0 · ideal 12-bit 2048 / 4095");

    let mut project = Project::new_for("ESP32 Potentiometer", Some("esp32c3"));
    project.graph = Some(json!({
        "version":2,
        "parts":{"uno":"ESP esp32c3","RV1":"Potentiometer"},
        "layout":{"uno":[0,0],"RV1":[100,0]},
        "properties":{"RV1":{"ohms":10000}},
        "wires":[["uno.3V3","RV1.2"],["RV1.1","uno.GND"],["RV1.W","uno.GPIO5"]]
    }));
    app.replace(project, false).unwrap();
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "GPIO5 ADC2 ch0 · Firmware ADC2 restricted by installed driver · ideal 12-bit 2048 / 4095");
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("GPIO0 ADC1 ch0"), "{text}");

    let mut project = Project::new_for("ESP32 Potentiometer", Some("esp32"));
    project.graph = Some(json!({
        "version":2,
        "parts":{"uno":"ESP esp32","RV1":"Potentiometer"},
        "layout":{"uno":[0,0],"RV1":[100,0]},
        "properties":{"RV1":{"ohms":10000}},
        "wires":[
            ["uno.3V3","RV1.2"],["RV1.1","uno.GND"],["RV1.W","uno.GPIO36"],["uno.GPIO36","uno.GPIO4"]
        ]
    }));
    app.replace(project, false).unwrap();
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "GPIO36 ADC1 ch0, GPIO4 ADC2 ch0 · ideal 12-bit 2048 / 4095");

    let mut project = Project::new_for("ESP32 Potentiometer", Some("esp32"));
    project.graph = Some(json!({
        "version":2,
        "parts":{"uno":"ESP esp32","RV1":"Potentiometer"},
        "layout":{"uno":[0,0],"RV1":[100,0]},
        "properties":{"RV1":{"ohms":10000}},
        "wires":[["uno.3V3","RV1.2"],["RV1.1","uno.GND"],["RV1.W","uno.GPIO23"]]
    }));
    app.replace(project, false).unwrap();
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "GPIO23");
    let output = frame(&mut app, &ctx, vec![]);
    let lines: Vec<_> = text_shapes(output).filter(|(s, ..)| s.contains("GPIO23")).map(|(s, ..)| s).collect();
    assert!(!lines.is_empty());
    assert!(lines.iter().all(|s| !s.contains("ADC") && !s.contains("ideal 12-bit")), "{lines:?}");

    let mut project = Project::new_for("ESP32 Potentiometer", Some("esp32"));
    project.graph = Some(json!({
        "version":2,
        "parts":{"uno":"ESP esp32","b":"Battery"},
        "layout":{"uno":[0,0],"b":[100,0]},
        "properties":{"b":{"millivolts":6000}},
        "wires":[["uno.GPIO23","b.+"],["b.-","uno.GND"]]
    }));
    app.replace(project, false).unwrap();
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "outside 0–3.3 V");
    let output = frame(&mut app, &ctx, vec![]);
    let lines: Vec<_> = text_shapes(output).filter(|(s, ..)| s.contains("GPIO23")).map(|(s, ..)| s).collect();
    assert!(lines.iter().any(|s| s.contains("outside 0–3.3 V")), "{lines:?}");
    assert!(lines.iter().all(|s| !s.contains("ADC") && !s.contains("ideal 12-bit")), "{lines:?}");

    let mut project = Project::new_for("ESP32 Potentiometer", Some("esp32"));
    project.graph = Some(json!({
        "version":2,
        "parts":{"uno":"ESP esp32","b":"Battery"},
        "layout":{"uno":[0,0],"b":[100,0]},
        "properties":{"b":{"millivolts":6000}},
        "wires":[["uno.GPIO36","b.+"],["b.-","uno.GND"]]
    }));
    app.replace(project, false).unwrap();
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "outside 0–3.3 V");
    let output = frame(&mut app, &ctx, vec![]);
    let lines: Vec<_> = text_shapes(output).filter(|(s, ..)| s.contains("GPIO36")).map(|(s, ..)| s).collect();
    assert!(lines.iter().any(|s| s.contains("outside 0–3.3 V")), "{lines:?}");
    assert!(lines.iter().all(|s| !s.contains("ideal 12-bit")), "{lines:?}");

    app.replace(Project::new("Sketch"), false).unwrap();
    app.select_board("uno".into()).unwrap();
    app.new_project("Analog");
    dialog_click(&mut app, &ctx, "Analog");
    wait_for(&mut app, "ADC 512 / 1023");
    let output = frame(&mut app, &ctx, vec![]);
    let lines: Vec<_> = text_shapes(output).filter(|(s, ..)| s.contains("A0")).map(|(s, ..)| s).collect();
    assert!(
        lines.iter().any(|s| s.contains("ADC 512 / 1023") && !s.contains("ideal 12-bit") && !s.contains("GPIO")),
        "{lines:?}"
    );
}

#[test]
fn tools_menu_opens_esp_analog_examples_for_the_selected_board() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board("esp32s2".into()).unwrap();
    frame(&mut app, &ctx, vec![]);
    let tools = text_shapes(frame(&mut app, &ctx, vec![]))
        .find_map(|(text, rect, clip)| (text == "Tools" && clip.contains_rect(rect)).then(|| rect.center()))
        .unwrap();
    click(&mut app, &ctx, tools);
    let menu = dialog_labels(&mut app, &ctx);
    assert!(
        menu.contains("ESP32 potentiometer divider") && menu.contains("ESP32 photoresistor divider"),
        "{menu}"
    );
    dialog_click(&mut app, &ctx, "ESP32 potentiometer divider");
    assert_eq!(app.board, "esp32s2");
    assert_eq!(app.project.graph.as_ref().unwrap()["parts"]["uno"], "ESP esp32s2");
    assert_eq!(app.project.graph.as_ref().unwrap()["parts"]["RV1"], "Potentiometer");
    let mut menu = || {
        frame(&mut app, &ctx, vec![]);
        let tools = text_shapes(frame(&mut app, &ctx, vec![]))
            .find_map(|(text, rect, clip)| (text == "Tools" && clip.contains_rect(rect)).then(|| rect.center()))
            .unwrap();
        click(&mut app, &ctx, tools);
        dialog_labels(&mut app, &ctx)
    };
    let photoresistor = menu();
    assert!(photoresistor.contains("ESP32 photoresistor divider"), "{photoresistor}");
    dialog_click(&mut app, &ctx, "ESP32 photoresistor divider");
    assert_eq!(app.board, "esp32s2");
    assert_eq!(app.project.graph.as_ref().unwrap()["parts"]["uno"], "ESP esp32s2");
    assert_eq!(app.project.graph.as_ref().unwrap()["parts"]["LDR1"], "Photoresistor");
}

#[test]
fn standalone_marker_is_validated_hidden_and_cannot_run_check() {
    let (_fixture, mut app, ctx) = desktop();
    let project = Project::legacy_divider("esp32");
    assert!(project.standalone_only());
    let listed: Vec<_> = project.listed_files().map(|(name, _)| name.as_str()).collect();
    assert!(!listed.contains(&crate::project::STANDALONE_ANALOG));
    assert!(listed.contains(&"Untitled.ino") && listed.contains(&"AGENTS.md"));
    assert!(!project.firmware().any(|(name, _)| name == "AGENTS.md" || name == crate::project::STANDALONE_ANALOG));
    assert_eq!(project.firmware().count(), 1);
    let mut malformed = project.clone();
    malformed.files.insert(crate::project::STANDALONE_ANALOG.into(), "wrong".into());
    assert!(malformed.check().unwrap_err().to_string().contains("Invalid standalone Analog marker"));
    let mut avr = Project::new("Circuit");
    avr.files.insert(
        crate::project::STANDALONE_ANALOG.into(),
        project.files[crate::project::STANDALONE_ANALOG].clone(),
    );
    assert!(avr.check().unwrap_err().to_string().contains("requires an ESP circuit"));
    let mut no_graph = project.clone();
    no_graph.graph = None;
    assert!(no_graph.check().unwrap_err().to_string().contains("requires an ESP circuit"));

    for action in ["build", "none"] {
        let mut reply = answer();
        reply["action"] = json!(action);
        assert_eq!(project.response(&reply.to_string(), false, true).unwrap().action, action);
    }
    let mut check = answer();
    check["action"] = json!("check");
    assert!(project.response(&check.to_string(), false, true).is_err());
    let mut edit_marker = answer();
    edit_marker["files"] = json!([{"name": crate::project::STANDALONE_ANALOG, "text": "x"}]);
    assert!(project.response(&edit_marker.to_string(), false, true).is_err());

    app.replace(project, false).unwrap();
    assert!(app.agent.build.is_none());
    let mut check = answer();
    check["action"] = json!("check");
    assert!(app.receive_agent(&check.to_string()).is_err());
    assert!(app.agent.build.is_none() && !app.monitor.busy());
    let mut build = answer();
    build["action"] = json!("build");
    app.receive_agent(&build.to_string()).unwrap();
    assert!(matches!(app.agent.build, Some((_, ref board, false)) if board == "esp32"));
    app.agent.build = Some((app.project.clone(), app.board.clone(), true));
    let error = app.trust_agent_build(ctx.clone()).unwrap_err().to_string();
    assert_eq!(error, crate::project::ESP_ADC_SIMULATION_LIMIT);
    assert!(!app.monitor.busy());

    app.agent.reset();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("review", ctx.clone()).unwrap();
    assert_eq!(app.agent.activity().unwrap().scope, "esp32 · 2 files · wiring");
    finish_reply(&mut app, &ctx);
}

#[test]
fn standalone_esp_analog_rejects_every_live_ui_path_and_keeps_build_analog() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::legacy_divider("esp32c3"), false).unwrap();
    let limit = crate::project::ESP_ADC_SIMULATION_LIMIT;
    let output = frame(&mut app, &ctx, vec![]);
    assert!(labels(output).contains(limit), "canvas hint should explain limit");
    let input = RawInput { events: vec![key(Key::F5, Modifiers::NONE)], ..Default::default() };
    let _ = ctx.run(input, |ctx| app.shortcuts(ctx));
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    app.notice.clear();
    frame(&mut app, &ctx, vec![]);
    let run = text_shapes(frame(&mut app, &ctx, vec![]))
        .find_map(|(text, rect, clip)| (text == "Run" && clip.contains_rect(rect)).then(|| rect.center()))
        .expect("Run toolbar button");
    click(&mut app, &ctx, run);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    let menu_click = |app: &mut App, ctx: &Context, menu: &str, item: &str| {
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, clip)| (text == menu && clip.contains_rect(rect)).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing menu {menu}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, _)| (text == item).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing menu item {item}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
    };

    app.notice.clear();
    menu_click(&mut app, &ctx, "Project", "Run & Check");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    menu_click(&mut app, &ctx, "Project", "Sample pins and UART…");
    assert!(matches!(app.dialog, Some(Dialog::Sample)));
    let sample = dialog_labels(&mut app, &ctx);
    assert!(sample.contains(limit), "{sample}");
    dialog_click(&mut app, &ctx, "Observe only");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    app.notice.clear();
    app.dialog = Some(Dialog::Sample);
    let sample = dialog_labels(&mut app, &ctx);
    assert!(sample.contains("Pulse RV1 · GPIO0"), "{sample}");
    dialog_click(&mut app, &ctx, "Pulse RV1 · GPIO0");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    menu_click(&mut app, &ctx, "Project", "Build");
    assert!(matches!(app.dialog, Some(Dialog::Build(ref b, _)) if !b.simulate));
    let build = dialog_labels(&mut app, &ctx);
    assert!(build.contains("Build only · standalone project"), "{build}");
    assert!(build.contains(limit), "{build}");
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none() && !app.monitor.busy());

    frame(&mut app, &ctx, vec![]);
    let analog = text_shapes(frame(&mut app, &ctx, vec![]))
        .find_map(|(text, rect, clip)| (text == "Analog" && clip.contains_rect(rect)).then(|| rect.center()))
        .expect("Analog button");
    click(&mut app, &ctx, analog);
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        let text = dialog_labels(&mut app, &ctx);
        if text.contains("GPIO0 ADC1 ch0 · ideal 12-bit 2048 / 4095") {
            break;
        }
        assert!(Instant::now() < until, "standalone Analog did not solve: {text}");
        std::thread::yield_now();
    }
}

#[test]
fn ordinary_esp_digital_circuits_on_adc_pins_stay_available() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let profiles: Vec<_> = embedded_lab::desktop::board_labels()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| embedded_lab::desktop::wiring_kind(id).is_some_and(|kind| kind.starts_with("ESP ")))
        .collect();
    assert_eq!(profiles.len(), 9);
    for (index, board) in profiles.into_iter().enumerate() {
        for key in ["ESP32 Potentiometer", "ESP32 Photoresistor"] {
            let mut project = Project::new_for(key, Some(&board));
            project.graph.as_mut().unwrap().as_object_mut().unwrap().remove("esp_adc");
            assert!(!project.standalone_only());
            let checked = project.check().unwrap().unwrap();
            assert_eq!(checked["ready"], true, "{board} {key}: {}", checked["issue"]);
            let id = if key == "ESP32 Potentiometer" { "RV1" } else { "LDR1" };
            assert!(checked["interactive"]["inputs"][id].is_object(), "{board} {key}");
            let pin = checked["interactive"]["inputs"][id]["pin"].as_u64().unwrap();
            project.files.insert(
                project.main(),
                format!("void setup() {{ pinMode({pin}, INPUT); }}\nvoid loop() {{ digitalRead({pin}); }}\n"),
            );
            let snapshot = project.snapshot(&board, true, None).unwrap();
            assert_eq!(snapshot.requirement, embedded_lab::desktop::Requirement::Esp);
            assert!(snapshot.project.firmware().any(|(name, _)| name.ends_with(".ino")));
            let mut saved = project.clone();
            saved.rename(&format!("DigitalDivider{index}{id}")).unwrap();
            book.save(&saved, None).unwrap();
            assert_eq!(book.open(&saved.name).unwrap(), saved);
        }
    }
    for (kind, requirement) in [
        ("Analog", embedded_lab::desktop::Requirement::Analog),
        ("GPIO LED", embedded_lab::desktop::Requirement::Digital),
    ] {
        let avr = Project::new(kind);
        assert_eq!(avr.snapshot("uno", true, None).unwrap().requirement, requirement);
    }
}

#[test]
fn gpio_hover_tooltips_report_esp_direction_and_adc_capability() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| {
        s.interaction.tooltip_delay = 0.;
        s.interaction.show_tooltips_only_when_still = false;
    });
    let graph = json!({
        "version":2,
        "parts":{"uno":"ESP esp32","b":"Pushbutton"},
        "layout":{"uno":[0,0],"b":[220,0]},
        "board_slots":{"GPIO36":-1,"GPIO23":-2},
        "wires":[["b.A","uno.GPIO4"],["b.B","uno.GND"]]
    });
    let mut project = Project::legacy_divider("esp32");
    project.files.remove(crate::project::STANDALONE_ANALOG);
    project.graph = Some(graph);
    app.replace(project, false).unwrap();
    frame(&mut app, &ctx, vec![]);
    let pin_pos = |app: &App, pin: &str| {
        app.canvas.test_pins.get(pin).copied().unwrap_or_else(|| panic!("missing pin {pin}"))
    };
    let hover = |app: &mut App, ctx: &Context, pin: &str| -> String {
        let pos = pin_pos(app, pin);
        frame(app, ctx, vec![Event::PointerMoved(pos)]);
        for _ in 0..6 {
            frame(app, ctx, vec![]);
        }
        labels(frame(app, ctx, vec![]))
    };

    let unmapped = hover(&mut app, &ctx, "uno.GPIO36");
    for line in ["GPIO36", "Digital input only", "ADC1 · Channel 0", "Standalone analog analysis available"] {
        assert!(unmapped.contains(line), "missing {line} in {unmapped}");
    }
    assert!(!unmapped.contains("No ADC channel"), "{unmapped}");

    let wired = hover(&mut app, &ctx, "uno.GPIO4");
    for line in ["GPIO4", "Digital input/output", "ADC2 · Channel 0", "Standalone analog analysis available"] {
        assert!(wired.contains(line), "missing {line} in {wired}");
    }
    assert!(!wired.contains("Firmware ADC2 restricted by installed driver"), "{wired}");

    let no_adc = hover(&mut app, &ctx, "uno.GPIO23");
    for line in ["GPIO23", "Digital input/output", "No ADC channel"] {
        assert!(no_adc.contains(line), "missing {line} in {no_adc}");
    }
    assert!(
        !no_adc.contains("Standalone analog analysis available") && !no_adc.contains("ADC1 · Channel"),
        "{no_adc}"
    );

    let mut c3 = Project::legacy_divider("esp32c3");
    c3.files.remove(crate::project::STANDALONE_ANALOG);
    c3.graph = Some(json!({
        "version":2,
        "parts":{"uno":"ESP esp32c3","b":"Pushbutton"},
        "rotations":{"uno":90},
        "layout":{"uno":[0,0],"b":[520,0]},
        "wires":[["b.A","uno.GPIO5"],["b.B","uno.GND"]]
    }));
    frame(&mut app, &ctx, vec![Event::PointerGone]);
    app.replace(c3, false).unwrap();
    frame(&mut app, &ctx, vec![]);
    let c3_tip = hover(&mut app, &ctx, "uno.GPIO5");
    for line in [
        "GPIO5",
        "Digital input/output",
        "ADC2 · Channel 0",
        "Firmware ADC2 restricted by installed driver",
        "Standalone analog analysis available",
    ] {
        assert!(c3_tip.contains(line), "missing {line} in {c3_tip}");
    }

    // Pointer hover must not disturb wire creation: two ordinary pin clicks still add a wire.
    let mut empty = Project::new("Circuit");
    empty.graph = Some(json!({
        "version":2,
        "parts":{"uno":"ESP esp32"},
        "layout":{"uno":[0,0]},
        "board_slots":{"GPIO36":-1,"GPIO4":1},
        "wires":[]
    }));
    app.replace(empty, false).unwrap();
    frame(&mut app, &ctx, vec![Event::PointerGone]);
    frame(&mut app, &ctx, vec![]);
    let a = pin_pos(&app, "uno.GPIO36");
    click(&mut app, &ctx, a);
    // Pending wiring keeps the pin positions stable.
    frame(&mut app, &ctx, vec![]);
    let b = pin_pos(&app, "uno.GPIO4");
    click(&mut app, &ctx, b);
    assert_eq!(app.project.graph.as_ref().unwrap()["wires"], json!([["uno.GPIO36", "uno.GPIO4"]]));
}

#[test]
fn esp_adc_pin_mode_round_trip() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new_for("ESP32 Potentiometer", Some("esp32")), false).unwrap();
    for action in ["Use digital · GPIO36", "Use ADC · GPIO36"] {
        frame(&mut app, &ctx, vec![]);
        let pos = app.canvas.test_pins["uno.GPIO36"];
        click(&mut app, &ctx, pos);
        frame(&mut app, &ctx, vec![]);
        dialog_click(&mut app, &ctx, action);
        let info = app.project.check().unwrap().unwrap();
        assert_eq!(info["ready"], true, "{}", info["issue"]);
        if action.starts_with("Use digital") {
            assert!(info["interactive"].get("adc").is_none());
            assert_eq!(info["interactive"]["inputs"]["RV1"]["pin"], 36);
        } else {
            assert_eq!(info["interactive"]["adc"]["gpios"], json!([36]));
            assert_eq!(info["interactive"]["adc"]["controls"]["RV1"], "Potentiometer");
        }
    }
}

#[test]
fn inspector_filters_the_design_and_marks_replay_separately() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    let original = app.project.clone();
    sidebar_click(&mut app, &ctx, "Pin inspector");
    let pins = |app: &mut App| {
        text_shapes(frame(app, &ctx, vec![]))
            .filter(|(_, r, clip)| r.left() < 350. && clip.intersects(*r))
            .map(|(s, ..)| s)
            .collect::<Vec<_>>()
    };
    let list = pins(&mut app);
    assert!(list.iter().any(|l| l == "Design"));
    assert!(!list.iter().any(|l| matches!(l.as_str(), "HIGH" | "LOW" | "Undriven")));
    let digital: Vec<_> = list
        .iter()
        .filter(|s| s.strip_prefix('D').is_some_and(|n| n.parse::<u8>().is_ok()))
        .map(String::as_str)
        .collect();
    assert_eq!(digital, ["D2", "D3", "D8", "D5", "D12", "D13"]);
    dialog_click(&mut app, &ctx, "Outputs");
    assert!(!pins(&mut app).iter().any(|l| l == "D2"));
    dialog_click(&mut app, &ctx, "Find pin or component");
    frame(&mut app, &ctx, vec![Event::Text("GrEeN".into())]);
    let filtered = pins(&mut app);
    assert!(filtered.iter().any(|l| l == "D12") && !filtered.iter().any(|l| l == "D13"), "{filtered:?}");
    dialog_click(&mut app, &ctx, "D12");
    let details = dialog_labels(&mut app, &ctx);
    assert!(details.contains("OUTPUT · active-high") && details.contains("r2.2 · Resistor"), "{details}");
    assert!(app.canvas.clear_inspection());
    app.monitor.replay(false).unwrap();
    let replay = dialog_labels(&mut app, &ctx);
    assert!(replay.contains("Replay · Open trace") && replay.contains("Design"));
    assert_eq!(app.project, original);
}

#[test]
fn live_inspector_switches_views_and_preserves_contact_state_on_inspection() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    let original = app.project.clone();
    app.panes.layout.left = false;
    app.monitor.sample = embedded_lab::desktop::Sample {
        ready: true,
        outputs: 1 << 13,
        levels: (1 << 13) | (1 << 3),
        adc_mv: None,
    };
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Live") && text.contains("Undriven") && text.contains("HIGH"), "{text}");
    assert_eq!(app.panes.section, 1);
    app.canvas.settle_routes();
    let label =
        text_shapes(frame(&mut app, &ctx, vec![])).find(|(s, r, _)| s == "b" && r.left() > 380.).unwrap().1;
    click(&mut app, &ctx, label.center());
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("INPUT_PULLUP") && text.contains("Close"), "{text}");
    assert!(!app.monitor.contacts.closed(3));
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.monitor.contacts.closed(3));
    dialog_click(&mut app, &ctx, "Pause");
    assert!(dialog_labels(&mut app, &ctx).contains("Paused"));
    app.monitor.source = Some((original.clone(), "different".into()));
    assert!(dialog_labels(&mut app, &ctx).contains("Previous snapshot"));
    app.monitor.sample = Default::default();
    frame(&mut app, &ctx, vec![]);
    assert!(!app.panes.layout.left);
    assert_eq!(app.panes.section, 0);
    assert_eq!(app.project, original);
}

#[test]
fn narrow_pin_panel_keeps_values_and_live_controls_in_bounds() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    app.panes.layout.left_width = Some(180.);
    app.monitor.sample =
        embedded_lab::desktop::Sample { ready: true, adc_mv: Some([2500; 16]), levels: 0, outputs: 0 };
    for (width, reset) in [(840., "Fit"), (920., "Reset view")] {
        let mut render = || {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 550.))),
                    ..Default::default()
                },
                |ctx| app.layout(ctx),
            )
        };
        render();
        let shapes: Vec<_> = text_shapes(render()).collect();
        for title in ["Pin inspector", "2.500 V", "50.0%", "Wiper", "Pause", "Restart", reset, "≈ 511/1023"] {
            let (_, r, clip) =
                shapes.iter().find(|(s, ..)| s == title).unwrap_or_else(|| panic!("Missing {title}"));
            assert!(clip.expand(1.).contains_rect(*r), "{title} {r:?} clipped at {clip:?}");
        }
    }
}

#[test]
fn analyzer_tab_finds_a_replay_edge_and_measures_between_cursors() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(false).unwrap();
    dialog_click(&mut app, &ctx, "Logic analyzer");
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("REPLAY") && labels.contains("2.000 Hz") && labels.contains("HIGH"), "{labels}");
    dialog_click(&mut app, &ctx, "Rise");
    assert!(dialog_labels(&mut app, &ctx).contains("Triggered"));
    let lane = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(s, _, _)| s == "D13")
        .max_by_key(|(_, r, _)| r.top() as i32)
        .unwrap()
        .1;
    click(&mut app, &ctx, lane.center() + vec2(180., 0.));
    assert!(dialog_labels(&mut app, &ctx).contains("Δ "));
    dialog_click(&mut app, &ctx, "Clear");
    assert!(!dialog_labels(&mut app, &ctx).contains("Triggered"));
}

#[test]
fn signal_exports_are_private_exclusive_and_reject_links() {
    use crate::run::analyzer::Export;
    let (fixture, mut app, _) = desktop();
    app.monitor.replay(false).unwrap();
    let save = || {
        app.book.export_trace(Export::Csv, app.monitor.analyzer.export_job(Export::Csv)).unwrap().join().unwrap()
    };
    let dir = fixture.root().join("Signal captures");
    symlink(&fixture.0, &dir).unwrap();
    assert!(save().starts_with("Export failed"));
    assert!(!fixture.0.join("trace-01.csv").exists());
    fs::remove_file(&dir).unwrap();
    assert!(save().ends_with("trace-01.csv"));
    let first = dir.join("trace-01.csv");
    assert_eq!(fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(fs::read_to_string(&first).unwrap().contains("input SHA256"));
    fs::write(&first, b"original").unwrap();
    assert!(save().ends_with("trace-02.csv"));
    assert_eq!(fs::read(first).unwrap(), b"original");
    for n in 3..=16 {
        fs::write(dir.join(format!("trace-{n:02}.csv")), b"").unwrap();
    }
    assert!(save().ends_with("trace-17.csv"), "exports keep numbering past 16");
}

#[test]
fn inspector_watch_is_board_scoped_and_persistent() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    sidebar_click(&mut app, &ctx, "Pin inspector");
    let pin = text_shapes(frame(&mut app, &ctx, vec![])).find(|(s, r, _)| s == "D2" && r.left() < 350.).unwrap().1;
    let star = pos2(app.panes.layout.left_width.unwrap() - 26., pin.center().y);
    click(&mut app, &ctx, star);
    assert!(app.panes.layout.pins.watch.contains("uno/D2"), "{:?}", app.panes.layout.pins.watch);
    dialog_click(&mut app, &ctx, "Watch");
    let pins: Vec<_> =
        text_shapes(frame(&mut app, &ctx, vec![])).filter(|(_, r, _)| r.left() < 350.).map(|(s, ..)| s).collect();
    assert!(pins.iter().any(|s| s == "D2") && !pins.iter().any(|s| s == "D3"));
    app.save_preferences().unwrap();
    app.panes.layout.pins.watch.clear();
    app.restore_preferences().unwrap();
    assert!(app.panes.layout.pins.watch.contains("uno/D2"));
}

#[test]
fn inspector_opens_matching_captures_and_suppresses_stale_pin_links() {
    use embedded_lab::desktop::{
        Sample,
        capture::{Capture, Point, Signal},
    };
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.monitor.source = Some((app.project.clone(), app.board.clone()));
    app.monitor.analyzer.append(Capture {
        channels: vec![("D2".into(), Signal::Input(2))],
        points: vec![Point { tick: 0, sample: Sample { ready: true, ..Default::default() }, gap: false }],
        host: true,
        hz: 1_000_000,
        ..Default::default()
    });
    sidebar_click(&mut app, &ctx, "Pin inspector");
    dialog_click(&mut app, &ctx, "D2");
    dialog_click(&mut app, &ctx, "Show in logic analyzer");
    assert!(app.monitor.show && app.monitor.tab == 3);
    assert!(dialog_labels(&mut app, &ctx).contains("Host samples"));
    app.monitor.source = Some((app.project.clone(), "different".into()));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("Previous snapshot") && !labels.contains("Show in logic analyzer"));
}

#[test]
#[ignore = "release benchmark with full synthetic analyzer buffer"]
fn analyzer_full_buffer_benchmark() {
    use embedded_lab::desktop::{
        Sample,
        capture::{Capture, LIMIT, Point, Signal},
    };
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.panes.section = 1;
    app.panes.layout.output_height = Some(452.);
    app.monitor.show = true;
    app.monitor.tab = 3;
    let mut channels: Vec<_> = (2..8).map(|n| (format!("D{n}"), Signal::Output(n))).collect();
    channels.extend([("A0".into(), Signal::Analog(0)), ("A1".into(), Signal::Analog(1))]);
    let mut data = Capture {
        channels,
        backend: "Synthetic benchmark".into(),
        hz: 16_000_000,
        points: (0..LIMIT)
            .map(|i| {
                let mut adc = [0; 16];
                adc[0] = (i % 5001) as u16;
                adc[1] = 5000 - adc[0];
                Point {
                    tick: i as u64 * 100,
                    gap: false,
                    sample: Sample {
                        ready: true,
                        outputs: 0xfc,
                        levels: (i as u128 & 63) << 2,
                        adc_mv: Some(adc),
                    },
                }
            })
            .collect(),
        ..Default::default()
    };
    let mut tail = data.points.split_off(LIMIT - 112).into_iter();
    app.monitor.analyzer.append(data);
    for mode in ["Growing", "Full"] {
        let mut timings = vec![];
        for i in 0..112 {
            if let Some(point) = tail.next() {
                app.monitor.analyzer.append(Capture { points: vec![point], ..Default::default() });
            }
            let start = Instant::now();
            let out = frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(520. + (i * 3) as f32, 600.))]);
            if i == 10 {
                let labels = labels(out);
                assert!(labels.contains("A1") && labels.contains("Signals  8"), "{labels}");
                continue;
            }
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
            if i >= 12 {
                timings.push(start.elapsed().as_micros());
            }
        }
        timings.sort_unstable();
        eprintln!("{mode} analyzer · 100 frames · median {} µs · p95 {} µs", timings[49], timings[94]);
    }
}

#[test]
fn narrow_analyzer_keeps_controls_and_scale_visible_with_both_sidebars() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(false).unwrap();
    app.monitor.tab = 3;
    app.panes.section = 1;
    app.panes.layout.left_width = Some(302.);
    app.panes.layout.right_width = Some(319.);
    app.panes.layout.output_height = Some(272.);
    let mut render = || {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 550.))),
                ..Default::default()
            },
            |ctx| app.layout(ctx),
        )
    };
    render();
    let shapes: Vec<_> = text_shapes(render()).collect();
    for name in ["Logic analyzer", "Signals  1", "Rise", "Fall", "CSV", "VCD", "REPLAY", "0.000 s", "4.000 s"] {
        let (_, r, clip) = shapes.iter().find(|(s, _, _)| s == name).unwrap_or_else(|| panic!("missing {name}"));
        assert!(clip.expand(1.).contains_rect(*r), "{name} {r:?} outside {clip:?}");
    }
    assert!(!shapes.iter().any(|(s, ..)| s.contains("null") || s.contains("within_bounds")));
}

#[test]
fn wiring_view_keeps_analyzer_button_text_visible() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    assert!(app.wiring);
    app.monitor.replay(false).unwrap();
    app.monitor.tab = 3;
    frame(&mut app, &ctx, vec![]);
    let frame = frame(&mut app, &ctx, vec![]);
    let csv = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "CSV" => Some(t.override_text_color.unwrap_or(t.fallback_color)),
            _ => None,
        })
        .unwrap();
    assert!(csv.r() > 120 && csv.g() > 120 && csv.b() > 120, "CSV text {csv:?}");
}

#[test]
fn compact_board_pin_menu_and_undo() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Circuit"), false).unwrap();
    app.select_board("mega2560".into()).unwrap();
    frame(&mut app, &ctx, vec![]);
    let original = app.project.clone();
    let rail = app.canvas.test_pins["uno.5V"];
    assert_eq!(app.canvas.test_pins.len(), 3);
    let open = |app: &mut App| {
        let menu = right_click(app, &ctx, rail + vec2(170., 12.));
        assert!(menu.contains("Add pin…"), "{menu}");
        dialog_click(app, &ctx, "Add pin…");
        let picker = dialog_labels(app, &ctx);
        assert!(picker.contains("Add pin · Mega 2560"));
        assert!(!picker.lines().any(|s| matches!(s, "Left" | "Right" | "Top" | "Bottom")));
    };
    open(&mut app);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.project, original);
    open(&mut app);
    frame(&mut app, &ctx, vec![Event::Text("d53".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    let d53 = app.canvas.test_pins["uno.D53"];
    assert_eq!(rail, app.canvas.test_pins["uno.5V"]);
    let saved = app.project.clone();
    assert_ne!(saved, original);
    assert_eq!(
        saved.check().unwrap().unwrap()["connectivity_sha256"],
        original.check().unwrap().unwrap()["connectivity_sha256"]
    );
    app.book.save(&saved, None).unwrap();
    let reopened = app.book.open(&saved.name).unwrap();
    assert_eq!(reopened, saved);
    app.replace(reopened, true).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.canvas.test_pins["uno.D53"], d53);
    let menu = right_click(&mut app, &ctx, d53);
    assert!(!menu.contains("Move to other side"));
    dialog_click(&mut app, &ctx, "Hide pin");
    frame(&mut app, &ctx, vec![]);
    assert!(!app.canvas.test_pins.contains_key("uno.D53"));
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(app.project, saved);
    click(&mut app, &ctx, rail);
    open(&mut app);
    frame(&mut app, &ctx, vec![Event::Text("a15".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.project.graph.as_ref().unwrap()["wires"], json!([["uno.5V", "uno.A15"]]));
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(app.project, saved);
}

#[test]
fn pin_picker_adds_a_batch_and_keeps_compatible_layouts() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Circuit"), false).unwrap();
    app.select_board("mega2560".into()).unwrap();
    frame(&mut app, &ctx, vec![]);
    let at = app.canvas.test_pins["uno.5V"] + vec2(150., 10.);
    right_click(&mut app, &ctx, at);
    dialog_click(&mut app, &ctx, "Add pin…");
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("D5".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::SHIFT)]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.canvas.choosing_pin());
    frame(&mut app, &ctx, vec![Event::Text("D5".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.canvas.choosing_pin());
    assert!(!app.canvas.test_pins.contains_key("uno.D50"));
    frame(&mut app, &ctx, vec![Event::Text("3".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(!app.canvas.choosing_pin());
    app.select_board("mega1280".into()).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert!(app.canvas.test_pins.contains_key("uno.D53"));
    assert!(app.canvas.test_pins.contains_key("uno.D5"));
    app.select_board("uno".into()).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.canvas.test_pins.len(), 3);
}

#[cfg(target_os = "linux")]
#[test]
fn usb_inventory_shows_partial_results_and_handles_worker_loss() {
    use embedded_lab::desktop::ports::{Inventory, Port};
    use ports::Ports;
    let (_fixture, mut app, ctx) = desktop();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.dialog = Some(Dialog::Ports(Ports::Loading(rx)));
    assert!(dialog_labels(&mut app, &ctx).contains("Reading Linux"));
    let port = Port {
        tty: "ttyACM0".into(),
        vendor: 0x2341,
        product: 0x43,
        driver: Some("cdc_acm".into()),
        serial: None,
    };
    assert!(tx.send(Ok(Inventory { ports: vec![port], skipped: 1, truncated: true })).is_ok());
    let labels = dialog_labels(&mut app, &ctx);
    for text in ["Skipped 1", "incomplete", "/dev/ttyACM0", "2341:0043", "cdc_acm", "Unavailable"] {
        assert!(labels.contains(text), "{labels}");
    }
    app.dialog = Some(Dialog::Ports(Ports::Ready(Ok(Inventory::default()))));
    assert!(dialog_labels(&mut app, &ctx).contains("No ttyACM"));
    let (_, rx) = std::sync::mpsc::sync_channel(1);
    app.dialog = Some(Dialog::Ports(Ports::Loading(rx)));
    assert!(dialog_labels(&mut app, &ctx).contains("Scan interrupted"));
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn upload_uses_separate_build_trust_and_blocks_unsupported_profiles() {
    let (_fixture, mut app, ctx) = desktop();
    // Pre-select a USB board destination so Upload proceeds directly to build trust.
    app.on_board = true;
    app.selected_port = Some(embedded_lab::desktop::ports::Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
    });
    for board in [
        "uno",
        "nano",
        "nano-old",
        "nano168",
        "mega2560",
        "mega1280",
        "esp32",
        "esp32s2",
        "esp32s3",
        "esp32c3",
        "esp32c6",
        "esp32cam",
        "nodemcu-32s",
        "esp32doit-devkit-v1",
        "lolin32",
    ] {
        app.select_board(board.into()).unwrap();
        dialog_click(&mut app, &ctx, "Upload");
        let text = dialog_labels(&mut app, &ctx);
        assert!(text.contains("Build for upload review") && text.contains("Build once"), "{text}");
        assert!(matches!(&app.dialog, Some(Dialog::Build(snapshot, _))
            if snapshot.for_upload && !snapshot.simulate && snapshot.board == board));
        dialog_click(&mut app, &ctx, "Cancel");
        assert!(!app.monitor.busy() && app.dialog.is_none());
    }
    // Without a selected port, clicking Upload opens the port picker first.
    app.selected_port = None;
    app.select_board("uno".into()).unwrap();
    dialog_click(&mut app, &ctx, "Upload");
    assert!(matches!(app.dialog, Some(Dialog::Upload(_))));
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none());

    app.select_board("leonardo".into()).unwrap();
    app.ask_upload(&ctx);
    assert!(dialog_labels(&mut app, &ctx).contains("Upload unavailable"));
    dialog_click(&mut app, &ctx, "OK");
    assert!(!app.monitor.busy());
}

#[cfg(target_os = "linux")]
#[test]
fn upload_rejects_stale_and_failed_builds_without_scanning() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.source = Some((app.project.clone(), "mega2560".into()));
    app.upload = Some(upload::InlineUpload::Building);
    app.poll_inline_upload(&ctx);
    assert!(app.upload.is_none() && app.notice.contains("changed"));
    app.monitor.source = Some((app.project.clone(), app.board.clone()));
    app.monitor.result = json!({"firmware_error":"Invalid HEX checksum"});
    app.upload = Some(upload::InlineUpload::Building);
    app.poll_inline_upload(&ctx);
    assert!(
        matches!(&app.upload, Some(upload::InlineUpload::Failed(msg)) if msg.contains("Invalid HEX checksum"))
    );
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Upload did not start") && text.contains("Invalid HEX checksum"), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn upload_recovery_waits_for_dialog_and_acknowledgement() {
    use std::os::unix::fs::MetadataExt;
    let (fixture, mut app, ctx) = desktop();
    let dir = fixture.0.join(".siflux-upload-v1");
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let inode = dir.metadata().unwrap().ino();
    fs::write(dir.join(".writing"), format!("SiFlux upload v1 {inode}\n")).unwrap();
    fs::write(dir.join("application.hex"), b"fixture").unwrap();
    app.dialog = Some(Dialog::Info("Existing dialog", "Keep this"));
    app.check_upload_recovery(fixture.0.clone(), ctx.clone());
    app.poll_upload_recovery();
    assert!(matches!(app.dialog, Some(Dialog::Info("Existing dialog", _))));
    app.dialog = None;
    let end = Instant::now() + Duration::from_secs(3);
    while app.recovery.is_some() {
        assert!(Instant::now() < end);
        app.poll_upload_recovery();
        std::thread::sleep(Duration::from_millis(2));
    }
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Upload interrupted") && text.contains("Firmware state is uncertain"), "{text}");
    assert!(!dir.join("application.hex").exists() && dir.join(".writing").exists());
    dialog_click(&mut app, &ctx, "Acknowledge");
    assert!(app.dialog.is_none() && !dir.exists() && !app.monitor.busy());
}

#[test]
fn esp32_live_simulation_menu_shortcut_and_trust_labels() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let ctx = Context::default();
    theme::setup(&ctx);
    let menu_click = |app: &mut App, ctx: &Context, menu: &str, item: &str| {
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, clip)| (text == menu && clip.contains_rect(rect)).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing menu {menu}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, _)| (text == item).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing menu item {item}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
    };
    for (board, expected) in [
        ("esp32", "Run live in QEMU · bidirectional UART0"),
        ("esp32s3", "Run live in QEMU · bidirectional UART0"),
        ("esp32c3", "Run live in QEMU · bidirectional UART0"),
        ("esp32c6", "Run live in QEMU · bidirectional UART0 (FIFO-full RX)"),
        ("esp32s2", "Run live in QEMU · S2 prototype (UART TX only)"),
    ] {
        app.select_board(board.into()).unwrap();
        let snap = app.project.snapshot_live(board).unwrap();
        assert!(snap.live && snap.simulate && !snap.probing);
        assert_eq!(snap.requirement, embedded_lab::desktop::Requirement::Esp);
        menu_click(&mut app, &ctx, "Project", "Run");
        let text = dialog_labels(&mut app, &ctx);
        assert!(text.contains(expected), "{board}: {text}");
        dialog_click(&mut app, &ctx, "Cancel");
        assert!(app.dialog.is_none());
    }
    // Plain F5 triggers live mode on a plain ESP32 sketch.
    app.select_board("esp32".into()).unwrap();
    let _ = ctx.run(RawInput { events: vec![key(Key::F5, Modifiers::NONE)], ..Default::default() }, |ctx| {
        app.shortcuts(ctx)
    });
    let live_text = dialog_labels(&mut app, &ctx);
    assert!(live_text.contains("Run live in QEMU · bidirectional UART0"), "{live_text}");
    dialog_click(&mut app, &ctx, "Cancel");

    // Shift+F5 still runs the four-second GPIO13 check.
    let _ = ctx.run(RawInput { events: vec![key(Key::F5, Modifiers::SHIFT)], ..Default::default() }, |ctx| {
        app.shortcuts(ctx)
    });
    let check_text = dialog_labels(&mut app, &ctx);
    assert!(check_text.contains("Build and check GPIO13 registers in QEMU"), "{check_text}");
    dialog_click(&mut app, &ctx, "Cancel");
}

#[test]
fn serial_monitor_idle_hint_matches_sketch_and_circuit_modes() {
    let ctx = Context::default();
    theme::setup(&ctx);
    for (wiring, expected) in
        [(false, "Start a live simulation (F5) to send"), (true, "Start a live simulation (F5) to send")]
    {
        let mut monitor = Monitor::initial(wiring);
        monitor.tab = 2;
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 220.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| monitor.output(ui, false, wiring));
            },
        );
        let texts: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t.contains(expected)), "wiring={wiring}: {texts:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn destination_picker_switches_primary_action_and_serial_controls() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board("esp32".into()).unwrap();
    app.monitor.tab = 2;
    app.monitor.show = true;
    let sim = dialog_labels(&mut app, &ctx);
    for text in ["Simulator", "Run", "F5", "Replay 8N1"] {
        assert!(sim.contains(text), "{text} in {sim}");
    }
    assert!(!sim.contains("Upload") && !sim.contains("Connect"), "{sim}");

    // A board destination without a port asks for one and never shows simulator replay.
    app.on_board = true;
    let board = dialog_labels(&mut app, &ctx);
    for text in ["No port", "Upload", "Connect…", "Not connected", "Choose a USB port in the toolbar to send"] {
        assert!(board.contains(text), "{text} in {board}");
    }
    assert!(!board.contains("F5") && !board.contains("Replay 8N1"), "{board}");
    app.selected_port = Some(embedded_lab::desktop::ports::Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
    });
    let board = dialog_labels(&mut app, &ctx);
    assert!(board.contains("ttyUSB0") && board.contains("Connect to /dev/ttyUSB0 to send"), "{board}");
    assert!(matches!(&app.monitor.destination, crate::run::Destination::Board(Some(tty)) if tty == "ttyUSB0"));

    // F5 returns to the simulator; Ctrl+U returns to the board. Neither forgets the port.
    let press = |app: &mut App, key_event: Event| {
        let _ = ctx.run(RawInput { events: vec![key_event], ..Default::default() }, |ctx| app.shortcuts(ctx));
        app.dialog = None;
    };
    press(&mut app, key(Key::F5, Modifiers::NONE));
    assert!(!app.on_board && app.selected_port.is_some());
    press(&mut app, key(Key::U, Modifiers::CTRL));
    assert!(app.on_board);
}

#[cfg(target_os = "linux")]
#[test]
fn destination_menu_keeps_port_details_in_hover_text() {
    use embedded_lab::desktop::ports::{Inventory, Port};
    let ctx = context();
    let ready = Port {
        tty: "ttyUSB0".into(),
        vendor: 0x10c4,
        product: 0xea60,
        driver: Some("cp210x".into()),
        serial: Some("0001".into()),
    };
    let missing = Port { tty: "ttyUSB1".into(), vendor: 0x1a86, product: 0x7523, driver: None, serial: None };
    let render = |ports: Vec<Port>| {
        let mut menu = crate::ports::Watch::fixed(Ok(Inventory { ports, skipped: 0, truncated: false }));
        let out = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| menu.popover(ui, true, true, None));
        });
        text_shapes(out).map(|(text, ..)| text).collect::<Vec<_>>().join("|")
    };
    let menu = render(vec![ready, missing]);
    for text in ["Simulator", "CP210x USB-UART", "ttyUSB0", "CH340 USB-Serial", "No driver"] {
        assert!(menu.contains(text), "{text} in {menu}");
    }
    for clutter in ["10c4:ea60", "cp210x", "0001", "/dev/", "Offline", "Ports stay closed", "Selected", "Refresh"]
    {
        assert!(!menu.contains(clutter), "{clutter} in {menu}");
    }
    assert!(render(vec![]).contains("No USB boards"));
}
