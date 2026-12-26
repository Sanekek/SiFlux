use super::*;
#[test]
fn input_mode_hint_follows_button_rail() {
    let mut graph = json!({"version":2,"parts":{"uno":"ESP esp32","b":"Pushbutton"},
        "layout":{"uno":[0,0],"b":[200,0]},
        "wires":[["b.A","uno.GPIO5"],["b.B","uno.3V3"]]});
    let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
    assert!(hint.contains("b GPIO5 INPUT_PULLDOWN"));
    assert!(hint.contains("internal pull-down, active-high"));
    graph["wires"][1][1] = json!("uno.GND");
    let hint = Canvas::load(&graph).unwrap().format_pin_plan(true);
    assert!(hint.contains("b GPIO5 INPUT_PULLUP"));
    assert!(hint.contains("internal pull-up, active-low"));
}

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
    let hint = Canvas::load(&invalid).unwrap().hint();
    assert!(hint.contains("ESP32 Dev Module (esp32)") && hint.contains("GPIO34 is input only"), "{hint}");
    assert!(hint.contains("Fix") && hint.contains("output-capable"), "{hint}");
}
#[test]
fn esp_adc_hints_show_unit_and_channel_only_for_mapped_gpio() {
    for (board, pin, expected) in [
        ("esp32", 32, Some("ADC1 ch4")),
        ("esp32cam", 4, Some("ADC2 ch0")),
        ("esp32s2", 20, Some("ADC2 ch9")),
        ("esp32s2", 46, None),
        ("esp32s3", 10, Some("ADC1 ch9")),
        ("esp32c3", 5, Some("ADC2 ch0")),
        ("esp32c3", 6, None),
        ("esp32c6", 6, Some("ADC1 ch6")),
        ("esp32", 23, None),
    ] {
        let graph = json!({
            "version":2,
            "parts":{"uno":format!("ESP {board}"),"b":"Pushbutton","pull":"Resistor"},
            "layout":{"uno":[0,0],"b":[200,0],"pull":[200,80]},
            "properties":{"pull":{"ohms":10000}},
            "wires":[
                ["b.A",format!("uno.GPIO{pin}")],["b.B","uno.GND"],
                ["pull.1",format!("uno.GPIO{pin}")],["pull.2","uno.3V3"]
            ]
        });
        let canvas = Canvas::load(&graph).unwrap();
        assert_eq!(canvas.info["ready"], true, "{board} GPIO{pin}: {}", canvas.info["issue"]);
        let hint = canvas.pin_plan();
        let hover = canvas.format_pin_plan(true);
        assert!(hint.contains(&format!("b GPIO{pin} INPUT")), "{board}: {hint}");
        assert!(hover.contains(&format!("b GPIO{pin} INPUT (external pull-up, active-low")), "{board}: {hover}");
        if let Some(adc) = expected {
            assert!(hint.contains(&format!(" · {adc}")), "{board}: {hint}");
            assert!(hover.contains(&format!(") · {adc}")), "{board}: {hover}");
        } else {
            assert!(!hint.contains("ADC") && !hover.contains("ADC"), "{board}: {hint} / {hover}");
        }
    }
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
    c.apply(&mut g, &previous, false).unwrap();
    assert_eq!(g, before);
    wire(&mut g, "uno.D2", "R1.1");
    assert_eq!(g["wires"], json!([]));
    remove(&mut g, "R1", None);
    assert!(g["layout"].get("R1").is_none());
}
#[test]
fn captions_keep_designators_and_values_but_not_part_names() {
    let mut g = crate::project::Project::new("Circuit").graph.unwrap();
    let mut c = Canvas::load(&g).unwrap();
    let mut next = g.clone();
    for kind in ["Pushbutton", "Switch", "Ground", "LED", "Resistor"] {
        c.add(&mut next, kind, embedded_lab::desktop::part_value(kind), c.slot(kind, None), 0);
    }
    c.apply(&mut g, &next, false).unwrap();
    let caption = |id: &str| c.diagram.parts[id].caption.clone();
    assert_eq!(caption("SW1"), "SW1");
    assert_eq!(caption("SW2"), "SW2");
    assert_eq!(caption("GND1"), "GND1");
    assert_eq!(caption("D1"), "D1", "it shows its color");
    assert_eq!(caption("R1"), "R1  330 Ω");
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
fn editing_legacy_labels_and_copying_a_connected_group() {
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
    let mut fixture: Value = serde_json::from_str(include_str!("../../../fixtures/button.json")).unwrap();
    let mut c = Canvas::load(&fixture).unwrap();
    assert_eq!(c.diagram.parts["uno"].bounds.height(), 214.);
    c.select(Selection::from(["uno".into()]));
    c.execute(&mut fixture, Command::Rotate);
    assert_eq!(fixture["version"], 2);
    c.execute(&mut fixture, Command::Undo);
    assert_eq!(fixture["version"], 1);
}

#[test]
fn the_pin_mode_fits_between_the_icons_beside_the_code() {
    let mut graph =
        json!({"version":2,"parts":{"uno":"ESP esp32"},"layout":{"uno":[0,0]},"wires":[],"esp_adc":[36]});
    let mut canvas = Canvas::load(&graph).unwrap();
    canvas.diff_available = true;
    canvas.pending = Some("uno.GPIO36".into());
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(270., 400.));
    let mut output = FullOutput::default();
    for _ in 0..2 {
        output = ctx.run(RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                canvas.draw(ui, &mut graph, Default::default(), false, &mut Default::default());
            });
        });
    }
    let (_, rect, clip) = crate::tests::text_shapes(output).find(|(text, ..)| text == "Digital").unwrap();
    assert!(rect.height() < 20. && clip.contains_rect(rect), "{rect} in {clip}");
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
    let module = Module { rows: [0x80, 0, 0, 0, 0, 0, 0, 0], brightness: 1. };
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
fn the_names_of_display_pins_stay_apart_in_every_direction() {
    for (kind, names) in [
        (symbol::MATRIX, &["VCC", "GND", "DIN", "CS", "CLK"][..]),
        (symbol::OLED, &["GND", "VCC", "SCL", "SDA"]),
        (symbol::LCD, &["GND", "VCC", "SDA", "SCL"]),
    ] {
        for angle in [0, 90, 180, 270] {
            let mut graph = json!({"version":2,"parts":{"uno":"Uno Rev3","a":kind},"wires":[],
                "layout":{"uno":[0,0],"a":[500,0]},"rotations":{"a":angle}});
            let mut canvas = Canvas::load(&graph).unwrap();
            let ctx = Context::default();
            crate::theme::setup(&ctx);
            let mut shapes = vec![];
            for _ in 0..2 {
                let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.)));
                let output = ctx.run(RawInput { screen_rect, ..Default::default() }, |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        canvas.draw(ui, &mut graph, Default::default(), false, &mut Default::default())
                    });
                });
                shapes = output.shapes;
            }
            let shown: Vec<_> = shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Text(text) if names.contains(&text.galley.text()) => Some(text.visual_bounding_rect()),
                    _ => None,
                })
                .collect();
            assert!(shown.len() >= names.len(), "{kind} {angle}");
            for (n, name) in shown.iter().enumerate() {
                assert!(!shown[..n].iter().any(|other| other.intersects(*name)), "{kind} {angle}: {shown:?}");
            }
        }
    }
}
