use super::*;
use crate::app::dialogs::Then;

#[test]
fn dirty_switch_and_build_stay_pending() {
    let fixture = Fixture::new();
    fixture.install_tools();
    let mut app = fixture.app();
    app.replace(Project::new("Sketch"), false).unwrap();
    edit_draft(&mut app);
    app.choose(Project::new("RGB"), false);
    assert!(matches!(app.dialog, Some(Dialog::Replace(..))));
    assert!(app.project.graph.is_none());
    app.dialog = None;
    app.ask_build(&Context::default(), true);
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
    let new = |kind| Project { board: Some(named("uno")), ..Project::new(kind) };
    assert_eq!(press(shift, Key::N), new("RGB"));
    assert_eq!(press(Modifiers::CTRL | Modifiers::ALT, Key::N), new("Circuit"));
    assert_eq!(press(Modifiers::CTRL, Key::N), new("Sketch"));
    press(shift, Key::S);
    assert!(matches!(app.dialog, Some(Dialog::Save(_, Then::Stay))));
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
        "c3-supermini",
        "c6-supermini",
        "xiao-c3",
        "xiao-c6",
        "xiao-s3",
        "nano-esp32",
    ] {
        let (fixture, mut app, ctx) = desktop();
        app.replace(Project::new("Sketch"), false).unwrap();
        let board = named(board);
        app.select_board(board).unwrap();
        let mut press = || {
            let input = RawInput { events: vec![key(Key::F5, Modifiers::NONE)], ..Default::default() };
            let _ = ctx.run(input, |ctx| app.shortcuts(ctx));
            assert!(!app.monitor.busy());
            (app.dialog.take(), app.notice.clone())
        };
        if board.family() == Family::Esp32 && !SIMULATES_ESP32 {
            let (dialog, notice) = press();
            assert!(dialog.is_none() && notice.contains("needs Linux for now"), "{notice}");
            fixture.forget_tools();
            app.ask_build(&ctx, false);
            assert!(matches!(app.dialog.take(), Some(Dialog::Setup(_))));
            fixture.install_tools();
            app.ask_build(&ctx, false);
            assert!(matches!(app.dialog.take(), Some(Dialog::Build(b, _)) if b.board == board && !b.simulate));
            continue;
        }
        fixture.forget_tools();
        assert!(matches!(press(), (Some(Dialog::Setup(_)), _)));
        fixture.install_tools();
        assert!(matches!(press(), (Some(Dialog::Build(b, _)), _) if b.board == board && b.simulate));
    }
}

#[test]
fn a_build_asks_for_what_its_board_needs() {
    let (fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Sketch"), false).unwrap();
    let asked = |app: &mut App| {
        app.ask_build(&ctx, false);
        dialog_labels(app, &ctx)
    };
    app.select_board(named("esp32")).unwrap();
    // The compiler cannot work below a folder with shell characters.
    let bad = if cfg!(windows) { PathBuf::from(r"C:\bad&dir") } else { fixture.path().join("bad&dir") };
    TOOLS.set(Some(bad));
    let text = asked(&mut app);
    assert!(text.contains("only plain letters") && !text.contains("Install for ESP32"), "{text}");
    fixture.forget_tools();
    let text = asked(&mut app);
    let (esp_dl, total_dl) = if cfg!(windows) {
        ("1.5 GB", "1.6 GB")
    } else if cfg!(target_os = "macos") {
        ("1.3 GB", "1.4 GB")
    } else {
        ("1.4 GB", "1.5 GB")
    };
    for expected in [
        "ESP32 boards",
        "Install for ESP32",
        total_dl,
        "5.6 GB",
        "Arduino",
        "GitHub",
        "Includes the Arduino AVR compiler.",
    ] {
        assert!(text.contains(expected), "{expected} missing from {text}");
    }
    let root = fixture.install_tools();
    fs::remove_dir_all(root.join("esp32")).unwrap();
    let text = asked(&mut app);
    for expected in [esp_dl, "5.2 GB", "GitHub"] {
        assert!(text.contains(expected), "{expected} missing from {text}");
    }
    assert!(!text.contains("Includes the Arduino AVR compiler."), "{text}");
    // An AVR board needs less.
    app.select_board(named("uno")).unwrap();
    assert!(asked(&mut app).contains("Trust this project?"));
    // The files of another version have to go first.
    app.select_board(named("esp32")).unwrap();
    fs::create_dir(root.join("esp32")).unwrap();
    let text = asked(&mut app);
    assert!(text.contains("not from this version") && !text.contains("Install for ESP32"), "{text}");
    dialog_click(&mut app, &ctx, "Remove…");
    let text = dialog_labels(&mut app, &ctx);
    assert!(
        text.contains(&format!(
            "Remove {}? Installing it again downloads {esp_dl}.",
            root.join("esp32").display()
        )) && !text.contains("Close"),
        "{text}"
    );
    dialog_click(&mut app, &ctx, "Keep");
    assert!(root.join("esp32").exists());
    dialog_click(&mut app, &ctx, "Remove…");
    dialog_click(&mut app, &ctx, "Remove");
    let until = Instant::now() + Duration::from_secs(5);
    let text = loop {
        let text = dialog_labels(&mut app, &ctx);
        if text.contains("Removed.") || Instant::now() > until {
            break text;
        }
    };
    assert!(text.contains("Removed.") && text.contains("Install for ESP32"), "{text}");
    assert!(!root.join("esp32").exists() && root.join("ready").exists());
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none());
}

#[test]
fn build_prompt_shows_local_errors_and_blocks_execution_if_trust_fails() {
    let (fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.project.files.insert("motor.h".into(), String::new());
    app.notice = "Unrelated board error".into();
    let snapshot = app.project.snapshot(named("uno"), false).unwrap();
    app.dialog = Some(Dialog::Build(snapshot, None));
    let labels = dialog_labels(&mut app, &ctx);
    assert_eq!(labels.matches("Unrelated board error").count(), 1);
    for expected in [
        "Trust this project?",
        "Arduino Uno · Build only",
        "View files & libraries (2)",
        "Build once",
        "Trust and build",
    ] {
        assert!(labels.contains(expected), "{expected} missing from {labels}");
    }
    let (reach, unlimited) = crate::assistant::runs::reach();
    if unlimited {
        assert!(labels.contains(reach), "{reach} missing from {labels}");
    } else {
        assert!(labels.contains("Sandboxed · no network"), "{labels}");
    }
    assert_eq!(
        labels.matches("motor.h").count(),
        1,
        "motor.h should appear only in the Files tree until Details is expanded: {labels}"
    );
    assert!(!labels.contains("main sketch"), "Details should start collapsed: {labels}");
    dialog_click(&mut app, &ctx, "View files & libraries (2)");
    let expanded = dialog_labels(&mut app, &ctx);
    assert_eq!(expanded.matches("motor.h").count(), 2, "{expanded}");
    assert!(expanded.contains("main sketch"), "{expanded}");
    fs::create_dir(fixture.root().join(".rust-trust-Untitled")).unwrap();
    dialog_click(&mut app, &ctx, "Trust and build");
    assert!(dialog_labels(&mut app, &ctx).contains("Could not save trust"));
    assert!(!app.monitor.busy() && !app.book.trusted(&app.project));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
}

#[test]
fn simulation_prompt_identifies_the_run_and_cancels_without_trust() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Sketch"), false).unwrap();
    let snapshot = app.project.snapshot(named("uno"), true).unwrap();
    app.dialog = Some(Dialog::Build(snapshot, None));
    let labels = dialog_labels(&mut app, &ctx);
    for expected in ["Build and simulate", "Trust and run", "Run once"] {
        assert!(labels.contains(expected), "{expected} missing from {labels}");
    }
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none() && !app.monitor.busy() && !app.book.trusted(&app.project));
}

#[test]
fn approval_bound_to_exact_board_and_inputs() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let snapshot = app.project.snapshot(named("uno"), false).unwrap();
    assert!(app.matches_snapshot(&snapshot));
    app.project.files.get_mut("AGENTS.md").unwrap().push(' ');
    assert!(!app.matches_snapshot(&snapshot));
    app.project.files.get_mut("AGENTS.md").unwrap().pop();
    app.select_board(named("nano")).unwrap();
    assert!(!app.matches_snapshot(&snapshot));
    app.select_board(named("uno")).unwrap();
    app.project.files.get_mut(&app.active).unwrap().push(' ');
    assert!(!app.matches_snapshot(&snapshot));
    app.dialog = Some(Dialog::Build(snapshot, None));
    frame(&mut app, &context(), vec![]);
    assert!(app.dialog.is_none() && app.notice.contains("Snapshot changed"));
    assert!(!app.monitor.busy());
}

#[test]
fn a_board_without_a_simulator_builds_and_says_why_it_cannot_run() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let ctx = Context::default();
    theme::setup(&ctx);
    app.new_project("Blink");
    app.select_board(named("nodemcu")).unwrap();
    let press = |app: &mut App, modifiers: Modifiers| {
        app.notice.clear();
        let input = RawInput { events: vec![key(Key::F5, modifiers)], ..Default::default() };
        let _ = ctx.run(input, |ctx| app.shortcuts(ctx));
        (std::mem::take(&mut app.notice), app.dialog.take().is_some() || app.monitor.busy())
    };
    let refusal = ("SiFlux has no simulator for this board. Use Build.".to_owned(), false);
    assert_eq!(press(&mut app, Modifiers::NONE), refusal);
    assert_eq!(press(&mut app, Modifiers::SHIFT), refusal);
    // A breakpoint does not make it sound as if the sketch runs.
    let main = app.project.main();
    app.toggle_breakpoint(&main, 4);
    assert_eq!(press(&mut app, Modifiers::NONE), refusal);

    // An assistant that asks for a run gets a build.
    if embedded_lab::desktop::check_build("nodemcu").is_ok() {
        let mut reply = answer();
        reply["action"] = json!("check");
        app.receive_agent(&reply.to_string()).unwrap();
        assert!(matches!(app.agent.build, Some((_, board, Action::Build)) if board.id == "nodemcu"));
        app.agent.build = None;
    }

    // Without the tools, a build leads to the setup for this family.
    fixture.forget_tools();
    app.ask_build(&ctx, false);
    if embedded_lab::desktop::check_build("nodemcu").is_ok() {
        let text = dialog_labels(&mut app, &ctx);
        assert!(text.contains("Install for ESP8266"), "{text}");
        app.dialog = None;
        fixture.install_tools();
        app.replace(Project::new("Blink"), false).unwrap();
        app.select_board(named("nodemcu")).unwrap();
        app.ask_build(&ctx, false);
        assert!(matches!(app.dialog, Some(Dialog::Build(..))));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn esp32_live_simulation_menu_shortcut_and_trust_labels() {
    let fixture = Fixture::new();
    fixture.install_tools();
    let mut app = fixture.app();
    app.replace(Project::new("Sketch"), false).unwrap();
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
        app.select_board(named(board)).unwrap();
        let snap = app.project.snapshot_live(app.board(), None).unwrap();
        assert!(snap.live && snap.simulate);
        assert_eq!(snap.requirement, embedded_lab::desktop::Requirement::Esp);
        menu_click(&mut app, &ctx, "Project", "Run");
        let text = dialog_labels(&mut app, &ctx);
        assert!(text.contains(expected), "{board}: {text}");
        dialog_click(&mut app, &ctx, "Cancel");
        assert!(app.dialog.is_none());
    }
    // Plain F5 triggers live mode on a plain ESP32 sketch.
    app.select_board(named("esp32")).unwrap();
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
