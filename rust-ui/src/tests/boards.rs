use super::*;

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
    assert!(initial.contains("28 boards") && initial.contains("Search boards or processors"));
    assert_eq!(initial.lines().filter(|&s| s == "Arduino Nano").count(), 1);
    dialog_click(&mut app, &ctx, "Arduino Nano");
    dialog_click(&mut app, &ctx, "ATmega328P · Old Bootloader");
    assert_eq!(app.board().id, "uno");
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none());
    assert_eq!(app.board().id, "uno");

    dialog_click(&mut app, &ctx, "Arduino Uno");
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("nAno old".into())]);
    let found = dialog_labels(&mut app, &ctx);
    assert!(found.contains("ATmega328P · Old Bootloader") && !found.contains("Arduino Mega"), "{found}");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.board().id, "nano-old");
    assert_eq!(app.sketch_board, app.board());
    dialog_click(&mut app, &ctx, "Nano 328P old");
    assert!(dialog_labels(&mut app, &ctx).contains("Done"));
    dialog_click(&mut app, &ctx, "ATmega168");
    confirm_board(&mut app, &ctx);
    assert_eq!(app.board().id, "nano168");
    assert!(app.dialog.is_none());
}

#[test]
fn board_picker_filters_navigates_and_handles_empty_results() {
    let (_fixture, mut app, ctx) = desktop();
    dialog_click(&mut app, &ctx, "Arduino Uno");
    dialog_labels(&mut app, &ctx);
    let shown: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(_, rect, clip)| clip.contains_rect(*rect))
        .map(|(name, ..)| name)
        .collect();
    for filter in ["All", "Arduino AVR", "ESP32", "ESP8266"] {
        assert!(shown.iter().any(|name| name == filter), "{filter} is cut off: {shown:?}");
    }
    dialog_click(&mut app, &ctx, "ESP32");
    let esp = dialog_labels(&mut app, &ctx);
    assert!(esp.contains("15 boards") && esp.contains("NodeMCU-32S") && !esp.contains("Arduino Mega"), "{esp}");
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.board().id, "esp32s3");
    dialog_click(&mut app, &ctx, "ESP32-S3 Dev Module");
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("unsupported".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("No matching boards"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    confirm_board(&mut app, &ctx);
    assert!(matches!(app.dialog, Some(Dialog::Board(_))));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.board().id, "esp32s3");

    dialog_click(&mut app, &ctx, "ESP32-S3 Dev Module");
    dialog_click(&mut app, &ctx, "ESP8266");
    let esp = dialog_labels(&mut app, &ctx);
    assert!(esp.contains("3 boards") && esp.contains("NodeMCU 1.0") && !esp.contains("NodeMCU-32S"), "{esp}");
    dialog_click(&mut app, &ctx, "LOLIN (WEMOS) D1 mini");
    confirm_board(&mut app, &ctx);
    assert_eq!(app.board().id, "d1-mini");
}

#[test]
fn board_picker_finds_clock_variants_and_reveals_the_current_board() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board(named("lolin32")).unwrap();
    dialog_click(&mut app, &ctx, "WEMOS LOLIN32");
    dialog_labels(&mut app, &ctx);
    let rows = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(name, rect, clip)| name == "WEMOS LOLIN32" && clip.contains_rect(*rect))
        .count();
    // Toolbar, assistant context strip, list, detail pane and footer.
    assert_eq!(rows, 5);
    frame(&mut app, &ctx, vec![Event::Text("pro mini 168 3.3V".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.board().id, "pro168-8");
    app.dialog = Some(Dialog::Board(board_picker::Picker::new(&app)));
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("Mega".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.board().id, "mega2560");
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
    assert_eq!(app.board().id, "uno");
    dialog_click(&mut app, &ctx, "Arduino AVR");
    dialog_click(&mut app, &ctx, "Arduino Mega");
    dialog_click(&mut app, &ctx, "ATmega1280");
    confirm_board(&mut app, &ctx);
    assert!(app.dialog.is_none());
    assert_eq!(app.board().id, "mega1280");
    assert_eq!(app.project.graph.as_ref().unwrap()["parts"]["uno"], "AVR mega1280");
}

#[test]
fn avr_wiring_follows_the_saved_board_and_rejects_incompatible_switches() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board(named("mega2560")).unwrap();
    app.attach().unwrap();
    assert_eq!(app.board().id, "mega2560");
    let graph = app.project.graph.as_mut().unwrap();
    graph["parts"]["sw"] = json!("Switch");
    graph["layout"]["sw"] = json!([300, 100]);
    graph["wires"] = json!([["sw.A", "uno.D69"], ["sw.B", "uno.GND"]]);
    app.select_board(named("mega1280")).unwrap();
    let p = app.project.clone();
    assert!(app.select_board(named("nano")).is_err());
    assert!(app.select_board(named("esp32")).is_err());
    assert_eq!(app.project, p);
    assert_eq!(app.board().id, "mega1280");
    assert_eq!(
        p.snapshot(named("mega1280"), true, Some(69)).unwrap().requirement,
        embedded_lab::desktop::Requirement::Avr
    );
    assert!(p.snapshot(named("mega2560"), true, None).is_err());
    app.book.save(&p, None).unwrap();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.replace(app.book.open(&p.name).unwrap(), true).unwrap();
    assert_eq!(app.board().id, "mega1280");
    assert_eq!(app.canvas.panel()["inputs"]["sw"]["pin"], 69);
    frame(&mut app, &ctx, vec![]);
}

#[test]
fn another_meaning_of_the_pin_numbers_is_pointed_out() {
    let (_fixture, mut app, _) = desktop();
    app.select_board(named("esp32s3")).unwrap();
    app.attach().unwrap();
    for (board, expected) in [
        ("nano-esp32", "On this board 13 is D13."),
        ("xiao-s3", "On this board 13 is GPIO13."),
        ("esp32s3", ""),
        ("uno", ""),
        ("nano-esp32", ""),
    ] {
        app.notice.clear();
        app.select_board(named(board)).unwrap();
        assert!(app.notice.ends_with(expected) && app.notice.is_empty() == expected.is_empty(), "{board}");
    }
}

#[test]
fn esp_wiring_retains_chip_and_gpio_names() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board(named("esp32s3")).unwrap();
    app.attach().unwrap();
    let graph = app.project.graph.as_mut().unwrap();
    graph["parts"]["buzz"] = json!("Buzzer");
    graph["layout"]["buzz"] = json!([350, 100]);
    graph["wires"] = json!([["uno.GPIO48", "buzz.+"], ["uno.GND", "buzz.-"]]);
    app.select_board(named("esp32s3")).unwrap();
    assert!(app.select_board(named("esp32s2")).is_err());
    assert!(app.select_board(named("mega2560")).is_err());
    let p = app.project.clone();
    for probe in [Some(0), None] {
        assert_eq!(
            p.snapshot(named("esp32s3"), true, probe).unwrap().requirement,
            embedded_lab::desktop::Requirement::Esp
        );
    }
    app.book.save(&p, None).unwrap();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.replace(app.book.open(&p.name).unwrap(), true).unwrap();
    assert_eq!(app.board().id, "esp32s3");
    assert_eq!(app.canvas.panel()["outputs"]["buzz"], 48);
    frame(&mut app, &ctx, vec![]);
}

const BIG: &str = "esp32s3:PSRAM=opi,FlashSize=16M,PartitionScheme=app3M_fat9M_16MB";

/// Opens the dropdown of a setting and picks a value.
fn pick(app: &mut App, ctx: &Context, shown: &str, value: &str) {
    dialog_click(app, ctx, shown);
    dialog_click(app, ctx, value);
}

#[test]
fn board_settings_are_staged_applied_and_reset() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    dialog_click(&mut app, &ctx, "Arduino Uno");
    assert!(!dialog_labels(&mut app, &ctx).contains("Flash size"));
    dialog_click(&mut app, &ctx, "ESP32");
    dialog_click(&mut app, &ctx, "ESP32-C3 Dev Module");
    let c3 = dialog_labels(&mut app, &ctx);
    assert!(c3.contains("Flash size") && c3.contains("App space") && !c3.contains("PSRAM"), "{c3}");
    dialog_click(&mut app, &ctx, "NodeMCU-32S");
    assert!(!dialog_labels(&mut app, &ctx).contains("Flash size"));

    dialog_click(&mut app, &ctx, "ESP32-S3 Dev Module");
    let standard = dialog_labels(&mut app, &ctx);
    assert!(["Off", "4 MB", "QIO", "USB-UART chip"].iter().all(|value| standard.contains(value)), "{standard}");
    assert!(!standard.contains("Reset") && !standard.contains("simulator keeps"));
    pick(&mut app, &ctx, "Off", "OPI · module ends in R8, R16");
    assert!(dialog_labels(&mut app, &ctx).contains("GPIO33 to GPIO37"));
    pick(&mut app, &ctx, "4 MB", "16 MB");
    pick(&mut app, &ctx, "1.2 MB ×2 · 1.4 MB files", "3 MB ×2 · 9.9 MB FAT");
    assert!(dialog_labels(&mut app, &ctx).contains("simulator keeps standard settings"));
    assert_eq!(app.board().id, "uno");
    confirm_board(&mut app, &ctx);
    assert!(app.dialog.is_none());
    assert_eq!(app.board(), named(BIG));

    // Enter works again after a click in a dropdown.
    dialog_click(&mut app, &ctx, "ESP32-S3 Dev Module");
    pick(&mut app, &ctx, "QIO", "DIO · if QIO does not start");
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.board(), named(&BIG.replace("16M,", "16M,FlashMode=dio,")));
    app.select_board(named(BIG)).unwrap();

    let outlined = |app: &mut App| {
        let shapes = frame(app, &ctx, vec![]).shapes;
        shapes
            .iter()
            .filter(|s| matches!(&s.shape, Shape::Rect(r) if r.stroke == crate::theme::CHANGED_BORDER))
            .count()
    };
    assert_eq!(outlined(&mut app), 0);

    // Another look keeps them, and less flash takes the layout with it.
    dialog_click(&mut app, &ctx, "ESP32-S3 Dev Module");
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("16 MB") && labels.contains("Done"), "{labels}");
    assert_eq!(outlined(&mut app), 3, "PSRAM, Flash size and App space differ from the standard");
    pick(&mut app, &ctx, "16 MB", "8 MB");
    assert!(dialog_labels(&mut app, &ctx).contains("1.2 MB ×2 · 1.4 MB files"));
    dialog_click(&mut app, &ctx, "Cancel");
    assert_eq!(app.board(), named(BIG));
    dialog_click(&mut app, &ctx, "ESP32-S3 Dev Module");
    dialog_click(&mut app, &ctx, "Reset");
    dialog_click(&mut app, &ctx, "Apply settings");
    assert_eq!(app.board(), named("esp32s3"));
}

#[test]
fn escape_closes_a_dropdown_before_the_board_window() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.select_board(named("esp32")).unwrap();
    dialog_click(&mut app, &ctx, "ESP32 Dev Module");
    dialog_click(&mut app, &ctx, "4 MB");
    assert!(dialog_labels(&mut app, &ctx).contains("8 MB"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_some() && !dialog_labels(&mut app, &ctx).contains("8 MB"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
}

#[test]
fn every_saved_project_brings_its_board_back() {
    let (fixture, mut app, _) = desktop();
    app.select_board(named(BIG)).unwrap();
    assert!(!app.dirty(), "a new sketch has nothing to save yet");
    app.save(Some("Camera")).unwrap();
    let file = fixture.root().join("Camera/siflux.json");
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({"schema":1,"board":BIG}));
    app.select_board(named("esp32s3")).unwrap();
    assert!(app.dirty());
    app.save(None).unwrap();
    assert!(!app.dirty());
    app.select_board(named(BIG)).unwrap();
    app.save(None).unwrap();

    // Another project has another board. New sketches stay with the one in use.
    app.new_project("Sketch");
    assert_eq!((app.board(), app.dirty()), (named(BIG), false));
    app.select_board(named("nano")).unwrap();
    app.save(Some("Small")).unwrap();
    app.replace(app.book.open("Camera").unwrap(), true).unwrap();
    assert_eq!((app.board(), app.dirty()), (named(BIG), false));
    app.replace(app.book.open("Small").unwrap(), true).unwrap();
    assert_eq!(app.board(), named("nano"));

    // Projects without a record open with the board in use, and get one when they are saved.
    app.replace(app.book.open("Camera").unwrap(), true).unwrap();
    fs::remove_file(fixture.root().join("Small/siflux.json")).unwrap();
    app.replace(app.book.open("Small").unwrap(), true).unwrap();
    assert_eq!((app.board(), app.dirty()), (named(BIG), false));
    app.save(None).unwrap();
    assert_eq!(app.book.open("Small").unwrap().board, Some(named(BIG)));

    // Its files change outside while it is open.
    fs::write(fixture.root().join("Small/siflux.json"), r#"{"schema":1,"board":"esp32c3:CDCOnBoot=cdc"}"#)
        .unwrap();
    assert!(app.look_at_disk(false));
    assert_eq!((app.board(), app.dirty()), (named("esp32c3:CDCOnBoot=cdc"), false));
    assert!(app.notice.contains("the board"), "{}", app.notice);
}

#[test]
fn a_board_record_that_makes_no_sense_opens_nothing() {
    let (fixture, mut app, _) = desktop();
    app.save(Some("Odd")).unwrap();
    let file = fixture.root().join("Odd/siflux.json");
    for text in [
        "",
        "{}",
        "[]",
        r#"{"schema":2,"board":"uno"}"#,
        r#"{"schema":1,"board":"toaster"}"#,
        r#"{"schema":1,"board":"esp32s3:PSRAM=lots"}"#,
        r#"{"schema":1,"board":"esp32s3 --build-property x=y"}"#,
        r#"{"schema":1,"board":"uno","run":"x"}"#,
        &format!(r#"{{"schema":1,"board":"{}"}}"#, "x".repeat(5000)),
    ] {
        fs::write(&file, text).unwrap();
        let error = app.book.open("Odd").unwrap_err().to_string();
        assert!(error.starts_with("siflux.json: ") && error.len() < 300, "{error}");
    }
    fs::write(&file, "{\"schema\":1,\r\n\"board\":\"esp32:PSRAM=enabled\"}\r\n").unwrap();
    assert_eq!(app.book.open("Odd").unwrap().board, Some(named("esp32:PSRAM=enabled")));
    fs::remove_file(&file).unwrap();
    symlink("/etc/hostname", &file).unwrap();
    assert!(app.book.open("Odd").is_err());
}

#[test]
fn settings_of_a_wired_board_stay_with_that_board() {
    let (_fixture, mut app, _) = desktop();
    app.select_board(named(BIG)).unwrap();
    app.attach().unwrap();
    assert_eq!(app.board(), named(BIG));
    app.save(Some("Wired")).unwrap();
    let graph = app.project.graph.clone();
    app.select_board(named("esp32s3:PSRAM=opi")).unwrap();
    assert_eq!((app.board(), &app.project.graph), (named("esp32s3:PSRAM=opi"), &graph));
    assert!(app.dirty());
    // An assistant or another program puts another board into the circuit.
    let mut other = app.project.clone();
    other.graph.as_mut().unwrap()["parts"]["uno"] = json!("ESP esp32c3");
    assert_eq!(other.target(), Some(named("esp32c3")));
    app.replace(app.book.open("Wired").unwrap(), true).unwrap();
    assert_eq!(app.board(), named(BIG));
}

#[test]
fn wiring_and_the_first_save_keep_the_settings_from_before() {
    let (fixture, mut app, _) = desktop();
    app.select_board(named(BIG)).unwrap();
    app.save_preferences().unwrap();
    drop(app);
    // A new sketch after the start has the board of the last time.
    let mut app = fixture.app();
    assert_eq!((app.board(), app.dirty()), (named(BIG), false));
    app.attach().unwrap();
    assert_eq!(app.board(), named(BIG));
    drop(app);

    // So has a folder that does not say its board.
    let mut app = fixture.app();
    app.save(Some("Old")).unwrap();
    let file = fixture.root().join("Old/siflux.json");
    fs::remove_file(&file).unwrap();
    app.replace(app.book.open("Old").unwrap(), true).unwrap();
    app.attach().unwrap();
    assert_eq!(app.board(), named(BIG));
    app.replace(app.book.open("Old").unwrap(), true).unwrap();
    // Saving writes it down, which is no change for anyone who works on the project.
    let before = app.project.clone();
    app.save(None).unwrap();
    assert!(app.project == before && file.is_file());

    // Without the file, the project keeps what it had. A new file counts.
    fs::remove_file(&file).unwrap();
    assert!(app.look_at_disk(false));
    assert_eq!((app.board(), app.dirty()), (named(BIG), false));
    app.select_board(named("esp32c6")).unwrap();
    assert!(app.dirty());
    app.save(None).unwrap();
    assert_eq!(app.book.open("Old").unwrap().board, Some(named("esp32c6")));
    fs::remove_file(&file).unwrap();
    app.replace(app.book.open("Old").unwrap(), true).unwrap();
    fs::write(&file, r#"{"schema":1,"board":"nano"}"#).unwrap();
    assert!(app.look_at_disk(false));
    assert_eq!((app.board(), app.dirty()), (named("nano"), false));
}

#[test]
fn a_draft_of_a_folder_without_a_board_continues() {
    let (fixture, mut app, _) = desktop();
    app.save(Some("Old")).unwrap();
    fs::remove_file(fixture.root().join("Old/siflux.json")).unwrap();
    app.replace(app.book.open("Old").unwrap(), true).unwrap();
    app.project.files.insert("Old.ino".into(), "// mine".into());
    app.book.recoverable(Some(&app.project)).unwrap();
    app.save_session().unwrap();
    drop(app);
    let app = fixture.app();
    assert!(app.saved && app.dirty());
    assert_eq!((app.project.name.as_str(), app.project.files["Old.ino"].as_str()), ("Old", "// mine"));
}

#[test]
fn another_board_does_not_stop_an_undo() {
    let (_fixture, mut app, _) = desktop();
    let before = app.project.clone();
    let mut after = before.clone();
    after.files.insert("new.h".into(), "//".into());
    app.install(after.clone()).unwrap();
    app.undo_review = Some((before.clone(), after));
    app.select_board(named(BIG)).unwrap();
    assert!(app.can_undo_edit());
    app.undo_edit();
    assert!(app.project.same_work(&before) && !app.can_undo_edit());
    assert_eq!(app.board(), named(BIG));
    app.undo_review = Some((before.clone(), Project::new("RGB")));
    assert!(!app.can_undo_edit());
}

#[test]
fn settings_need_a_new_build_but_no_new_trust() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board(named("esp32s3")).unwrap();
    app.book.trust(&app.project, app.board()).unwrap();
    app.monitor.pretend_result(&app.project, app.board(), json!({"compiler_output":""}));
    assert!(app.trusts() && !app.stale());
    app.select_board(named(BIG)).unwrap();
    assert!(app.trusts() && app.stale());
    let request: Value =
        serde_json::from_slice(&app.project.snapshot(app.board(), false, None).unwrap().bytes).unwrap();
    assert_eq!(request["board"], BIG);
    // The approval names what is built, and says that a run leaves the settings out.
    for (simulate, note) in [(false, "Flash size 16 MB"), (true, "simulator keeps the standard")] {
        let snapshot = app.project.snapshot(app.board(), simulate, None).unwrap();
        app.dialog = Some(Dialog::Build(snapshot, None));
        let labels = dialog_labels(&mut app, &ctx);
        assert!(labels.contains(note), "{labels}");
        app.dialog = None;
    }
    app.select_board(named("esp32c3")).unwrap();
    assert!(!app.trusts());
}
