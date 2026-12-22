use super::*;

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
    let mut app = fixture.app();
    edit_draft(&mut app);
    app.choose(Project::new("RGB"), false);
    assert!(matches!(app.dialog, Some(Dialog::Replace { .. })));
    assert!(app.project.graph.is_none());
    app.dialog = None;
    app.ask_build(&Context::default(), true, None);
    assert!(matches!(app.dialog, Some(Dialog::Build(..))));
    assert!(!app.monitor.busy());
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
        let req = app.project.snapshot_live(board, None).unwrap().requirement;
        let avr = req == embedded_lab::desktop::Requirement::Avr;
        let ready = if avr { setup::Status::new(&app.book).ready() } else { BUILDS_ESP32 };
        let input = RawInput { events: vec![key(Key::F5, Modifiers::NONE)], ..Default::default() };
        let _ = ctx.run(input, |ctx| app.shortcuts(ctx));
        if ready {
            assert!(matches!(app.dialog, Some(Dialog::Build(ref b, _)) if b.board == board && b.simulate));
        } else if avr {
            assert!(matches!(app.dialog, Some(Dialog::Setup(..))));
        } else {
            assert!(app.dialog.is_none() && app.notice.contains("needs Linux for now"), "{}", app.notice);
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

#[cfg(target_os = "linux")]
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
        let snap = app.project.snapshot_live(board, None).unwrap();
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
