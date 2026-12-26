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
        assert!(dialog_labels(app, &ctx).contains("Add pin · Mega 2560"));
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
    right_click(&mut app, &ctx, d53);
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
