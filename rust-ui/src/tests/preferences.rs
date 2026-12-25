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
    app.monitor.zoom = true;
    app.agent.choose_model(2);
    app.agent.effort = Some("high");
    app.agent.turbo = true;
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
    let app = fixture.app();
    check_sizes(&app.panes.layout);
    assert!(!app.panes.layout.left && !app.panes.layout.right && !app.monitor.show);
    assert!(app.panes.layout.collapsed && app.monitor.zoom);
    assert_eq!((app.panes.section, app.monitor.tab, app.monitor.baud), (1, 2, 115200));
    assert_eq!((app.agent.model, app.agent.effort), (2, Some("high")));
    assert!(app.agent.turbo && app.agent.messages.is_empty());
    drop(app);
    // Files written before provider selection keep loading with Codex.
    let mut old: Value = serde_json::from_str(&saved).unwrap();
    old.as_object_mut().unwrap().remove("provider");
    fs::write(&path, old.to_string()).unwrap();
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, crate::assistant::provider::Provider::Codex);
    assert_eq!((app.agent.model, app.agent.effort), (2, Some("high")));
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
    data["turbo"] = json!(true);
    assert_eq!(data["provider"], "codex");
    data["provider"] = json!("unknown");
    fs::write(&path, data.to_string()).unwrap();
    let app = fixture.app();
    assert_eq!(app.agent.provider, crate::assistant::provider::Provider::Codex);
    assert_eq!(app.panes.layout.window, [840., 8192.]);
    assert_eq!((app.agent.model, app.agent.effort), (0, None));
    assert_eq!(app.board().id, "uno");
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
    assert!(!app.canvas.highlight);
    app.dev = true;
    app.canvas.highlight = true;
    (app.editor.font_size, app.editor.tab_width) = (18., 4);
    app.save_preferences().unwrap();
    drop(app);
    let app = fixture.app();
    assert!(app.dev && app.canvas.highlight);
    assert_eq!((app.editor.font_size, app.editor.tab_width), (18., 4));
    let path = fixture.root().join(".rust-preferences.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    data.as_object_mut().unwrap().remove("dev");
    data.as_object_mut().unwrap().remove("ai_disabled");
    data.as_object_mut().unwrap().remove("highlight");
    data["code"] = json!({"font_size": 900, "tab_width": 0});
    fs::write(&path, data.to_string()).unwrap();
    drop(app);
    let app = fixture.app();
    assert!(!app.dev && !app.canvas.highlight);
    assert_eq!((app.editor.font_size, app.editor.tab_width), (28., 1), "odd values are kept in bounds");
    assert!(!app.notice.contains("Preferences unavailable"));
    assert!(!app.ai_disabled);
}

#[test]
fn failed_preference_save_does_not_enable_ai() {
    let (fixture, mut app, ctx) = desktop();
    app.apply_preferences(false, true, true, false).unwrap();
    fs::create_dir(fixture.root().join(".rust-preferences.tmp")).unwrap();
    assert!(app.apply_preferences(true, false, true, true).is_err());
    assert!(app.ai_disabled && !app.dev && !app.confirm_hardware);
    assert!(app.send_agent("hello", ctx).is_err());
}
