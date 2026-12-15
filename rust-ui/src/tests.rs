use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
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
        fs::remove_dir_all(&self.0).unwrap()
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
    app.ask_build(true, None);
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
            assert!(matches!(app.dialog, Some(Dialog::Save(_))));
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
