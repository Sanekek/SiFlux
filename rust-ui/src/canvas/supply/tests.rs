use super::*;

const LEDS: &str = r#"{"version":2,"parts":{"uno":"Uno Rev3","r1":"Resistor","a":"LED","b":"LED","c":"LED"},
    "layout":{"uno":[0,0],"r1":[260,0],"a":[460,0],"b":[460,140],"c":[460,280]},
    "wires":[["uno.D2","r1.1"],["r1.2","a.A"],["a.K","b.K"],["b.K","c.K"],["c.K","uno.GND"],["uno.D3","b.A"],["uno.D4","c.A"]]}"#;

fn load(graph: &str) -> (Canvas, Value) {
    let mut canvas = Canvas::load(&serde_json::from_str(graph).unwrap()).unwrap();
    canvas.settle_routes();
    let graph = canvas.info["graph"].clone();
    (canvas, graph)
}

fn on(canvas: &Canvas, rail: &str) -> Vec<String> {
    canvas.diagram.supplied.iter().filter(|(_, on)| **on == rail).map(|(pin, _)| pin.clone()).collect()
}

/// Whether a drawn wire runs through this.
fn crossed(canvas: &Canvas, area: Rect) -> Option<&[String; 2]> {
    let hit = |path: &Vec<Pos2>| path.windows(2).any(|s| area.intersects(Rect::from_two_pos(s[0], s[1])));
    canvas.routes.paths.iter().position(hit).map(|i| &canvas.diagram.wires[i])
}

#[test]
fn every_part_gets_symbols_and_no_wire_runs_through_one() {
    let sensors = ["Moisture sensor", "Motion sensor", "Obstacle sensor", "Touch sensor"];
    let mut kinds: Vec<_> = sensors.iter().map(|kind| (*kind, vec!["VCC", "GND"], vec!["OUT"])).collect();
    kinds.extend([
        ("Distance sensor", vec!["VCC", "GND"], vec!["TRIG", "ECHO"]),
        ("Servo", vec!["VCC", "GND"], vec!["SIG"]),
        (symbol::OLED, vec!["VCC", "GND"], vec!["SCL", "SDA"]),
        (symbol::MATRIX, vec!["VCC", "GND"], vec!["CLK", "CS", "DIN"]),
        ("Relay", vec!["VCC", "GND"], vec!["IN"]),
        ("Slide switch", vec!["1", "2"], vec!["C"]),
        ("RGB LED", vec!["R", "K"], vec!["G", "B"]),
        ("Battery", vec!["+", "-"], vec![]),
    ]);
    for angle in [0, 90, 180, 270] {
        let mut g =
            json!({"version":2,"parts":{"uno":"Mega 2560"},"layout":{"uno":[-500,200]},"wires":[],"rotations":{}});
        g["parts"]["uno"] = json!(embedded_lab::desktop::wiring_kind("mega2560"));
        let (mut wires, mut signal) = (vec![], 2);
        for (i, (kind, supplies, signals)) in kinds.iter().enumerate() {
            let id = format!("p{i}");
            g["parts"][&id] = json!(kind);
            g["layout"][&id] = json!([i % 4 * 640, i / 4 * 560]);
            if angle != 0 {
                g["rotations"][&id] = json!(angle);
            }
            wires.push([format!("{id}.{}", supplies[0]), "uno.5V".into()]);
            wires.push([format!("{id}.{}", supplies[1]), "uno.GND".into()]);
            for pin in signals {
                wires.push([format!("{id}.{pin}"), format!("uno.D{signal}")]);
                signal += 1;
            }
        }
        g["wires"] = json!(wires);
        let (canvas, _) = load(&g.to_string());
        let d = &canvas.diagram;
        let bare: Vec<_> = d.supplied.keys().filter(|pin| !d.marks.contains_key(*pin)).collect();
        assert!(bare.is_empty(), "{bare:?} at {angle}°");
        assert_eq!(d.hidden.len(), 2 * kinds.len());
        for (id, part) in &d.parts {
            assert_eq!(crossed(&canvas, part.bounds.shrink(1.)), None, "{id} at {angle}°");
        }
        for (pin, mark) in &d.marks {
            assert_eq!(crossed(&canvas, mark.area), None, "{pin} at {angle}°");
            for (other, part) in &d.parts {
                assert!(!mark.area.intersects(part.label), "{pin} on the name of {other} at {angle}°");
            }
        }
    }
}

#[test]
fn a_pin_without_room_keeps_one_wire() {
    let mut g: Value = serde_json::from_str(LEDS).unwrap();
    // A display lies on the terminal of one LED.
    g["parts"]["lcd"] = json!(symbol::LCD);
    g["layout"]["lcd"] = json!([540, 130]);
    let (canvas, _) = load(&g.to_string());
    let d = &canvas.diagram;
    assert!(!d.marks.contains_key("b.K") && d.marks.contains_key("a.K") && d.marks.contains_key("c.K"));
    let shown: Vec<_> = (0..d.wires.len()).filter(|i| !d.hidden.contains(i)).map(|i| &d.wires[i]).collect();
    let supply: Vec<_> = shown.iter().filter(|pair| d.supplied.contains_key(&pair[0])).collect();
    assert_eq!(supply.len(), 1, "{supply:?}");
    assert!(supply[0].contains(&"b.K".into()));
}

#[test]
fn a_short_between_supplies_shows_its_wires() {
    let mut g: Value = serde_json::from_str(LEDS).unwrap();
    g["wires"].as_array_mut().unwrap().push(json!(["a.K", "uno.5V"]));
    let (canvas, _) = load(&g.to_string());
    assert!(canvas.diagram.marks.is_empty() && canvas.diagram.hidden.is_empty());
    assert!(canvas.routes.paths.iter().all(|path| path.len() > 1));
}

#[test]
fn removing_a_part_leaves_the_others_on_their_supply() {
    let (mut canvas, mut g) = load(LEDS);
    for command in [Command::Delete, Command::Cut] {
        canvas.select(Selection::from(["c".into()]));
        canvas.execute(&mut g, command);
        assert_eq!(on(&canvas, "GND"), ["a.K", "b.K", "uno.GND"]);
        assert_eq!(g["wires"].as_array().unwrap().len(), 5);
        canvas.execute(&mut g, Command::Undo);
        assert_eq!(on(&canvas, "GND"), ["a.K", "b.K", "c.K", "uno.GND"]);
    }
    // A ground symbol of the user's own can be what holds them together.
    let mut own = g.clone();
    own["parts"]["Common"] = json!("Ground");
    own["layout"]["Common"] = json!([460, 420]);
    own["wires"] = json!([["a.K", "Common.GND"], ["b.K", "Common.GND"], ["c.A", "uno.D4"]]);
    let (mut canvas, mut g) = load(&own.to_string());
    canvas.select(Selection::from(["Common".into()]));
    canvas.execute(&mut g, Command::Delete);
    assert_eq!(on(&canvas, "GND"), ["a.K", "b.K", "uno.GND"]);
}

#[test]
fn parts_lose_their_wires_or_get_a_twin() {
    let (mut canvas, mut g) = load(LEDS);
    let before = g.clone();
    assert!(!canvas.enabled(Command::Unwire) && !canvas.enabled(Command::Duplicate));
    canvas.select(Selection::from(["b".into(), "uno".into()]));
    canvas.execute(&mut g, Command::Unwire);
    assert_eq!(on(&canvas, "GND"), ["a.K", "c.K", "uno.GND"]);
    assert_eq!(g["parts"], before["parts"]);
    assert!(!canvas.diagram.wires.iter().flatten().any(|pin| pin.starts_with("b.")));
    assert!(!canvas.enabled(Command::Unwire), "the board keeps its wires");
    canvas.execute(&mut g, Command::Undo);
    assert_eq!(g, before);

    // What the user copied before stays copied.
    canvas.select(Selection::from(["c".into()]));
    canvas.execute(&mut g, Command::Copy);
    canvas.select(Selection::from(["b".into()]));
    canvas.execute(&mut g, Command::Duplicate);
    let twin = canvas.selected.first().unwrap().clone();
    assert_eq!((canvas.selected.len(), &g["parts"][&twin]), (1, &g["parts"]["b"]));
    assert_eq!(on(&canvas, "GND").len(), 5, "it is on the same supply");
    assert!(canvas.copy.as_ref().unwrap().parts.contains_key("c"));
}

#[test]
fn a_pin_leaves_its_supply_alone() {
    let (mut canvas, mut g) = load(LEDS);
    let all = g.clone();
    canvas.disconnect(&mut g, "b.K");
    assert_eq!(on(&canvas, "GND"), ["a.K", "c.K", "uno.GND"]);
    assert_eq!(canvas.undo.len(), 1);
    canvas.execute(&mut g, Command::Undo);
    // The same by clicking both pins, in either order.
    for (a, b) in [("a.K", "uno.GND"), ("uno.GND", "a.K")] {
        canvas.connect(&mut g, a, b);
        assert_eq!(on(&canvas, "GND"), ["b.K", "c.K", "uno.GND"]);
        canvas.connect(&mut g, a, b);
        assert_eq!(on(&canvas, "GND"), ["a.K", "b.K", "c.K", "uno.GND"]);
    }
    // Two parts on GND are connected whatever the file says.
    let before = g.clone();
    canvas.connect(&mut g, "a.K", "c.K");
    assert_eq!(g, before);
    assert!(canvas.error.contains("both on GND"), "{}", canvas.error);
    canvas.connect(&mut g, "a.K", "a.K");
    assert_eq!(g, before);

    canvas.disconnect(&mut g, "uno.GND");
    assert!(on(&canvas, "GND").is_empty());
    assert_eq!(g["wires"].as_array().unwrap().len(), all["wires"].as_array().unwrap().len() - 3);
    // Signals lose their wires as before.
    canvas.disconnect(&mut g, "r1.1");
    assert!(!g["wires"].to_string().contains("r1.1"));
}

#[test]
fn a_copy_is_on_the_same_supplies() {
    let (mut canvas, mut g) = load(LEDS);
    canvas.select(Selection::from(["a".into(), "b".into()]));
    canvas.execute(&mut g, Command::Copy);
    canvas.execute(&mut g, Command::Paste);
    assert_eq!(on(&canvas, "GND").len(), 6);
    assert!(canvas.diagram.supplied.contains_key("D1.K") && canvas.diagram.supplied.contains_key("D2.K"));
    // Another board may have no such pin.
    canvas.copy.as_mut().unwrap().supplies.push(("a.A".into(), "5V"));
    let mut esp = json!({"version":2,"parts":{"uno":"ESP esp32"},"layout":{"uno":[0,0]},"wires":[]});
    let mut other = Canvas { copy: canvas.copy.take(), ..Canvas::load(&esp).unwrap() };
    other.execute(&mut esp, Command::Paste);
    assert_eq!((other.error.as_str(), on(&other, "GND").len()), ("", 3));
}

#[test]
fn pointing_at_a_symbol_lights_up_its_supply() {
    let (mut canvas, _) = load(LEDS);
    canvas.highlight = true;
    let at = canvas.diagram.marks["a.K"].area.center_bottom();
    assert_eq!(canvas.diagram.mark_at(at), Some("a.K"));
    assert_eq!(trace::wire_at(&canvas, at, 1.), Some("a.K"));
    let ctx = Context::default();
    let mut trace = trace::Trace::default();
    for step in 0..40 {
        let input = RawInput { time: Some(f64::from(step) / 20.), ..Default::default() };
        let _ = ctx.run(input, |ctx| trace.update(ctx, &canvas, Some(at), 1.));
    }
    let lit: Vec<_> = canvas.diagram.pins.keys().filter(|pin| trace.glow(pin) == 1.).collect();
    assert_eq!(lit, ["a.K", "b.K", "c.K", "uno.GND"]);
}

#[test]
fn both_supplies_of_a_board_stand_upright_beside_each_other() {
    let (canvas, _) = load(
        r#"{"version":2,"parts":{"uno":"Uno Rev3","a":"Resistor","b":"Resistor"},
        "layout":{"uno":[0,0],"a":[400,-100],"b":[400,100]},"wires":[["a.1","uno.5V"],["b.1","uno.3V3"]]}"#,
    );
    let [high, low] = ["uno.5V", "uno.3V3"].map(|pin| &canvas.diagram.marks[pin]);
    assert_eq!([high.dir, low.dir], [-Vec2::Y; 2]);
    let pin = canvas.diagram.pins["uno.3V3"];
    // Four steps away a wire can pass.
    assert!(low.area.expand(CLEAR).distance_to_pos(pin.0 + pin.1 * 4. * PITCH) > 0.);
}

#[test]
fn a_crowded_board_pin_on_a_supply_shows_its_wire() {
    let bare = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},
        "wires":[["uno.D9","uno.5V"],["uno.D13","uno.3V3"]]});
    let (canvas, _) = load(&bare.to_string());
    let d = &canvas.diagram;
    for pin in ["uno.D9", "uno.D13"] {
        let wired = d
            .wires
            .iter()
            .zip(&canvas.routes.paths)
            .any(|(pair, path)| pair.contains(&pin.into()) && path.len() > 1);
        assert!(d.marks.contains_key(pin) || wired, "{pin} looks unconnected");
    }
    // Only the supplies themselves have their name on the board.
    let mut crowded = false;
    for (x, y) in [(180, 0), (180, 20), (200, 20), (220, 40), (160, 40), (200, 60)] {
        let g = json!({"version":2,"parts":{"uno":"Uno Rev3","l":"LED"},"layout":{"uno":[0,0],"l":[x,y]},
            "wires":[["uno.D2","uno.GND"],["l.K","uno.GND"],["l.A","uno.D3"]]});
        let (canvas, _) = load(&g.to_string());
        let d = &canvas.diagram;
        for pin in ["uno.D2", "l.K"].into_iter().filter(|pin| !d.marks.contains_key(*pin)) {
            crowded = true;
            let shown = (0..d.wires.len()).any(|i| !d.hidden.contains(&i) && d.wires[i].contains(&pin.into()));
            assert!(shown, "{pin} with the LED at {x}, {y}");
        }
    }
    assert!(crowded);
}

#[test]
fn a_ground_symbol_of_the_user_stays_as_it_is() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","a":"LED","G":"Ground"},
        "layout":{"uno":[0,0],"a":[300,0],"G":[300,140]},"wires":[["G.GND","a.K"]]});
    let (mut canvas, mut g) = load(&g.to_string());
    let before = g.clone();
    canvas.connect(&mut g, "a.K", "G.GND");
    assert_eq!(g["wires"], json!([]));
    canvas.connect(&mut g, "a.K", "G.GND");
    assert_eq!(g["wires"], before["wires"]);
    canvas.select(Selection::from(["a".into()]));
    canvas.execute(&mut g, Command::Delete);
    assert_eq!(g["wires"], json!([]));
}

#[test]
fn a_supply_pin_without_room_lights_up_too() {
    let (mut canvas, _) = load(LEDS);
    canvas.diagram.marks.remove("uno.GND");
    canvas.highlight = true;
    let ctx = Context::default();
    let mut trace = trace::Trace::default();
    let at = canvas.diagram.marks["a.K"].area.center_bottom();
    for step in 0..40 {
        let input = RawInput { time: Some(f64::from(step) / 20.), ..Default::default() };
        let _ = ctx.run(input, |ctx| trace.update(ctx, &canvas, Some(at), 1.));
    }
    assert_eq!(trace.glow("uno.GND"), 1.);
}
