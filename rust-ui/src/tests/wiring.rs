use super::*;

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
    let wired = app.project.clone();
    tool_click(&mut app, &ctx, "Undo");
    assert!(app.draft_due.is_some());
    app.draft_due = Some(Instant::now());
    frame(&mut app, &ctx, vec![]);
    assert!(app.book.draft().unwrap().is_none());
    assert_eq!(app.project.graph.as_ref().unwrap()["wires"], json!([]));
    let empty = app.project.clone();
    tool_click(&mut app, &ctx, "Redo");
    assert_eq!(app.project, wired);
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    for (pressed, modifiers, expected) in [
        (Key::Z, Modifiers::CTRL, &empty),
        (Key::Z, ctrl_shift, &wired),
        (Key::Z, ctrl_shift, &wired),
        (Key::Z, Modifiers::CTRL, &empty),
        (Key::Y, Modifiers::CTRL, &wired),
    ] {
        frame(&mut app, &ctx, vec![key(pressed, modifiers)]);
        assert_eq!(&app.project, expected, "{pressed:?} {modifiers:?}");
    }
}

#[test]
fn circuit_tools_are_icons_with_hints_and_fit_beside_the_code() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| {
        s.interaction.tooltip_delay = 0.;
        s.interaction.show_tooltips_only_when_still = false;
    });
    app.replace(Project::new("RGB"), false).unwrap();
    let shown = dialog_labels(&mut app, &ctx);
    for name in ["Undo", "Redo", "Rotate", "Reset view", "Free placement", "Highlight connections", "Clear wires"]
    {
        assert!(!shown.lines().any(|line| line == name), "{name} in {shown}");
    }
    let tool = |name: &str| ctx.read_response(Id::new(("circuit-tool", name))).unwrap();
    for (name, hint, enabled) in [
        ("Undo", "Undo · Ctrl+Z", false),
        ("Redo", "Redo · Ctrl+Shift+Z", false),
        ("Highlight connections", "Highlight connections", true),
        ("Free placement", "Free placement", true),
        ("Reset view", "Reset view", true),
    ] {
        assert_eq!(tool(name).enabled(), enabled, "{name}");
        frame(&mut app, &ctx, vec![Event::PointerMoved(tool(name).rect.center())]);
        for _ in 0..10 {
            frame(&mut app, &ctx, vec![]);
        }
        let shown = labels(frame(&mut app, &ctx, vec![]));
        assert!(shown.contains(hint), "{hint} missing from {shown}");
    }
    assert!(!app.canvas.free);
    tool_click(&mut app, &ctx, "Free placement");
    assert!(app.canvas.free);
    assert!(!app.canvas.highlight);
    tool_click(&mut app, &ctx, "Highlight connections");
    assert!(app.canvas.highlight);
    app.replace(Project::new("Circuit"), false).unwrap();
    assert!(app.canvas.highlight, "another project keeps the mode");
    app.replace(Project::new("RGB"), false).unwrap();

    // The least width of the wiring, with every icon.
    let mut canvas = crate::canvas::Canvas::load(app.project.graph.as_ref().unwrap()).unwrap();
    canvas.diff_available = true;
    let mut graph = app.project.graph.clone().unwrap();
    let narrow = Context::default();
    theme::setup(&narrow);
    let area = Rect::from_min_size(Pos2::ZERO, vec2(270., 400.));
    for _ in 0..2 {
        let input = RawInput { screen_rect: Some(area), ..Default::default() };
        let _ = narrow.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                canvas.draw(ui, &mut graph, Default::default(), false, &mut Default::default());
            });
        });
    }
    let mut right = 0.;
    for name in ["Undo", "Redo", "Last circuit diff", "Highlight connections", "Free placement", "Reset view"] {
        let rect = narrow.read_response(Id::new(("circuit-tool", name))).unwrap().rect;
        assert!(rect.left() >= right && area.contains_rect(rect), "{name} at {rect}");
        right = rect.right();
    }

    // The highlight toggle is also present during a live run.
    let live = Context::default();
    theme::setup(&live);
    let sample = embedded_lab::desktop::Sample { ready: true, ..Default::default() };
    for _ in 0..2 {
        let input = RawInput { screen_rect: Some(area), ..Default::default() };
        let _ = live.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                canvas.draw(ui, &mut graph, sample, true, &mut Default::default());
            });
        });
    }
    let mut right = 0.;
    for name in ["Pause", "Restart", "Highlight connections", "Reset view"] {
        let rect = live.read_response(Id::new(("circuit-tool", name))).unwrap().rect;
        assert!(rect.left() >= right && area.contains_rect(rect), "{name} at {rect}");
        right = rect.right();
    }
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
    let tint = Color32::from_rgb(0x91, 0xa1, 0xc2);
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

#[test]
fn circuit_review_matches_switch_fixture_and_keeps_edits_pending() {
    let (_fixture, mut app, ctx) = desktop();
    let mut base = Project::new("Circuit");
    let mut graph: Value = serde_json::from_str(include_str!("../../../fixtures/button.json")).unwrap();
    graph["version"] = json!(2);
    base.graph = Some(graph);
    app.replace(base, true).unwrap();
    let base = app.project.clone();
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
    assert!(app.agent.build.is_some());
    assert!(app.agent.pending.is_none() && app.dirty() && !app.monitor.busy());
    assert_eq!(app.project.files[&base.main()], "// proposed\n");
    assert_eq!(app.project.graph.as_ref().unwrap()["properties"]["r1"]["ohms"], 470);
    assert_eq!(app.undo_review.unwrap().0, base);
}

#[test]
fn a_review_shows_what_the_change_does_to_the_circuit() {
    let (_fixture, mut app, ctx) = desktop();
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","l":"LED"},
        "layout":{"uno":[61,37],"r":[400,100],"l":[600,100]},"properties":{"r":{"ohms":330}},
        "wires":[["l.A","r.2"],["l.K","uno.GND"],["r.1","uno.D13"]]}));
    app.replace(project, false).unwrap();
    let mut reply = answer();
    let mut review = |app: &mut App, ohms: &str| {
        reply["parts"] = json!([{"id":"r","kind":"Resistor","x":400,"y":100,"rotation":0,"value":ohms}]);
        app.receive_agent(&reply.to_string()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let shown = labels(frame(app, &ctx, vec![]));
            if !shown.contains("Calculating…") {
                return shown;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let worse = review(&mut app, "47");
    for text in ["New: l gets", "The limit is 30 mA", "every state tried", " mA → ", "new problem"] {
        assert!(worse.contains(text), "{text} missing from {worse}");
    }
    app.decide_wiring(true);
    let better = review(&mut app, "330");
    assert!(better.contains("Solved: l gets") && better.contains("No problems found"), "{better}");
    assert!(!better.contains("new problem") && better.contains("Wiring edit"), "{better}");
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
    app.replace(Project::new("Circuit"), true).unwrap();
    let base = app.project.clone();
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
    tool_click(&mut app, &ctx, "Last circuit diff");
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
fn compact_board_pin_menu_and_undo() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Circuit"), false).unwrap();
    app.select_board(named("mega2560")).unwrap();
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
    app.select_board(named("mega2560")).unwrap();
    frame(&mut app, &ctx, vec![]);
    let at = app.canvas.test_pins["uno.5V"] + vec2(150., 10.);
    right_click(&mut app, &ctx, at);
    dialog_click(&mut app, &ctx, "Add pin…");
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("D5".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::SHIFT)]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.canvas.asks());
    frame(&mut app, &ctx, vec![Event::Text("D5".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.canvas.asks());
    assert!(!app.canvas.test_pins.contains_key("uno.D50"));
    frame(&mut app, &ctx, vec![Event::Text("3".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(!app.canvas.asks());
    app.select_board(named("mega1280")).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert!(app.canvas.test_pins.contains_key("uno.D53"));
    assert!(app.canvas.test_pins.contains_key("uno.D5"));
    app.select_board(named("uno")).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.canvas.test_pins.len(), 3);
}

#[test]
fn esp8266_pins_have_the_names_that_are_printed_on_the_board() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|style| {
        style.interaction.tooltip_delay = 0.;
        style.interaction.show_tooltips_only_when_still = false;
    });
    app.select_board(named("d1-mini")).unwrap();
    app.new_project("Circuit");
    frame(&mut app, &ctx, vec![]);
    let at = app.canvas.test_pins["uno.3V3"] + vec2(150., 10.);
    let open = |app: &mut App| {
        right_click(app, &ctx, at);
        dialog_click(app, &ctx, "Add pin…");
        frame(app, &ctx, vec![]);
        labels(frame(app, &ctx, vec![]))
    };
    let list = open(&mut app);
    for text in ["D0", "GPIO16 · No interrupts and no pull-up", "D3", "GPIO0 · Must be HIGH during start-up"] {
        assert!(list.lines().any(|line| line == text), "no {text} in {list}");
    }
    let find = |app: &mut App, text: &str| {
        frame(app, &ctx, vec![key(Key::A, Modifiers::CTRL | Modifiers::COMMAND)]);
        frame(app, &ctx, vec![Event::Text(text.into())]);
        labels(frame(app, &ctx, vec![]))
    };
    // Both names find it, and the flash memory keeps its pins.
    for text in ["d1", "gpio5"] {
        assert!(find(&mut app, text).contains("GPIO5 · Digital I/O"), "{text}");
    }
    assert!(find(&mut app, "gpio6").contains("The flash memory of this board needs GPIO6."));
    // The exact name wins, although GPIO16 also begins with GPIO1 and comes first in the list.
    for (text, pin) in [("gpio1", "uno.GPIO1"), ("d1", "uno.GPIO5")] {
        find(&mut app, text);
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![]);
        assert!(app.canvas.test_pins.contains_key(pin), "{text}");
        open(&mut app);
    }
    assert!(!app.canvas.test_pins.contains_key("uno.GPIO16"));
    assert!(find(&mut app, "d1").contains("D1 is already on the board."));
    find(&mut app, "a0");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    // The board has both names, and so does everything that speaks of the pin.
    let drawn = labels(frame(&mut app, &ctx, vec![]));
    assert!(drawn.contains("D1GPIO5"), "{drawn}");
    let hover = |app: &mut App, pin: &str| {
        let at = app.canvas.test_pins[pin];
        frame(app, &ctx, vec![Event::PointerMoved(at)]);
        for _ in 0..6 {
            frame(app, &ctx, vec![]);
        }
        labels(frame(app, &ctx, vec![]))
    };
    let tip = hover(&mut app, "uno.GPIO5");
    assert!(tip.contains("D1 · GPIO5") && tip.contains("Digital input/output") && !tip.contains("ADC"), "{tip}");
    let tip = hover(&mut app, "uno.A0");
    assert!(tip.contains("Analog input only") && tip.contains("0 to 3.2 V"), "{tip}");
    let at = app.canvas.test_pins["uno.GPIO5"];
    click(&mut app, &ctx, at);
    let hint = labels(frame(&mut app, &ctx, vec![Event::PointerGone]));
    assert!(hint.contains("From uno.D1 (GPIO5)"), "{hint}");
}

#[test]
fn a_searches_the_parts_only_while_they_are_open() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("RGB"), false).unwrap();
    app.wiring = true;
    let search = Id::new("part-search");
    for (open, section, found) in [(false, 0, false), (true, 2, false), (true, 0, true)] {
        app.panes.layout.left = open;
        app.panes.section = section;
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![key(Key::A, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![]);
        assert_eq!((app.panes.layout.left, app.panes.section), (open, section), "nothing opens or changes");
        assert_eq!(ctx.memory(|m| m.has_focus(search)), found);
    }
}

#[test]
fn a_supply_is_a_symbol_with_a_menu_and_takes_no_wire() {
    let (_fixture, mut app, ctx) = desktop();
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","a":"LED","b":"LED"},
        "layout":{"uno":[0,0],"a":[300,0],"b":[300,160]},"wires":[["a.K","b.K"],["b.K","uno.GND"]]}));
    app.replace(project, false).unwrap();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let wires = |app: &App| app.project.graph.as_ref().unwrap()["wires"].clone();
    let pin = |app: &App, name: &str| app.canvas.test_pins[name];
    // Beside the pin is its symbol. Only this LED leaves GND, though the other one was wired through it.
    let scale = (pin(&app, "b.K").y - pin(&app, "a.K").y) / 160.;
    let symbol = pin(&app, "b.K") + vec2(12., 14.) * scale;
    let menu = right_click(&mut app, &ctx, symbol);
    assert!(menu.contains("Disconnect from GND") && !menu.contains("Remove wires"), "{menu}");
    dialog_click(&mut app, &ctx, "Disconnect from GND");
    assert_eq!(wires(&app), json!([["a.K", "uno.GND"]]));
    // A click on both pins brings it back.
    frame(&mut app, &ctx, vec![]);
    for name in ["b.K", "uno.GND"] {
        let at = pin(&app, name);
        click(&mut app, &ctx, at);
    }
    assert_eq!(wires(&app), json!([["a.K", "uno.GND"], ["b.K", "uno.GND"]]));
    frame(&mut app, &ctx, vec![]);
    let at = pin(&app, "uno.GND");
    assert!(right_click(&mut app, &ctx, at).contains("Disconnect all from GND"));
    dialog_click(&mut app, &ctx, "Disconnect all from GND");
    assert_eq!(wires(&app), json!([]));
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(wires(&app).as_array().unwrap().len(), 2);
}

#[test]
fn a_part_dropped_on_the_board_lands_beside_it_and_the_menu_tidies_up() {
    let (_fixture, mut app, ctx) = desktop();
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED"},
        "layout":{"uno":[0,0],"R1":[400,300],"LED1":[-300,-100]},
        "wires":[["uno.D9","R1.1"],["R1.2","LED1.A"],["LED1.K","uno.GND"]]}));
    app.replace(project, false).unwrap();
    app.wiring = true;
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    // The first edit also sorts the wires.
    let places = |app: &App| app.project.graph.as_ref().unwrap()["layout"].clone();
    let before = places(&app);
    let middle = |app: &App, a: &str, b: &str| app.canvas.test_pins[a].lerp(app.canvas.test_pins[b], 0.5);
    let button = |pos: Pos2, pressed: bool| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let (from, board) = (middle(&app, "R1.1", "R1.2"), middle(&app, "uno.5V", "uno.D9"));
    frame(&mut app, &ctx, vec![Event::PointerMoved(from), button(from, true)]);
    for step in 1..=4 {
        frame(&mut app, &ctx, vec![Event::PointerMoved(from.lerp(board, step as f32 / 4.))]);
    }
    // It already stands where it lands. The copy at the pointer has no name.
    let held = frame(&mut app, &ctx, vec![Event::PointerMoved(board)]);
    let names = crate::tests::text_shapes(held).filter(|(text, ..)| text.starts_with("R1 "));
    assert_eq!(names.count(), 1);
    assert_eq!(places(&app), before);
    frame(&mut app, &ctx, vec![button(board, false)]);
    frame(&mut app, &ctx, vec![]);
    let landed = middle(&app, "R1.1", "R1.2");
    assert_ne!(places(&app), before);
    assert!(landed.distance(board) > 60., "{landed} beside {board}");

    let dropped = places(&app);
    dialog_click(&mut app, &ctx, "Edit");
    dialog_click(&mut app, &ctx, "Tidy up circuit");
    let end = Instant::now() + Duration::from_secs(20);
    while places(&app) == dropped && Instant::now() < end {
        frame(&mut app, &ctx, vec![]);
    }
    frame(&mut app, &ctx, vec![]);
    let y = |pin: &str| app.canvas.test_pins[pin].y;
    assert_eq!(y("R1.2"), y("LED1.A"));
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(places(&app), dropped);
    frame(&mut app, &ctx, vec![]);
    assert!(app.canvas.whole(), "all parts stay in sight");
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(places(&app), before);
}

fn benchmark_graph(branches: usize) -> Value {
    let mut parts = serde_json::Map::new();
    let mut layout = serde_json::Map::new();
    let mut wires = vec![];
    parts.insert("uno".into(), json!("Uno Rev3"));
    layout.insert("uno".into(), json!([0, 0]));
    let pins = ["D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10", "D11", "D12", "A0", "A1"];
    for i in 0..branches {
        let col = (i % 8) as i32;
        let row = (i / 8) as i32;
        let (x, y) = (260 + col * 140, -240 + row * 180);
        let (r, led) = (format!("R{}", i + 1), format!("L{}", i + 1));
        parts.insert(r.clone(), json!("Resistor"));
        parts.insert(led.clone(), json!("LED"));
        layout.insert(r.clone(), json!([x, y]));
        layout.insert(led.clone(), json!([x, y - 80]));
        let pin = format!("uno.{}", pins[i % pins.len()]);
        wires.push(json!([pin, format!("{r}.1")]));
        wires.push(json!([format!("{r}.2"), format!("{led}.A")]));
        wires.push(json!([format!("{led}.K"), "uno.GND"]));
    }
    json!({"version": 2, "parts": parts, "layout": layout, "wires": wires})
}

/// Full wiring frame cost (layout + tessellation + vertex count) at 1920x1080.
#[test]
#[ignore = "benchmark: release mode"]
fn wiring_render_benchmark() {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1920., 1080.));
    let run_bench = |label: &str, branches: usize| {
        let (_fixture, mut app, ctx) = desktop();
        let mut project = Project::new("Circuit");
        project.graph = Some(benchmark_graph(branches));
        app.replace(project, false).unwrap();
        app.wiring = true;
        app.panes.layout.left = true;
        app.panes.section = 0; // Parts sidebar open
        app.panes.layout.right = false;
        app.monitor.show = false;
        app.canvas.highlight = true;

        let step = |app: &mut App, time: f64, events: Vec<Event>| {
            let t0 = Instant::now();
            let out = ctx.run(
                RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() },
                |ctx| app.layout(ctx),
            );
            let t1 = Instant::now();
            let shapes = out.shapes.len();
            let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
            let t2 = Instant::now();
            let verts: usize = prims
                .iter()
                .map(|p| match &p.primitive {
                    epaint::Primitive::Mesh(m) => m.vertices.len(),
                    _ => 0,
                })
                .sum();
            ((t1 - t0).as_secs_f64() * 1000., (t2 - t1).as_secs_f64() * 1000., shapes, verts)
        };

        // Finish initial routing and warm up fonts.
        let mut t = 0.0;
        while t < 0.1 || !app.canvas.routed() {
            t += 0.016;
            step(&mut app, t, vec![]);
        }

        let r1 = app.canvas.test_pins["R1.1"];
        let r2 = app.canvas.test_pins["R2.1"];
        // Hover R1 until highlight wave completes.
        for _ in 0..30 {
            t += 0.016;
            step(&mut app, t, vec![Event::PointerMoved(r1)]);
        }

        fn measure(
            ctx: &Context,
            screen: Rect,
            app: &mut App,
            t: &mut f64,
            title: &str,
            n: usize,
            mut ev: impl FnMut(usize) -> Vec<Event>,
        ) {
            let mut totals = vec![];
            let mut runs = vec![];
            let mut tesses = vec![];
            let (mut shapes, mut verts) = (0, 0);
            for i in 0..n {
                *t += 0.016;
                let t0 = Instant::now();
                let out = ctx.run(
                    RawInput { screen_rect: Some(screen), time: Some(*t), events: ev(i), ..Default::default() },
                    |ctx| app.layout(ctx),
                );
                let t1 = Instant::now();
                let s = out.shapes.len();
                let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
                let t2 = Instant::now();
                let v: usize = prims
                    .iter()
                    .map(|p| match &p.primitive {
                        epaint::Primitive::Mesh(m) => m.vertices.len(),
                        _ => 0,
                    })
                    .sum();
                let (r, te) = ((t1 - t0).as_secs_f64() * 1000., (t2 - t1).as_secs_f64() * 1000.);
                runs.push(r);
                tesses.push(te);
                totals.push(r + te);
                (shapes, verts) = (s, v);
            }
            totals.sort_by(f64::total_cmp);
            runs.sort_by(f64::total_cmp);
            tesses.sort_by(f64::total_cmp);
            let med = totals.len() / 2;
            let p95 = (totals.len() * 95 / 100).min(totals.len() - 1);
            eprintln!(
                "{title:<37} med={:6.2}ms (run {:5.2} + tess {:5.2}) p95={:6.2}ms shapes={:<4} verts={}",
                totals[med], runs[med], tesses[med], totals[p95], shapes, verts
            );
        }

        measure(&ctx, screen, &mut app, &mut t, &format!("{label} | hover steady"), 30, |_| {
            vec![Event::PointerMoved(r1)]
        });
        measure(&ctx, screen, &mut app, &mut t, &format!("{label} | hover switch+wave"), 40, |i| {
            vec![Event::PointerMoved(if (i / 15) % 2 == 0 { r2 } else { r1 })]
        });

        // Zoom way out (~0.3x) to stress grid + view.
        let center = pos2(1100., 540.);
        for _ in 0..10 {
            t += 0.016;
            step(
                &mut app,
                t,
                vec![
                    Event::PointerMoved(center),
                    Event::MouseWheel {
                        unit: MouseWheelUnit::Line,
                        delta: vec2(0., -3.),
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        measure(&ctx, screen, &mut app, &mut t, &format!("{label} | zoomed out"), 25, |_| {
            vec![Event::PointerMoved(center)]
        });

        // Reset view and test dragging a part.
        app.canvas.highlight = false;
        let reset = ctx.read_response(Id::new(("circuit-tool", "Reset view"))).unwrap().rect.center();
        t += 0.016;
        step(
            &mut app,
            t,
            vec![
                Event::PointerMoved(reset),
                Event::PointerButton {
                    pos: reset,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        t += 0.016;
        step(
            &mut app,
            t,
            vec![Event::PointerButton {
                pos: reset,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        t += 0.016;
        step(&mut app, t, vec![]);

        let a = app.canvas.test_pins["R1.1"];
        let b = app.canvas.test_pins["R1.2"];
        let body = a.lerp(b, 0.5);
        t += 0.016;
        step(
            &mut app,
            t,
            vec![
                Event::PointerMoved(body),
                Event::PointerButton {
                    pos: body,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        measure(&ctx, screen, &mut app, &mut t, &format!("{label} | drag part"), 20, |i| {
            vec![Event::PointerMoved(body + vec2((i as f32 + 1.) * 12., 0.))]
        });
        t += 0.016;
        step(
            &mut app,
            t,
            vec![Event::PointerButton {
                pos: body + vec2(240., 0.),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
    };

    run_bench("medium (23p)", 11);
    run_bench("large  (97p)", 48);
}
