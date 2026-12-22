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
