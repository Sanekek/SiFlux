use super::*;
use serde_json::{Value, json};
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

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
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
    fn root(&self) -> PathBuf {
        self.0.join("Book with spaces")
    }
    fn book(&self) -> Book {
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
    fs::write(&path, vec![b'a'; 65537]).unwrap();
    assert!(book.open("Untitled").is_err());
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
    let bytes = p.snapshot("uno", true, Some(3)).unwrap();
    let request: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(request["tabs"].get("AGENTS.md").is_none());
    assert_eq!(request["circuit"]["version"], 2);
    assert!(p.snapshot("uno", true, Some(4)).is_err());
    assert!(p.snapshot("nano", true, None).is_err());
    assert!(p.snapshot("nano", false, None).is_ok());
    assert!(p.snapshot("--help", false, None).is_err());
    assert!(Project::new("Circuit").snapshot("uno", true, None).is_err());
    assert!(
        Project::new("Sketch")
            .snapshot("uno", true, Some(5))
            .is_err()
    );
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
#[test]
fn dirty_switch_and_build_stay_pending() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.project
        .files
        .get_mut(&app.active)
        .unwrap()
        .push_str("// draft");
    app.choose(Project::new("RGB"), false);
    assert!(matches!(app.dialog, Some(Dialog::Replace(..))));
    assert!(app.project.graph.is_none());
    app.dialog = None;
    app.ask_build(&Context::default(), true, None);
    assert!(matches!(app.dialog, Some(Dialog::Build(_))));
    assert!(!app.monitor.busy());
}
#[test]
fn headless_layout_all_views() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    for name in ["Sketch", "Circuit", "Blink", "RGB"] {
        app.replace(Project::new(name), false).unwrap();
        for size in [vec2(1024., 640.), vec2(1366., 850.)] {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.layout(ctx));
            assert!(output.shapes.len() > 40);
            assert!(!app.monitor.busy());
        }
    }
}

#[test]
fn approval_bound_to_exact_board_and_inputs() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let bytes = app.project.snapshot("uno", false, None).unwrap();
    assert!(app.matches_snapshot(&bytes));
    app.board = "nano".into();
    assert!(!app.matches_snapshot(&bytes));
    app.board = "uno".into();
    app.project.files.get_mut(&app.active).unwrap().push(' ');
    assert!(!app.matches_snapshot(&bytes));
    assert!(!app.monitor.busy());
}

fn frame(app: &mut App, ctx: &Context, events: Vec<Event>) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
        events,
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        app.layout(ctx);
        app.dialog(ctx)
    });
}

fn click(app: &mut App, ctx: &Context, pos: Pos2) {
    frame(app, ctx, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}

fn dialog_labels(app: &mut App, ctx: &Context) -> String {
    frame(app, ctx, vec![]);
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        app.layout(ctx);
        app.dialog(ctx);
    })
    .shapes
    .into_iter()
    .filter_map(|s| match s.shape {
        Shape::Text(t) => Some(t.galley.text().to_owned()),
        _ => None,
    })
    .collect::<Vec<_>>()
    .join("\n")
}
fn dialog_click(app: &mut App, ctx: &Context, label: &str) {
    frame(app, ctx, vec![]);
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
        ..Default::default()
    };
    let pos = ctx
        .run(input, |ctx| {
            app.layout(ctx);
            app.dialog(ctx);
        })
        .shapes
        .into_iter()
        .find_map(|shape| match shape.shape {
            Shape::Text(text) if text.galley.text() == label => {
                Some(Rect::from_min_size(text.pos, text.galley.size()).center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing dialog control {label}"));
    click(app, ctx, pos);
}

#[test]
fn close_dialog_offers_save_recovery_and_cancel() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.project
        .files
        .get_mut(&app.active)
        .unwrap()
        .push_str("// draft");
    app.dialog = Some(Dialog::Close);
    let ctx = Context::default();
    theme::setup(&ctx);
    let labels = dialog_labels(&mut app, &ctx);
    for expected in [
        "Close SiFlux?",
        "Unsaved changes in Untitled.ino",
        "Save and quit",
        "Quit",
        "Cancel",
    ] {
        assert!(
            labels.contains(expected),
            "{expected} missing from {labels}"
        );
    }
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none());
    assert!(!app.closing);
}

#[test]
fn close_dialog_quit_keeps_recovery_copy() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.project
        .files
        .get_mut(&app.active)
        .unwrap()
        .push_str("// draft");
    app.dialog = Some(Dialog::Close);
    let ctx = Context::default();
    theme::setup(&ctx);
    dialog_click(&mut app, &ctx, "Quit");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.draft().unwrap(), Some(app.project.clone()));

    let draft = app.project.clone();
    drop(app);
    let reopened = App::new(Ok(fixture.book())).unwrap();
    assert!(reopened.dialog.is_none());
    assert!(reopened.dirty());
    assert!(reopened.base.is_none());
    assert_eq!(reopened.project, draft);
    assert_eq!(reopened.book.draft().unwrap(), Some(draft));
}

#[test]
fn close_dialog_save_saves_project_and_quits() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.save(Some("Blink")).unwrap();
    app.project
        .files
        .get_mut(&app.active)
        .unwrap()
        .push_str("// draft");
    app.dialog = Some(Dialog::Close);
    let ctx = Context::default();
    theme::setup(&ctx);
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.open("Blink").unwrap(), app.project);
    assert!(app.book.draft().unwrap().is_none());
}

#[test]
fn close_dialog_save_new_project_asks_for_name_then_quits() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.project
        .files
        .get_mut(&app.active)
        .unwrap()
        .push_str("// draft");
    app.dialog = Some(Dialog::Close);
    let ctx = Context::default();
    theme::setup(&ctx);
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
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.save(Some("Blink")).unwrap();
    app.project
        .files
        .get_mut(&app.active)
        .unwrap()
        .push_str("// draft");
    fs::write(fixture.root().join("Blink/Blink.ino"), "// changed on disk").unwrap();
    app.dialog = Some(Dialog::Close);
    let ctx = Context::default();
    theme::setup(&ctx);
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(!app.closing);
    assert!(matches!(app.dialog, Some(Dialog::Close)));
    assert!(app.notice.contains("Files changed on disk"));
    dialog_click(&mut app, &ctx, "Quit");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.draft().unwrap(), Some(app.project.clone()));
}

#[test]
fn desktop_controls_change_views_and_require_approval() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(90., 158.));
    assert_eq!(app.active, "AGENTS.md");
    click(&mut app, &ctx, pos2(90., 128.));
    assert_eq!(app.active, "Untitled.ino");
    click(&mut app, &ctx, pos2(520., 108.));
    frame(&mut app, &ctx, vec![Event::Text("/* test */".into())]);
    assert!(app.project.files[&app.active].contains("/* test */"));
    click(&mut app, &ctx, pos2(530., 613.));
    assert_eq!(app.monitor.tab, 2);
    click(&mut app, &ctx, pos2(1270., 22.));
    assert!(matches!(app.dialog, Some(Dialog::Build(_))));
    assert!(!app.monitor.busy());
}
#[test]
fn canvas_pointer_wires_and_undo() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.replace(Project::new("Circuit"), false).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(579., 246.));
    click(&mut app, &ctx, pos2(579., 262.));
    assert_eq!(
        app.project.graph.as_ref().unwrap()["wires"],
        json!([["uno.5V", "uno.D2"]])
    );
    click(&mut app, &ctx, pos2(405., 64.));
    assert_eq!(app.project.graph.as_ref().unwrap()["wires"], json!([]));
}

#[test]
fn project_menu_attaches_wiring_without_replacing_firmware() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.replace(Project::new("Blink"), false).unwrap();
    let files = app.project.files.clone();
    let ctx = Context::default();
    theme::setup(&ctx);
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
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.replace(Project::new("RGB"), false).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    let label = pos2(764., 203.);
    click(&mut app, &ctx, label);
    click(&mut app, &ctx, label);
    frame(&mut app, &ctx, vec![Event::Text("4.7k".into())]);
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.project.graph.as_ref().unwrap()["properties"]["r1"]["ohms"],
        4700
    );
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(app.project, app.clean);
}

#[test]
fn save_commits_in_progress_caption_and_invalid_value_blocks_save() {
    for input in ["1.23", "2.2k"] {
        let fixture = Fixture::new();
        let mut app = App::new(Ok(fixture.book())).unwrap();
        app.replace(Project::new("RGB"), false).unwrap();
        let ctx = Context::default();
        theme::setup(&ctx);
        frame(&mut app, &ctx, vec![]);
        let label = pos2(764., 203.);
        click(&mut app, &ctx, label);
        click(&mut app, &ctx, label);
        frame(&mut app, &ctx, vec![Event::Text(input.into())]);
        app.ask_save(false);
        if input == "1.23" {
            assert!(app.dialog.is_none());
            assert_eq!(app.project, app.clean);
        } else {
            assert!(matches!(app.dialog, Some(Dialog::Save(..))));
            assert_eq!(
                app.project.graph.as_ref().unwrap()["properties"]["r1"]["ohms"],
                2200
            );
        }
    }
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

#[test]
fn composer_sends_plain_language_and_preserves_shift_enter() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(1110., 680.));
    let enter = |modifiers| Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("hello".into()), enter(Modifiers::SHIFT)],
    );
    assert!(!app.agent.busy());
    app.agent.scripted = Some(answer().to_string());
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("there".into()), enter(Modifiers::NONE)],
    );
    assert!(app.dialog.is_none());
    assert!(app.agent.busy());
    finish_reply(&mut app, &ctx);
    assert_eq!(
        app.agent.messages,
        [
            ("You".into(), "hello\nthere".into()),
            ("Codex".into(), "Hello!".into())
        ]
    );
    assert!(!app.dirty());
}

#[test]
fn agent_edits_are_undoable_and_build_authority_expires() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited\r\n"}]);
    reply["action"] = json!("build");
    app.agent.chat_only = true;
    assert!(app.receive_agent(&reply.to_string()).is_err());
    app.agent.chat_only = false;
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.project.files[&app.active], "// edited\r\n");
    assert_eq!(app.undo_review.as_ref().unwrap().0, app.clean);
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
fn turbo_wiring_and_new_chat_reset() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.replace(Project::new("Circuit"), false).unwrap();
    let mut reply = answer();
    reply["parts"] =
        json!([{"id":"lamp","kind":"LED","value":"blue","x":520,"y":60,"rotation":90}]);
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.project, app.clean);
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
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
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
        assert!(
            app.agent
                .status
                .contains(if cancel { "Stopped" } else { "discarded" })
        );
        assert!(!app.dirty());
    }
}

#[test]
fn turbo_feedback_only_shares_the_validated_location() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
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
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(1090., 759.));
    frame(&mut app, &ctx, vec![]);
    assert!(Popup::is_any_open(&ctx));
    click(&mut app, &ctx, pos2(1090., 680.));
    assert!(app.agent.model > 0);
    click(&mut app, &ctx, pos2(1225., 759.));
    frame(&mut app, &ctx, vec![]);
    assert!(Popup::is_any_open(&ctx));
    click(&mut app, &ctx, pos2(1225., 680.));
    assert!(app.agent.effort > 0);
    click(&mut app, &ctx, pos2(1110., 680.));
    frame(&mut app, &ctx, vec![Event::Text("hello".into())]);
    app.agent.scripted = Some(answer().to_string());
    click(&mut app, &ctx, pos2(1315., 759.));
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
    edited
        .files
        .get_mut("Untitled.ino")
        .unwrap()
        .push_str("// changed");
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
    let mut app = App::new(Ok(dest.book())).unwrap();
    app.choose(other.open("Untitled").unwrap(), false);
    assert!(app.base.is_none());
    app.save(Some("Copied")).unwrap();
    assert_eq!(other.names().unwrap(), ["Untitled"]);
    assert_eq!(other.open("Untitled").unwrap(), original);
    assert_eq!(app.book.names().unwrap(), ["Copied"]);
    let link = source.0.join("linked");
    symlink(source.root(), &link).unwrap();
    assert!(Book::existing(&link).is_err());
}

#[test]
fn preferences_restore_hidden_resized_panels_and_agent_on_exit() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    for (from, to) in [
        (pos2(372., 300.), pos2(314., 300.)),
        (pos2(1010., 300.), pos2(955., 300.)),
        (pos2(600., 591.), pos2(600., 530.)),
    ] {
        frame(&mut app, &ctx, vec![Event::PointerMoved(from)]);
        for (pos, pressed) in [(from, true), (to, false)] {
            frame(
                &mut app,
                &ctx,
                vec![Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                }],
            );
            if pressed {
                frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
                frame(&mut app, &ctx, vec![]);
            }
        }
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
    app.agent
        .messages
        .push(("You".into(), "private text".into()));
    app.sketch_board
        .clone_from(&app.profiles.iter().find(|(id, _)| id != "uno").unwrap().0);
    let board = app.sketch_board.clone();
    frame(&mut app, &ctx, vec![]);
    eframe::App::on_exit(&mut app, None);
    drop(app);
    let path = fixture.root().join(".rust-preferences.json");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!fs::read_to_string(&path).unwrap().contains("private text"));
    let mut app = App::new(Ok(fixture.book())).unwrap();
    check_sizes(&app.panes.layout);
    assert!(!app.panes.layout.left && !app.panes.layout.right && !app.monitor.show);
    assert!(app.panes.layout.collapsed && app.monitor.zoom);
    assert_eq!(
        (app.panes.section, app.monitor.tab, app.monitor.baud),
        (1, 2, 115200)
    );
    assert_eq!((app.agent.model, app.agent.effort), (2, 3));
    assert!(app.agent.turbo && app.agent.messages.is_empty());
    assert_eq!(app.board, board);
    app.replace(Project::new("Circuit"), false).unwrap();
    assert_eq!(app.board, "uno");
    app.replace(Project::new("Sketch"), false).unwrap();
    assert_eq!(app.board, board);
    assert!(!app.monitor.show);
    app.panes.layout.left = true;
    app.panes.layout.right = true;
    app.monitor.show = true;
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    check_sizes(&app.panes.layout);
    app.agent.chat_only = true;
    app.save_preferences().unwrap();
    drop(app);
    assert!(App::new(Ok(fixture.book())).unwrap().agent.chat_only);
}

#[test]
fn preferences_reject_links_corruption_and_unknown_choices() {
    let fixture = Fixture::new();
    let app = App::new(Ok(fixture.book())).unwrap();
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
    fs::write(&path, data.to_string()).unwrap();
    let app = App::new(Ok(fixture.book())).unwrap();
    assert_eq!(app.panes.layout.window, [840., 8192.]);
    assert_eq!((app.agent.model, app.agent.effort), (0, 0));
    assert_eq!(app.board, "uno");
    assert!(app.agent.chat_only && !app.agent.turbo);
    drop(app);
    for invalid in ["{".to_owned(), format!("{data}{}", " ".repeat(4096))] {
        fs::write(&path, invalid).unwrap();
        let app = App::new(Ok(fixture.book())).unwrap();
        assert!(app.notice.contains("Preferences unavailable"));
        assert!(!app.agent.turbo);
    }
    let other = fixture.0.join("other");
    fs::rename(&path, &other).unwrap();
    fs::write(&other, data.to_string()).unwrap();
    symlink(&other, &path).unwrap();
    let app = App::new(Ok(fixture.book())).unwrap();
    assert!(app.notice.contains("Preferences unavailable"));
    symlink(&other, fixture.root().join(".rust-preferences.tmp")).unwrap();
    app.save_preferences().unwrap();
    assert_eq!(fs::read_to_string(other).unwrap(), data.to_string());
}

#[test]
fn dev_preference_round_trips_and_old_files_still_load() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    assert!(!app.dev);
    app.dev = true;
    app.save_preferences().unwrap();
    drop(app);
    let app = App::new(Ok(fixture.book())).unwrap();
    assert!(app.dev);
    let path = fixture.root().join(".rust-preferences.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    data.as_object_mut().unwrap().remove("dev");
    fs::write(&path, data.to_string()).unwrap();
    drop(app);
    let app = App::new(Ok(fixture.book())).unwrap();
    assert!(!app.dev);
    assert!(!app.notice.contains("Preferences unavailable"));
}

#[test]
fn dev_menu_is_in_the_top_bar_only_in_dev_mode() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    let labels = |app: &mut App, ctx: &Context| {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 822.))),
                ..Default::default()
            },
            |ctx| app.layout(ctx),
        );
        out.shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    Rect::from_min_size(text.pos, text.galley.size()),
                    shape.clip_rect,
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(
        !labels(&mut app, &ctx)
            .iter()
            .any(|(text, ..)| text == "Dev")
    );
    app.dev = true;
    let labels = labels(&mut app, &ctx);
    let menu = |name: &str| {
        labels
            .iter()
            .find(|(text, ..)| text == name)
            .map(|(_, rect, clip)| (*rect, *clip))
    };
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

#[test]
fn dev_preview_circuit_diff_is_read_only() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.open_preview(preview::Scenario::CircuitDiff);
    assert!(matches!(app.dialog, Some(Dialog::Preview(_))));
    let ctx = Context::default();
    theme::setup(&ctx);
    let labels = dialog_labels(&mut app, &ctx);
    for expected in [
        "Dev preview · Circuit diff",
        "Sample data · nothing is applied, saved, built or sent",
        "330 Ω → 470 Ω",
        "−  r2.2 ↔ uno.D12",
        "+  r2.2 ↔ uno.D11",
        "2 added",
        "1 removed",
        "Preview · sample changes",
    ] {
        assert!(
            labels.contains(expected),
            "{expected} missing from {labels}"
        );
    }
    assert_eq!(app.project, Project::new("Sketch"));
}

#[test]
fn dev_previews_cover_output_chat_and_source() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    for (scenario, expected) in [
        (
            preview::Scenario::BuildFailure,
            &[
                "Dev preview · Build failure",
                "Failed · sample diagnostics",
                "error: 'D12' was not declared in this scope",
            ][..],
        ),
        (
            preview::Scenario::D13Trace,
            &[
                "Dev preview · D13 trace",
                "D13 trace",
                "D13  ·",
                "Measured interval",
            ][..],
        ),
        (
            preview::Scenario::ChatReply,
            &[
                "Dev preview · Chat reply",
                "Codex conversation",
                "You",
                "Codex",
                "Applied to editor · unsaved",
            ][..],
        ),
        (
            preview::Scenario::SourceDiff,
            &[
                "Dev preview · Source diff",
                "Proposed sketch change",
                "-   delay(500);",
                "+   if (millis() - last >= HALF_PERIOD_MS) {",
            ][..],
        ),
    ] {
        app.open_preview(scenario);
        let labels = dialog_labels(&mut app, &ctx);
        for expected in expected {
            assert!(
                labels.contains(expected),
                "{expected} missing from {labels}"
            );
        }
        assert_eq!(app.project, Project::new("Sketch"));
    }
}

#[test]
fn dev_preview_serial_burst_streams_quickly() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.open_preview(preview::Scenario::SerialBurst);
    let ctx = Context::default();
    theme::setup(&ctx);
    let labels = dialog_labels(&mut app, &ctx);
    for expected in [
        "Dev preview · Serial burst",
        "Serial monitor",
        "115200",
        "bytes ·",
    ] {
        assert!(
            labels.contains(expected),
            "{expected} missing from {labels}"
        );
    }
    assert_eq!(app.project, Project::new("Sketch"));
}

#[test]
fn restart_target_is_an_existing_executable() {
    let path = launch_path().unwrap();
    assert!(path.is_absolute() && path.is_file());
}

#[test]
fn circuit_review_matches_switch_fixture_and_keeps_edits_pending() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let mut base = Project::new("Circuit");
    let mut graph: Value =
        serde_json::from_str(include_str!("../../fixtures/button.json")).unwrap();
    graph["version"] = json!(2);
    base.graph = Some(graph);
    app.replace(base.clone(), true).unwrap();
    let mut reply = answer();
    reply["parts"] = json!([
        {"id":"toggle","kind":"Switch","x":520,"y":50,"rotation":0,"value":""},
        {"id":"r1","kind":"Resistor","x":360,"y":286,"rotation":0,"value":"470"}
    ]);
    reply["remove"] = json!(["sw"]);
    reply["connect"] = json!([{"a":"uno.D2","b":"toggle.A"},{"a":"toggle.B","b":"uno.GND"},{"a":"r2.2","b":"toggle.A"}]);
    reply["files"] = json!([{"name":base.main(),"text":"// proposed\n"}]);
    reply["action"] = json!("build");
    let reply = reply.to_string();
    app.receive_agent(&reply).unwrap();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    let labels = |app: &mut App| {
        let out = ctx.run(RawInput::default(), |ctx| app.layout(ctx));
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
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
    assert_eq!(
        app.project.graph.as_ref().unwrap()["properties"]["r1"]["ohms"],
        470
    );
    assert_eq!(app.undo_review.unwrap().0, base);
}

#[test]
fn offline_wiring_review_works_with_both_sidebars_hidden() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.replace(Project::new("Circuit"), false).unwrap();
    app.panes.layout.left = false;
    app.panes.layout.right = false;
    let (next,diff)=app.project.review(r#"{"summary":"Add an LED","files":[],"parts":[{"id":"lamp","kind":"LED","value":"blue","x":520,"y":60,"rotation":90}],"remove":[],"connect":[],"disconnect":[],"action":"none","contact":0}"#,false).unwrap();
    app.review_wiring(next.clone(), diff, None).unwrap();
    let ctx = Context::default();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(1317., 568.));
    assert_eq!(app.project, next);
    assert!(app.agent.messages.is_empty() && app.agent.build.is_none());
}

#[test]
fn missing_part_values_block_the_whole_reply_until_corrected() {
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    let base = Project::new("Circuit");
    app.replace(base.clone(), true).unwrap();
    for (kind, unit, value) in [
        ("Potentiometer", "ohms", "10000"),
        ("Capacitor", "picofarads", "100000"),
        ("Inductor", "nanohenries", "10000"),
    ] {
        let mut reply = answer();
        reply["files"] = json!([{"name":base.main(),"text":"// proposed"}]);
        reply["parts"] =
            json!([{"id":"part1","kind":kind,"value":"","x":400,"y":100,"rotation":0}]);
        let error = app
            .receive_agent(&reply.to_string())
            .unwrap_err()
            .to_string();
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
    let fixture = Fixture::new();
    let mut app = App::new(Ok(fixture.book())).unwrap();
    app.replace(Project::new("Circuit"), false).unwrap();
    let mut wiring = answer();
    wiring["summary"] = json!("Add a lamp");
    wiring["parts"] =
        json!([{"id":"lamp","kind":"LED","value":"blue","x":520,"y":60,"rotation":90}]);
    app.receive_agent(&wiring.to_string()).unwrap();
    app.decide_wiring(true);
    let mut sketch = answer();
    sketch["files"] = json!([{"name":app.active,"text":"// firmware only"}]);
    app.receive_agent(&sketch.to_string()).unwrap();
    assert!(app.agent.status.contains("wiring unchanged"));
    let applied = app.project.clone();
    let ctx = Context::default();
    theme::setup(&ctx);
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(686., 64.));
    assert!(matches!(app.dialog, Some(Dialog::CircuitDiff)));
    let out = ctx.run(RawInput::default(), |ctx| {
        app.layout(ctx);
        app.dialog(ctx)
    });
    let labels = out
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        labels.contains(&"1 added") && labels.contains(&"Close") && !labels.contains(&"Accept")
    );
    assert!(
        app.last_wiring
            .as_ref()
            .unwrap()
            .diff
            .contains("Add a lamp")
    );
    frame(
        &mut app,
        &ctx,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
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
