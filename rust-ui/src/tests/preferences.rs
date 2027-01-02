use super::*;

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
    let check_sizes = |layout: &crate::shell::LayoutPrefs| {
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
    app.agent.choose_model(2);
    app.agent.effort = Some("high");
    (app.agent.auto.on, app.agent.auto.limit) = (false, Some(9));
    app.on_board = true;
    app.selected_port = Some(embedded_lab::desktop::ports::Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    });
    app.agent.messages.push(("You".into(), "private text".into()));
    let board = named("esp32s3:PSRAM=opi,FlashSize=16M");
    app.sketch_board = board;
    frame(&mut app, &ctx, vec![]);
    eframe::App::on_exit(&mut app, None);
    drop(app);
    let path = fixture.root().join(".rust-preferences.json");
    assert_private(&path);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("private text") && !saved.contains("ttyUSB0"), "{saved}");
    let mut app = fixture.app();
    check_sizes(&app.panes.layout);
    assert!(!app.panes.layout.left && !app.panes.layout.right && !app.monitor.show);
    assert!(app.panes.layout.collapsed);
    assert_eq!((app.panes.section, app.monitor.tab, app.monitor.baud), (1, 2, 115200));
    assert_eq!((app.agent.model, app.agent.effort), (2, Some("high")));
    assert!(!app.agent.auto.on && app.agent.auto.limit == Some(9) && app.agent.messages.is_empty());
    // The board destination is remembered; the port is picked again each session.
    assert!(app.on_board && app.selected_port.is_none());
    assert_eq!(app.board(), board);
    app.replace(Project::new("Circuit"), false).unwrap();
    assert_eq!(app.board().id, "uno");
    app.replace(Project::new("Sketch"), false).unwrap();
    assert_eq!(app.board(), board);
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
    // As version 0.1 wrote it, and too many tries.
    data["turbo"] = json!(false);
    data.as_object_mut().unwrap().remove("auto");
    data["tries"] = json!(1000);
    assert_eq!(data["provider"], "codex");
    data["provider"] = json!("unknown");
    fs::write(&path, data.to_string()).unwrap();
    let app = fixture.app();
    assert_eq!(app.agent.provider, crate::assistant::provider::Provider::Codex);
    assert_eq!(app.panes.layout.window, [840., 8192.]);
    assert_eq!((app.agent.model, app.agent.effort), (0, None));
    assert_eq!(app.board().id, "uno");
    assert!(app.agent.chat_only && app.agent.auto.on && app.agent.auto.limit == Some(20));
    drop(app);
    for invalid in ["{".to_owned(), format!("{data}{}", " ".repeat(4096))] {
        fs::write(&path, invalid).unwrap();
        let app = fixture.app();
        assert!(app.notice.contains("Preferences unavailable"));
        assert!(app.ai_disabled);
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
fn failed_preference_save_does_not_enable_ai() {
    let (fixture, mut app, ctx) = desktop();
    app.save_choices(Choices { ai: false, ..app.choices() }).unwrap();
    fs::create_dir(fixture.root().join(".rust-preferences.tmp")).unwrap();
    assert!(app.save_choices(Choices { ai: true, dev: true, confirm_hardware: true, ..app.choices() }).is_err());
    assert!(app.ai_disabled && !app.dev && !app.confirm_hardware);
    assert!(app.send_agent("hello", ctx).is_err());
}

#[test]
fn preferences_count_at_once_and_only_show_their_own_errors() {
    let (fixture, mut app, ctx) = desktop();
    app.notice = "Builds need the Arduino compiler.".into();
    app.dialog = Some(Dialog::Preferences(Default::default()));
    let shown = |app: &mut App, section: &str| {
        dialog_click(app, &ctx, section);
        dialog_labels(app, &ctx)
    };
    let before = dialog_labels(&mut app, &ctx).matches("Builds need").count();
    app.dialog = None;
    assert_eq!(dialog_labels(&mut app, &ctx).matches("Builds need").count(), before);
    app.dialog = Some(Dialog::Preferences(Default::default()));
    assert!(shown(&mut app, "Assistant").contains("No limit"));
    assert!(shown(&mut app, "Editor").contains("Tab width"));
    for (section, name) in [
        ("Editor", "Find errors while typing"),
        ("Assistant", "Save chats"),
        ("Assistant", "Build and simulate by itself"),
        ("Boards", "Ask before upload and serial"),
        ("Developer", "Dev menu"),
    ] {
        let before = app.choices();
        shown(&mut app, section);
        dialog_click(&mut app, &ctx, name);
        assert_ne!(app.choices(), before, "{name}");
    }
    let chosen = app.choices();
    assert!(!chosen.helper && !chosen.save_chats && !chosen.auto && chosen.confirm_hardware && chosen.dev);

    // What cannot be saved goes back and says so here.
    let blocked = fixture.root().join(".rust-preferences.tmp");
    fs::create_dir(&blocked).unwrap();
    dialog_click(&mut app, &ctx, "Dev menu");
    assert!(app.choices() == chosen && dialog_labels(&mut app, &ctx).contains("Could not save this."));
    fs::remove_dir(&blocked).unwrap();

    // The shortcuts lead back here, to the same section.
    shown(&mut app, "Editor");
    dialog_click(&mut app, &ctx, "Change…");
    assert!(matches!(app.dialog, Some(Dialog::Shortcuts(_))));
    close_window(&mut app, &ctx);
    assert!(dialog_labels(&mut app, &ctx).contains("Tab width"));
    app.editor.tab_width = 4;
    close_window(&mut app, &ctx);
    assert!(app.dialog.is_none());
    drop(app);
    let app = fixture.app();
    assert!(app.choices() == chosen && app.editor.tab_width == 4);
}

#[test]
fn update_preferences_persist_and_skip_hides_status_banner() {
    let (fixture, mut app, ctx) = desktop();
    assert!(app.updater.auto_check);
    assert_eq!(app.updater.channel, crate::update::Channel::Stable);

    let sample = crate::update::ReleaseInfo {
        tag: "v0.2.0".into(),
        body: "Notes".into(),
        html_url: "https://github.com/Sanekek/SiFlux/releases/tag/v0.2.0".into(),
        prerelease: false,
        commit: Some("1234567".into()),
        asset_name: None,
        asset_url: None,
        checksums_url: None,
    };
    app.updater.state = crate::update::State::Available(sample);
    assert_eq!(app.updater.banner_label().as_deref(), Some("Update available: v0.2.0"));

    // Turning off auto-check and switching to Dev in Preferences persists.
    app.dialog = Some(Dialog::Preferences(Default::default()));
    dialog_click(&mut app, &ctx, "Updates");
    dialog_click(&mut app, &ctx, "Check for updates automatically");
    dialog_click(&mut app, &ctx, "Dev");
    assert!(!app.updater.auto_check);
    assert_eq!(app.updater.channel, crate::update::Channel::Dev);

    // Skipping the version hides it from the bottom status bar and persists.
    app.updater.skipped_tag = Some("v0.2.0".into());
    assert!(app.updater.banner_label().is_none());
    app.save_preferences().unwrap();
    drop(app);

    let restored = fixture.app();
    assert!(!restored.updater.auto_check);
    assert_eq!(restored.updater.channel, crate::update::Channel::Dev);
    assert_eq!(restored.updater.skipped_tag.as_deref(), Some("v0.2.0"));
}

#[test]
fn older_preferences_without_update_channel_keep_dev_build_channel() {
    let fixture = Fixture::new();
    let app = fixture.app();
    app.save_preferences().unwrap();
    drop(app);

    let path = fixture.root().join(".rust-preferences.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    data.as_object_mut().unwrap().remove("update_channel");
    fs::write(&path, data.to_string()).unwrap();

    // Simulate a Dev build restoring an older preferences file that predates `update_channel`.
    let mut app = fixture.app();
    app.updater.channel = crate::update::Channel::Dev;
    app.restore_preferences().unwrap();
    assert_eq!(app.updater.channel, crate::update::Channel::Dev);
}

#[test]
fn ready_to_restart_survives_reopen_and_preferences_saves_edits_on_transition() {
    let (fixture, mut app, ctx) = desktop();
    let sample = crate::update::ReleaseInfo {
        tag: "v0.2.0".into(),
        body: "Notes".into(),
        html_url: "https://github.com/Sanekek/SiFlux/releases/tag/v0.2.0".into(),
        prerelease: false,
        commit: Some("1234567".into()),
        asset_name: None,
        asset_url: None,
        checksums_url: None,
    };
    app.updater.state = crate::update::State::ReadyToRestart(sample.clone());

    // Reopening via Tools -> Check for Updates… must not overwrite ReadyToRestart.
    app.open_updates(&ctx, true);
    assert_eq!(app.updater.state, crate::update::State::ReadyToRestart(sample.clone()));

    // In Preferences -> Updates, channel switching is disabled while ReadyToRestart, and
    // transitioning to the Updates dialog persists unsaved editor slider changes.
    app.dialog = Some(Dialog::Preferences(Default::default()));
    app.editor.tab_width = 4;
    dialog_click(&mut app, &ctx, "Updates");
    dialog_click(&mut app, &ctx, "Dev");
    assert_eq!(app.updater.channel, crate::update::Channel::Stable);
    dialog_click(&mut app, &ctx, "Restart…");
    assert!(matches!(app.dialog, Some(Dialog::Update)));
    assert_eq!(app.updater.state, crate::update::State::ReadyToRestart(sample));
    drop(app);

    let restored = fixture.app();
    assert_eq!(restored.editor.tab_width, 4);
}

#[test]
fn update_dialog_keeps_height_while_checking() {
    let (_fixture, mut app, ctx) = desktop();
    app.dialog = Some(Dialog::Update);

    let modal_height = |app: &mut App, state: crate::update::State| -> f32 {
        app.updater.state = state;
        let out = frame(app, &ctx, vec![]);
        let _ = frame(app, &ctx, vec![]);
        let out2 = frame(app, &ctx, vec![]);
        let _ = out;
        ctx.memory(|m| m.area_rect(Id::new("confirm"))).map(|r| r.height()).unwrap_or_else(|| {
            out2.shapes.iter().map(|s| s.shape.visual_bounding_rect().height()).fold(0., f32::max)
        })
    };

    let idle_h = modal_height(&mut app, crate::update::State::Idle);
    let checking_h = modal_height(&mut app, crate::update::State::Checking { manual: true });
    let up_to_date_h = modal_height(&mut app, crate::update::State::UpToDate);
    assert!(idle_h > 0., "expected modal height > 0");
    assert!(
        (checking_h - idle_h).abs() < 0.5 && (checking_h - up_to_date_h).abs() < 0.5,
        "modal height jumped while checking: idle={idle_h}, checking={checking_h}, up_to_date={up_to_date_h}"
    );
}
