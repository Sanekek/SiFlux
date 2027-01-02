use super::*;

#[test]
fn gpio_hints_explain_pulls_polarity_and_input_only_pins() {
    let mut graph = json!({
        "version":2,
        "parts":{"uno":"ESP esp32","b":"Pushbutton","pull":"Resistor","r":"Resistor","led":"LED"},
        "layout":{"uno":[0,0],"b":[200,0],"pull":[200,80],"r":[200,160],"led":[200,240]},
        "properties":{"pull":{"ohms":10000},"r":{"ohms":330},"led":{"color":"red"}},
        "wires":[
            ["b.A","uno.GPIO34"],["b.B","uno.GND"],["pull.1","b.A"],["pull.2","uno.3V3"],
            ["uno.GPIO13","r.1"],["r.2","led.A"],["led.K","uno.GND"]
        ]
    });
    let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
    assert!(hint.contains("b GPIO34 INPUT (external pull-up, active-low, input-only pin)"), "{hint}");
    let s2 = json!({
        "version":2, "parts":{"uno":"ESP esp32s2","b":"Pushbutton"},
        "layout":{"uno":[0,0],"b":[200,0]},
        "wires":[["b.A","uno.GPIO46"],["b.B","uno.3V3"]]
    });
    let canvas = Canvas::load(&s2).unwrap();
    assert!(canvas.pin_plan().contains("b GPIO46 INPUT_PULLDOWN"));
    assert!(
        canvas
            .format_pin_plan(true)
            .contains("b GPIO46 INPUT_PULLDOWN (internal pull-down, active-high, input-only pin)")
    );

    graph["parts"]["uno"] = json!("Uno Rev3");
    graph["wires"] = json!([
        ["b.A", "uno.D2"],
        ["b.B", "uno.5V"],
        ["pull.1", "b.A"],
        ["pull.2", "uno.GND"],
        ["uno.D13", "r.1"],
        ["r.2", "led.A"],
        ["led.K", "uno.GND"]
    ]);
    let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
    assert!(hint.contains("b D2 INPUT (external pull-down, active-high)"), "{hint}");

    graph["wires"] =
        json!([["b.A", "uno.D2"], ["b.B", "uno.GND"], ["uno.D13", "r.1"], ["r.2", "led.A"], ["led.K", "uno.GND"]]);
    graph["layout"].as_object_mut().unwrap().remove("pull");
    graph["parts"].as_object_mut().unwrap().remove("pull");
    graph["properties"].as_object_mut().unwrap().remove("pull");
    let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
    assert!(hint.contains("b D2 INPUT_PULLUP (internal pull-up, active-low)"), "{hint}");

    let invalid = json!({
        "version":2,
        "parts":{"uno":"ESP esp32","r":"Resistor","led":"LED"},
        "layout":{"uno":[0,0],"r":[200,0],"led":[200,80]},
        "properties":{"r":{"ohms":330},"led":{"color":"red"}},
        "wires":[["uno.GPIO34","r.1"],["r.2","led.A"],["led.K","uno.GND"]]
    });
    let invalid_canvas = Canvas::load(&invalid).unwrap();
    // Persistent circuit diagnostics live in the toolbar pill/popover, not the transient bottom hint bar.
    assert_eq!(invalid_canvas.hint(&Context::default()), "");
    let issues = invalid_canvas.issues();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, embedded_lab::desktop::IssueSeverity::Warning);
    assert!(issues[0].title.contains("GPIO34 is input-only"), "{issues:?}");
    assert!(issues[0].fix.contains("output-capable"), "{issues:?}");
    assert!(invalid_canvas.checks.has_pulse());
    assert!(invalid_canvas.checks.pin_pulse(0.5, "uno.GPIO34").is_some());
    let gpio34_wire =
        invalid_canvas.diagram.wires.iter().position(|w| w.iter().any(|p| p == "uno.GPIO34")).unwrap();
    assert!(invalid_canvas.checks.wire_pulse(0.5, gpio34_wire).is_some());
}

#[test]
fn checks_pulse_errors_and_warnings_but_leave_unwired_parts_calm() {
    // Unwired parts alone produce Incomplete issues with zero blinking.
    let building = json!({
        "version":2,
        "parts":{"uno":"Uno Rev3","MATRIX1":"LED matrix","R1":"Resistor"},
        "layout":{"uno":[0,0],"MATRIX1":[260,0],"R1":[200,140]},
        "wires":[]
    });
    let canvas = Canvas::load(&building).unwrap();
    assert_eq!(canvas.checks.counts(), (0, 0, 2));
    assert!(!canvas.checks.has_pulse());
    assert!(canvas.checks.part_pulse(0.5, "MATRIX1").is_none());
    // Unwired parts never show hover tooltips on the canvas.
    assert!(canvas.checks.issue_for_part("MATRIX1").is_none());
    assert!(canvas.checks.issue_for_pin("MATRIX1.CLK").is_none());
    assert_eq!(canvas.hint(&Context::default()), "");

    // Reverse-biased LED + unwired matrix: LED1 and its wires/supply marks pulse red; MATRIX1 stays calm.
    let mixed = json!({
        "version":2,
        "parts":{"uno":"Uno Rev3","LED1":"LED","MATRIX1":"LED matrix"},
        "layout":{"uno":[0,0],"LED1":[220,0],"MATRIX1":[360,0]},
        "wires":[["LED1.A","uno.GND"],["LED1.K","uno.5V"]]
    });
    let mut canvas = Canvas::load(&mixed).unwrap();
    assert_eq!(canvas.checks.counts(), (1, 0, 1));
    assert!(canvas.checks.has_pulse());
    assert!(canvas.checks.part_pulse(0.5, "LED1").is_some());
    assert!(canvas.checks.wire_pulse(0.5, 0).is_some());
    assert!(canvas.checks.wire_pulse(0.5, 1).is_some());
    assert!(canvas.checks.part_pulse(0.5, "MATRIX1").is_none());
    // Hovering a terminal of a part with a part-level issue still resolves the tooltip.
    assert!(canvas.checks.issue_for_pin("LED1.A").is_some());
    // Supply marks replacing single-rail wires on LED1 also pulse and carry the issue tooltip.
    for pin in canvas.diagram.marks.keys() {
        if pin.starts_with("LED1.") {
            assert!(canvas.checks.mark_pulse(0.5, pin).is_some(), "mark {pin}");
            assert!(canvas.checks.issue_for_mark(pin).is_some(), "mark tooltip {pin}");
        }
    }

    // Locating an issue selects any affected part and sets a camera focus area to center on it.
    let ctx = Context::default();
    canvas.locate_issue(&ctx, 1);
    assert!(canvas.selected.contains("MATRIX1"));
    assert!(canvas.checks.part_pulse(0.0, "MATRIX1").is_some());
    assert!(canvas.checks.take_focus_area().is_some());

    // Board pin alias (uno.A0 wired while a diagnostic targets uno.D14) resolves to uno.A0 for pulsing and tooltips.
    let aliased = json!({
        "version":2,
        "parts":{"uno":"Uno Rev3","sw":"Pushbutton"},
        "layout":{"uno":[0,0],"sw":[220,0]},
        "wires":[["uno.A0","sw.A"],["sw.B","uno.GND"]]
    });
    let mut alias_canvas = Canvas::load(&aliased).unwrap();
    let mut info = alias_canvas.info.clone();
    info["issues"] =
        json!([{"severity":"warning","targets":["uno.D14"],"title":"Alias warning","fix":"Check pin."}]);
    alias_canvas.checks.refresh(&info, &alias_canvas.diagram, None);
    assert!(alias_canvas.checks.pin_pulse(0.5, "uno.A0").is_some());
    assert!(alias_canvas.checks.issue_for_pin("uno.A0").is_some());

    // Supply short: both rail pins and the shorting wire pulse red.
    let short = json!({
        "version":2,
        "parts":{"uno":"Uno Rev3"},
        "layout":{"uno":[0,0]},
        "wires":[["uno.5V","uno.GND"]]
    });
    let short_canvas = Canvas::load(&short).unwrap();
    assert_eq!(short_canvas.checks.counts(), (1, 0, 0));
    assert!(short_canvas.checks.pin_pulse(0.5, "uno.5V").is_some());
    assert!(short_canvas.checks.pin_pulse(0.5, "uno.GND").is_some());
    assert!(short_canvas.checks.wire_pulse(0.5, 0).is_some());
    // Clicking a rail short issue focuses the camera onto the shorted pins/wire.
    let mut short_focus = Canvas::load(&short).unwrap();
    short_focus.locate_issue(&ctx, 0);
    assert!(short_focus.checks.take_focus_area().is_some());

    // Clicking the toolbar checks pill opens the native egui Popup and renders all severities cleanly.
    let mut g = mixed.clone();
    let mut rendered = Canvas::load(&g).unwrap();
    let ctx = Context::default();
    let run_frame = |rendered: &mut Canvas, g: &mut Value| {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 560.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let mut contacts = Contacts::default();
                    rendered.draw(ui, g, Sample::default(), false, &mut contacts);
                });
            },
        );
    };
    run_frame(&mut rendered, &mut g);
    let pop_id = rendered.checks.popup_id_for_test().unwrap();
    Popup::open_id(&ctx, pop_id);
    run_frame(&mut rendered, &mut g);
    assert!(rendered.checks.open);
    assert!(Popup::is_any_open(&ctx));
    // Popover sizes to fit its rows instead of collapsing to ScrollArea's 64 px default.
    let pop_rect = rendered.checks.popover_rect_for_test().expect("popover rect");
    assert!(pop_rect.height() >= 115., "popover too small: {pop_rect:?}");
    // Closing via `close()` clears open state cleanly (e.g. when entering live run).
    rendered.checks.close(&ctx);
    assert!(!rendered.checks.open);
    assert!(!Popup::is_any_open(&ctx));
}

#[test]
fn checks_merge_electrical_bench_findings_and_deduplicate_overlaps() {
    // Bare diode on D0 alongside unwired R1 & MATRIX1: Bench::check upgrades D1 to a PinCurrent Error
    // targeting both uno.D0 and D1 without duplicating "D1 needs a series resistor".
    let bare_diode = json!({
        "version":2,
        "parts":{"uno":"Uno Rev3","D1":"Diode","R1":"Resistor","MATRIX1":"LED matrix"},
        "layout":{"uno":[0,0],"D1":[220,0],"R1":[220,100],"MATRIX1":[360,0]},
        "wires":[["uno.D0","D1.A"],["D1.K","uno.GND"]]
    });
    let mut canvas = Canvas::load(&bare_diode).unwrap();
    // Before Bench::check arrives, wired-subgraph validation already catches D1.
    assert_eq!(canvas.checks.counts(), (0, 1, 2));
    assert!(canvas.checks.part_pulse(0.5, "D1").is_some());

    // After Bench::check runs, the authoritative electrical Error replaces the generic warning
    // and highlights D0, D1, and the connecting wire.
    let bench = embedded_lab::desktop::analog::Bench::new(&serde_json::to_vec(&bare_diode).unwrap()).unwrap();
    let check = bench.check(&BTreeMap::new()).unwrap();
    canvas.checks.refresh(&canvas.info, &canvas.diagram, Some(&check));
    assert_eq!(canvas.checks.counts(), (1, 0, 2), "{:?}", canvas.issues());
    assert!(canvas.checks.pin_pulse(0.5, "uno.D0").is_some());
    assert!(canvas.checks.part_pulse(0.5, "D1").is_some());
    let d0_wire = canvas.diagram.wires.iter().position(|w| w.iter().any(|p| p == "uno.D0")).unwrap();
    assert!(canvas.checks.wire_pulse(0.5, d0_wire).is_some());
    assert!(canvas.checks.issue_for_part("D1").is_some());
    assert!(canvas.checks.issue_for_part("MATRIX1").is_none());

    // Overheating 10 ohm resistor directly across 5V and GND shows up via Bench::check (PartPower).
    let hot_resistor = json!({
        "version":2,
        "parts":{"uno":"Uno Rev3","R1":"Resistor"},
        "layout":{"uno":[0,0],"R1":[220,0]},
        "properties":{"R1":{"ohms":10}},
        "wires":[["uno.5V","R1.1"],["R1.2","uno.GND"]]
    });
    let mut hot_canvas = Canvas::load(&hot_resistor).unwrap();
    let hot_bench =
        embedded_lab::desktop::analog::Bench::new(&serde_json::to_vec(&hot_resistor).unwrap()).unwrap();
    let hot_check = hot_bench.check(&BTreeMap::new()).unwrap();
    hot_canvas.checks.refresh(&hot_canvas.info, &hot_canvas.diagram, Some(&hot_check));
    assert!(
        hot_canvas
            .issues()
            .iter()
            .any(|i| i.severity == embedded_lab::desktop::IssueSeverity::Error
                && i.targets.iter().any(|t| t == "R1")),
        "{:?}",
        hot_canvas.issues()
    );
    assert!(hot_canvas.checks.part_pulse(0.5, "R1").is_some());

    // Direct 5V <-> GND short does not duplicate between design.rs and Bench::check.
    let short = json!({
        "version":2,
        "parts":{"uno":"Uno Rev3"},
        "layout":{"uno":[0,0]},
        "wires":[["uno.5V","uno.GND"]]
    });
    let mut short_canvas = Canvas::load(&short).unwrap();
    let short_bench = embedded_lab::desktop::analog::Bench::new(&serde_json::to_vec(&short).unwrap()).unwrap();
    let short_check = short_bench.check(&BTreeMap::new()).unwrap();
    short_canvas.checks.refresh(&short_canvas.info, &short_canvas.diagram, Some(&short_check));
    assert_eq!(short_canvas.checks.counts(), (1, 0, 0), "{:?}", short_canvas.issues());
}

#[test]
fn sensor_and_buzzer_show_digital_states() {
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","s":"Photoresistor","b":"Buzzer","g":"Ground"},
        "layout":{"uno":[0,0],"s":[200,0],"b":[200,100],"g":[200,200]},
        "wires":[["s.1","uno.D2"],["s.2","g.GND"],["b.+","uno.D4"],["b.-","g.GND"]]});
    let mut canvas = Canvas::load(&graph).unwrap();
    assert!(canvas.pin_plan().contains("s D2 INPUT_PULLUP"));
    assert!(canvas.pin_plan().contains("sounds when HIGH"));
    assert!(!canvas.buzzer_active(Sample { ready: true, levels: 20, ..Default::default() }));
    assert!(canvas.buzzer_active(Sample { ready: true, levels: 16, outputs: 16, ..Default::default() }));
}

#[test]
fn wire_toggle_rename_delete_undo_and_invalid_edit() {
    let mut g = crate::project::Project::new("Circuit").graph.unwrap();
    let mut c = Canvas::load(&g).unwrap();
    let mut next = g.clone();
    c.add(&mut next, "Resistor", None, vec2(100., 100.), 0);
    wire(&mut next, "R1.1", "uno.D2");
    c.apply(&mut g, &next, true).unwrap();
    let before = g.clone();
    let mut next = g.clone();
    remove(&mut next, "R1", Some("R3"));
    c.apply(&mut g, &next, true).unwrap();
    assert_eq!(g["wires"][0], json!(["R3.1", "uno.D2"]));
    let mut invalid = g.clone();
    wire(&mut invalid, "R3.3", "uno.D2");
    assert!(c.apply(&mut g, &invalid, true).is_err());
    let previous = c.undo.pop_back().unwrap();
    c.apply(&mut g, &previous.graph, false).unwrap();
    assert_eq!(g, before);
    wire(&mut g, "uno.D2", "R1.1");
    assert_eq!(g["wires"], json!([]));
    remove(&mut g, "R1", None);
    assert!(g["layout"].get("R1").is_none());
}
#[test]
fn redo_repeats_what_undo_took_back_until_the_next_change() {
    let (mut c, mut g) = setup();
    let mut states = vec![g.clone()];
    for x in [800, 840, 880] {
        c.edit(&mut g, |_, next| next["layout"]["r1"] = json!([x, 40]));
        states.push(g.clone());
    }
    assert!(!c.enabled(Command::Redo));
    for state in states[..3].iter().rev() {
        c.execute(&mut g, Command::Undo);
        assert_eq!(&g, state);
    }
    assert!(!c.enabled(Command::Undo));
    for state in &states[1..] {
        c.execute(&mut g, Command::Redo);
        assert_eq!(&g, state);
    }
    c.execute(&mut g, Command::Redo);
    assert_eq!(g, states[3]);
    c.execute(&mut g, Command::Undo);
    // A rejected change keeps both histories. A new one ends Redo.
    c.edit(&mut g, |_, next| next["wires"] = json!([["r1.9", "uno.GND"]]));
    assert!(!c.error.is_empty() && c.enabled(Command::Redo));
    c.edit(&mut g, |_, next| next["layout"]["r1"] = json!([780, 40]));
    assert!(!c.enabled(Command::Redo));
    c.execute(&mut g, Command::Undo);
    assert_eq!(g, states[2]);
}

fn setup() -> (Canvas, Value) {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    (Canvas::load(&graph).unwrap(), graph)
}
#[test]
fn group_drag_preview_cancel_and_one_step_undo() {
    let (mut c, mut g) = setup();
    let original = g.clone();
    c.gesture = Some(Gesture::Box { start: pos2(450., 55.), base: Selection::new() });
    c.drag(&mut g, pos2(564., 238.), true);
    assert_eq!(c.selected, Selection::from(["r1".into(), "r2".into()]));
    let start = c.diagram.parts["r1"].mid;
    let end = start + vec2(302., 31.);
    let gesture = || Gesture::Move { start, anchor: start, turns: 1 };
    c.gesture = Some(gesture());
    c.drag(&mut g, end, false);
    assert_eq!(g, original);
    let preview = &c.preview.as_ref().unwrap().diagram;
    assert_eq!(preview.parts["r1"].mid, pos2(800., 120.));
    assert_eq!(preview.parts["r2"].mid, pos2(800., 260.));
    assert_eq!(preview.parts["r1"].angle, 90);
    c.cancel();
    assert!(c.preview.is_none() && c.undo.is_empty());
    c.gesture = Some(gesture());
    c.drag(&mut g, pos2(5000., 100.), true);
    assert_eq!(g, original);
    assert!(!c.error.is_empty());
    c.gesture = Some(gesture());
    c.drag(&mut g, end, true);
    assert_eq!(g["rotations"]["r2"], 90);
    assert_eq!(g["layout"]["r1"], json!([727, 64]));
    assert_eq!(c.undo.len(), 1);
    c.execute(&mut g, Command::Undo);
    assert_eq!(g, original);
}
#[test]
fn editing_values_and_copying_a_connected_group() {
    let (mut c, mut g) = setup();
    c.select(Selection::from(["r1".into(), "r2".into()]));
    c.change_value(&mut g, "Resistor", "4.7k");
    assert_eq!(g["properties"]["r1"], g["properties"]["r2"]);
    let saved = g.clone();
    c.change_value(&mut g, "Resistor", "1.2");
    assert_eq!(g, saved);
    c.select(Selection::from(["red".into()]));
    c.change_value(&mut g, "LED", "Green");
    assert_eq!(c.info["components"]["red"]["value"]["color"], "green");
    c.select(Selection::from(["r1".into(), "red".into(), "uno".into()]));
    c.execute(&mut g, Command::Rotate);
    let before = g.clone();
    c.execute(&mut g, Command::Copy);
    let copied = c.copy.as_ref().unwrap();
    assert_eq!((copied.parts.len(), copied.wires.len()), (2, 1));
    c.execute(&mut g, Command::Paste);
    assert_eq!(c.selected, Selection::from(["R1".into(), "D1".into()]));
    assert_eq!(g["rotations"]["R1"], 90);
    assert_eq!(g["properties"]["R1"]["ohms"], 4700);
    assert_eq!(g["properties"]["D1"]["color"], "green");
    // One between the copies, one to the ground of the LED.
    assert_eq!(g["wires"].as_array().unwrap().len(), 19);
    assert!(c.diagram.wires.contains(&["D1.A".into(), "R1.2".into()]));
    assert_eq!(origin(&g, "D1") - origin(&g, "R1"), vec2(200., 0.));
    c.execute(&mut g, Command::Cut);
    assert_eq!(g, before);
    c.rename(&mut g, "r1", "uno");
    assert_eq!(g, before);
    c.rename(&mut g, "r1", "R1000");
    assert_eq!(g["rotations"]["R1000"], 90);
    assert_eq!(g["properties"]["R1000"]["ohms"], 4700);
    assert!(c.diagram.wires.contains(&["R1000.2".into(), "red.A".into()]));
    c.execute(&mut g, Command::Undo);
    assert_eq!(g, before);
}
#[test]
fn all_library_parts_have_slots_and_pin_targets() {
    let mut g = crate::project::Project::new("Circuit").graph.unwrap();
    let mut c = Canvas::load(&g).unwrap();
    let kinds: Vec<_> = library::GROUPS.iter().flat_map(|(_, parts)| *parts).map(|part| part.kind).collect();
    for &kind in &kinds {
        let mut next = g.clone();
        let at = c.slot(kind, None);
        c.add(&mut next, kind, embedded_lab::desktop::part_value(kind), at, 90);
        c.apply(&mut g, &next, true).unwrap();
        let part = &c.diagram.parts[c.selected.first().unwrap()];
        assert_eq!(part.mid.to_vec2(), at);
        assert_eq!(part.angle, if kind == "Junction" { 0 } else { 90 });
        for (name, (pin, _)) in &part.pins {
            assert_eq!(c.diagram.hit(*pin).as_ref(), Some(name));
        }
    }
    assert_eq!(c.diagram.parts.len(), kinds.len() + 1);
}

#[test]
fn an_oled_display_turns_with_its_part() {
    use embedded_lab::desktop::display::{Silence, oled};
    for (deg, first) in [(0, pos2(404., 512.)), (90, pos2(488., 404.)), (180, pos2(596., 488.))] {
        let output = Context::default().run(RawInput::default(), |ctx| {
            let p = ctx.layer_painter(LayerId::background());
            let state = oled::State::Silent(Silence::Unused);
            let picture = oled::Picture { rows: Box::new([1; 64]), brightness: 1., state };
            let screen = Some(symbol::Screen::oled(Id::new("a"), &picture));
            let state = symbol::State { screen, ..Default::default() };
            symbol::draw(&p, pos2(500., 500.), symbol::OLED, 1., deg, state);
        });
        let corners = output.shapes.iter().find_map(|shape| match &shape.shape {
            Shape::Mesh(mesh) => Some(mesh.vertices.clone()),
            _ => None,
        });
        // The picture starts at the top left of the glass, and the last column is lit.
        assert_eq!(corners.unwrap()[0].pos, first, "{deg}");
        let (_, dots) = output.textures_delta.set.iter().find(|(id, _)| *id != TextureId::default()).unwrap();
        let ImageData::Color(image) = &dots.image;
        let lit = image.pixels.iter().enumerate().filter(|(_, dot)| **dot == Color32::WHITE);
        assert!(lit.clone().all(|(at, _)| at % 384 >= 381) && lit.count() == 3 * 192);
    }
}

#[test]
fn an_lcd_display_shows_letters_and_boxes() {
    use embedded_lab::desktop::display::lcd;
    let mut characters = Box::new([[[0; 8]; lcd::COLUMNS]; lcd::LINES]);
    // The dot at the top left, the one at the bottom right, and the first of the last character.
    characters[0][0][0] = 0x10;
    characters[1][15][7] = 1;
    characters[1][15][0] = 0x10;
    let picture = lcd::Picture { characters, boxes: true, light: true, state: lcd::State::OneLine };
    let screen = symbol::Screen::lcd(Id::new("a"), &picture);
    assert_eq!(screen.rows.len(), 17);
    assert_eq!([screen.rows[0], screen.rows[8], screen.rows[9], screen.rows[16]], [1 << 94, 0, 0x10, 1]);
    let boxes = |screen: Option<symbol::Screen>| {
        let mut screen = screen;
        let output = Context::default().run(RawInput::default(), |ctx| {
            let p = ctx.layer_painter(LayerId::background());
            let state = symbol::State { screen: screen.take(), ..Default::default() };
            symbol::draw(&p, pos2(500., 500.), symbol::LCD, 1., 0, state);
        });
        let fills = output.shapes.iter().filter_map(|shape| match &shape.shape {
            Shape::Rect(rect) => Some((rect.rect, rect.fill)),
            _ => None,
        });
        // The board, its frame and the glass come before the characters.
        fills.skip(3).collect::<Vec<_>>()
    };
    let lit = boxes(Some(screen));
    assert_eq!(lit.len(), 32);
    assert!(lit[0].1 != lit[16].1 && lit[0].1 == lit[15].1 && lit[16].0.top() > lit[0].0.bottom());
    let idle = boxes(None);
    assert!(idle[0].1 == idle[16].1 && idle[16].1 != lit[16].1);
}

#[test]
fn an_led_matrix_shows_each_module_where_it_stands() {
    use embedded_lab::desktop::display::matrix::Module;
    // Only the dot at the top left of every module is lit.
    let mut levels = [[0; 8]; 8];
    levels[0][0] = 255;
    let module = Module { rows: [0x80, 0, 0, 0, 0, 0, 0, 0], levels, brightness: 1. };
    for (deg, first, others) in [
        (0, pos2(390., 458.), [pos2(378., 362.), pos2(294., 638.)]),
        // The whole part is turned too.
        (180, pos2(610., 542.), [pos2(622., 638.), pos2(706., 362.)]),
    ] {
        let output = Context::default().run(RawInput::default(), |ctx| {
            let p = ctx.layer_painter(LayerId::background());
            let grid = "1> . / . 0 / 2< .".parse().ok();
            let state = symbol::State { grid, modules: vec![module; 3], ..Default::default() };
            symbol::draw(&p, pos2(500., 500.), symbol::MATRIX, 1., deg, state);
        });
        let lit = output.shapes.iter().filter_map(|shape| match &shape.shape {
            Shape::Circle(circle) if circle.fill == rgb(0xff5548) => Some(circle.center),
            _ => None,
        });
        assert_eq!(lit.collect::<Vec<_>>(), [&[first][..], &others].concat(), "{deg}");
    }
}

#[test]
fn an_led_matrix_renders_per_led_dimming_levels() {
    use embedded_lab::desktop::display::matrix::Module;
    let mut levels = [[0; 8]; 8];
    levels[0][0] = 255;
    levels[0][1] = 128;
    levels[0][2] = 64;
    let module = Module { rows: [0xe0, 0, 0, 0, 0, 0, 0, 0], levels, brightness: 3. / 32. };
    let output = Context::default().run(RawInput::default(), |ctx| {
        let p = ctx.layer_painter(LayerId::background());
        let grid = "1x1".parse().ok();
        let state = symbol::State { grid, modules: vec![module], ..Default::default() };
        symbol::draw(&p, pos2(500., 500.), symbol::MATRIX, 1., 0, state);
    });
    let reds: Vec<u8> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Circle(circle) => Some(circle.fill.r()),
            _ => None,
        })
        .collect();
    // Row 0 dots are emitted in column order 0..8: full > half > quarter > off.
    assert!(reds[0] > reds[1] && reds[1] > reds[2] && reds[2] > reds[3], "{:?}", &reds[..4]);
    assert_eq!(reds[3], rgb(0x3a2a2c).r());
}

#[test]
fn canvas_smooth_camera_handles_touchpad_pan_pinch_and_wheel_zoom() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut canvas = Canvas::default();
    let bounds = Rect::from_min_size(Pos2::ZERO, vec2(800., 500.));
    canvas.zoom = 1.;
    canvas.pan = Vec2::ZERO;
    let step = |canvas: &mut Canvas, events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(bounds), events, ..Default::default() };
        ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let res = ui.interact(bounds, Id::new("canvas-cam-test"), Sense::click_and_drag());
                canvas.view(ui, bounds, &res);
            });
        })
    };
    let pointer = pos2(300., 200.);
    step(&mut canvas, vec![Event::PointerMoved(pointer)]);

    // 1. Two-finger touchpad scroll pans 1:1 immediately in 2D without changing zoom.
    step(
        &mut canvas,
        vec![Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(40., -30.),
            modifiers: Modifiers::NONE,
        }],
    );
    assert!((canvas.pan - vec2(40., -30.)).length() < 0.01, "{:?}", canvas.pan);
    assert_eq!(canvas.zoom, 1.);

    // 2. Small Ctrl+touchpad scroll zooms 1:1 proportionally (no runaway jump).
    let before_zoom = canvas.zoom;
    step(
        &mut canvas,
        vec![Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., 2.),
            modifiers: Modifiers::COMMAND,
        }],
    );
    let ratio = canvas.zoom / before_zoom;
    assert!(ratio > 1.005 && ratio < 1.02, "small touchpad delta stays gentle: {ratio}");

    // 3. Pinch gesture zooms 1:1 immediately around the pointer.
    let before_pinch = canvas.zoom;
    step(&mut canvas, vec![Event::Zoom(1.25)]);
    assert!(
        (canvas.zoom / before_pinch - 1.25).abs() < 0.001,
        "pinch is immediate: {}",
        canvas.zoom / before_pinch
    );

    // 4. Mouse wheel zooms smoothly and snappily; reversing cancels leftover glide.
    let before_wheel = canvas.zoom;
    step(
        &mut canvas,
        vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0., 1.), modifiers: Modifiers::NONE }],
    );
    assert!(canvas.zoom > before_wheel && canvas.zoom < before_wheel * 1.17, "wheel glides smoothly");
    for _ in 0..20 {
        step(&mut canvas, vec![]);
    }
    assert!(canvas.zoom > before_wheel * 1.15 && canvas.zoom < before_wheel * 1.20);

    // Reversing wheel direction mid-glide moves in the new direction immediately.
    step(
        &mut canvas,
        vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0., 2.), modifiers: Modifiers::NONE }],
    );
    let peak = canvas.zoom;
    step(
        &mut canvas,
        vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0., -1.), modifiers: Modifiers::NONE }],
    );
    assert!(canvas.zoom < peak, "reversing wheel cancels prior momentum");
    for _ in 0..20 {
        step(&mut canvas, vec![]);
    }

    let before_shift = canvas.pan;
    let zoom_before_shift = canvas.zoom;
    step(
        &mut canvas,
        vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0., 1.), modifiers: Modifiers::SHIFT }],
    );
    for _ in 0..20 {
        step(&mut canvas, vec![]);
    }
    assert_eq!(canvas.zoom, zoom_before_shift);
    assert!((canvas.pan.x - before_shift.x - crate::theme::LINE_SCROLL_SPEED).abs() < 0.5);

    // 5. Zooming out stops at a usable minimum instead of shrinking to a speck.
    step(&mut canvas, vec![Event::Zoom(0.01)]);
    assert!((canvas.zoom - 0.12).abs() < 1e-5, "min zoom clamp: {}", canvas.zoom);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_touchpad_scroll_boost_scales_point_and_skips_mouse_wheel() {
    let mut events = vec![
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(10., -20.), modifiers: Modifiers::NONE },
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., 10.), modifiers: Modifiers::COMMAND },
        Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0., 1.), modifiers: Modifiers::NONE },
    ];
    crate::app::scale_linux_touchpad_scroll(&mut events);
    assert_eq!(
        events,
        vec![
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(40., -80.), modifiers: Modifiers::NONE },
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., 40.), modifiers: Modifiers::COMMAND },
            Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0., 1.), modifiers: Modifiers::NONE },
        ]
    );
}

#[test]
fn zoom_font_quantizes_to_coarse_steps() {
    assert_eq!(zoom_font(12.3), 12.);
    assert_eq!(zoom_font(12.9), 12.5);
    assert_eq!(zoom_font(15.7), 15.5);
    assert_eq!(zoom_font(16.1), 16.);
    assert_eq!(zoom_font(43.9), 43.);
    assert_eq!(zoom_font(44.1), 44.);
}
