use super::*;

fn fixture() -> Canvas {
    let mut c = Canvas::default();
    for (id, x, y) in [("a", 0., 0.), ("b", 100., 0.), ("c", 40., 60.), ("d", 70., -50.), ("e", 70., 50.)] {
        c.diagram.pins.insert(id.into(), (pos2(x, y), Vec2::ZERO));
    }
    c.diagram.wires = vec![["a", "b"], ["a", "c"], ["d", "e"]].into_iter().map(|p| p.map(String::from)).collect();
    c.routes.paths = vec![
        vec![pos2(0., 0.), pos2(100., 0.)],
        vec![pos2(0., 0.), pos2(40., 0.), pos2(40., 60.)],
        vec![pos2(70., -50.), pos2(70., 50.)],
    ];
    c.routes.branches.push(("a".into(), pos2(40., 0.)));
    c.info = json!({"nets":[["a", "b", "c"], ["d", "e"]]});
    c
}

#[test]
fn follows_branches_without_shortcuts_through_crossings() {
    let c = fixture();
    let at = |pt| Trace::build(&c, hit(&c, pt, 1.).unwrap(), pt);
    let t = Trace::build(&c, Target::Pin("b".into()), Pos2::ZERO);
    assert_eq!(t.branches["a"], [(pos2(40., 0.), 60., "a".to_owned())]);
    assert_eq!(t.pins["c"].distance, 120.);
    assert!(!t.wires.contains_key(&c.diagram.wires[2]) && t.wires.len() == 2);
    let t = at(pos2(20., 1.));
    assert_eq!(t.pins["a"].distance, 20.);
    assert_eq!(t.pins["c"].distance, 80.);
    assert_eq!(t.pins["b"].distance, 80.);
    let t = at(pos2(70., 0.));
    assert_eq!(t.pins.len(), 2);
    assert_eq!(t.pins["d"].distance, 50.);
    assert_eq!(t.pins["e"].distance, 50.);
}

fn rgb() -> Canvas {
    circuit(&crate::project::Project::new("RGB").graph.unwrap())
}

fn circuit(graph: &Value) -> Canvas {
    let mut c = Canvas::load(graph).unwrap();
    while c.routes.advance(&c.diagram) {}
    c.highlight = true;
    c
}

const FRAME: f64 = 1. / 144.;

/// One frame at this time.
fn frame(trace: &mut Trace, c: &Canvas, time: f64, pt: Option<Pos2>) {
    let input = RawInput { time: Some(time), ..Default::default() };
    let _ = Context::default().run(input, |ctx| trace.update(ctx, c, pt, 1.));
}

/// Goes on for some seconds with the pointer at one place.
fn stay(trace: &mut Trace, c: &Canvas, time: &mut f64, seconds: f64, pt: Option<Pos2>) {
    for _ in 0..(seconds / FRAME).round() as usize {
        *time += FRAME;
        frame(trace, c, *time, pt);
    }
}

fn settled(c: &Canvas, pt: Option<Pos2>) -> Trace {
    let mut trace = Trace::default();
    stay(&mut trace, c, &mut 0., 1., pt);
    assert!(trace.last.is_none(), "it comes to rest");
    trace
}

/// What stays lit at this place: the parts, and the pins.
fn lit(c: &Canvas, pt: Pos2) -> (Vec<String>, Vec<String>) {
    let trace = settled(c, Some(pt));
    assert_eq!((trace.shade(), trace.waves.len()), (1., 1));
    let wave = trace.current().unwrap();
    assert!(wave.pins.keys().all(|pin| trace.glow(pin) == 1. && trace.shade_of_pin(pin) == 0.));
    assert!(wave.parts.keys().all(|part| trace.shade_of(part) == 0.));
    (wave.parts.keys().cloned().collect(), wave.pins.keys().cloned().collect())
}

/// Two LEDs with resistors, a button with a pull-up and a part without wires.
fn leds() -> Canvas {
    circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","a":"LED","s":"Resistor","b":"LED",
        "up":"Resistor","key":"Pushbutton","lone":"LED","G":"Ground"},
        "layout":{"uno":[0,0],"r":[300,-200],"a":[460,-200],"s":[300,-60],"b":[460,-60],
            "up":[300,80],"key":[460,80],"lone":[300,220],"G":[460,220]},
        "wires":[["uno.D2","r.1"],["r.2","a.A"],["a.K","uno.GND"],["uno.D3","s.1"],["s.2","b.A"],
            ["b.K","uno.GND"],["up.1","uno.5V"],["up.2","uno.D4"],["key.A","uno.D4"],["key.B","uno.GND"],
            ["G.GND","uno.GND"]]}))
}

#[test]
fn parts_in_the_dark_are_darker_but_solid() {
    let mut c = leds();
    c.trace = settled(&c, Some(c.diagram.parts["a"].mid));
    let view = paint::View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
    let output = Context::default().run(RawInput::default(), |ctx| {
        c.render(&ctx.debug_painter(), view, None, None, None);
    });
    let mut inks = BTreeMap::new();
    for shape in output.shapes {
        match shape.shape {
            Shape::Text(text) => {
                inks.insert(text.galley.text().to_owned(), text.fallback_color);
            }
            Shape::LineSegment { stroke, .. } => assert_eq!(stroke.color.a(), 255),
            Shape::Circle(dot) if dot.fill != Color32::TRANSPARENT && dot.radius < 4. => {
                assert_eq!(dot.fill.a(), 255)
            }
            _ => {}
        }
    }
    assert_eq!((inks["a"], inks["D2"]), (NAME, PIN));
    for (name, light) in [("b", NAME), ("D3", PIN)] {
        assert!(inks[name].is_opaque() && inks[name].r() < light.r() / 3, "{name} {:?}", inks[name]);
    }
}

#[test]
fn a_part_a_pin_and_a_wire_show_only_what_they_are_connected_to() {
    let c = leds();
    let own = |parts: &[&str], pins: &[&str]| {
        (parts.iter().map(|s| s.to_string()).collect(), pins.iter().map(|s| s.to_string()).collect())
    };
    let mid = |id: &str| c.diagram.parts[id].mid;
    let pin = |id: &str| c.diagram.pins[id].0;
    let first = own(&["a", "r", "uno"], &["a.A", "r.1", "r.2", "uno.D2"]);
    assert_eq!(lit(&c, mid("r")), first);
    for id in ["uno.D2", "r.1", "r.2", "a.A"] {
        assert_eq!(lit(&c, pin(id)), first, "{id}");
    }
    let wire = c.diagram.wires.iter().position(|pair| pair.contains(&"a.A".into())).unwrap();
    let on = c.routes.paths[wire].windows(2).map(|s| s[0].lerp(s[1], 0.5));
    let on = on.into_iter().find(|pt| wire_at(&c, *pt, 1.).is_some()).unwrap();
    assert_eq!(lit(&c, on), first);
    // A part has its own symbol, not everything on that supply.
    assert_eq!(lit(&c, mid("a")), own(&["a", "r", "uno"], &["a.A", "a.K", "r.1", "r.2", "uno.D2"]));
    // The resistor of a signal leads to its supply.
    let pulled = own(&["key", "uno", "up"], &["key.A", "uno.D4", "up.1", "up.2"]);
    assert_eq!(lit(&c, pin("uno.D4")), pulled);
    // The symbol, a pin on it and the ground part of the user show the whole supply.
    let ground = own(&["G", "a", "b", "key", "uno"], &["G.GND", "a.K", "b.K", "key.B", "uno.GND"]);
    let symbol = c.diagram.marks["a.K"].area.center_bottom();
    for at in [symbol, pin("b.K"), pin("uno.GND"), mid("G")] {
        assert_eq!(lit(&c, at), ground);
    }
    assert_eq!(lit(&c, mid("lone")), own(&["lone"], &["lone.A", "lone.K"]));
    let (parts, pins) = lit(&c, c.diagram.parts["uno"].bounds.center());
    assert_eq!(
        parts,
        ["a", "key", "r", "s", "b", "uno", "up"]
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
    assert!(!pins.contains(&"a.K".into()) && pins.contains(&"uno.GND".into()));
}

#[test]
fn a_supply_without_room_for_a_symbol_shows_its_wire() {
    let mut c = leds();
    let wire = c.diagram.wires.iter().position(|pair| pair.contains(&"a.K".into())).unwrap();
    c.diagram.marks.remove("a.K");
    c.routes.paths[wire] = vec![c.diagram.pins["a.K"].0, c.diagram.pins["uno.GND"].0];
    let (_, pins) = lit(&c, c.diagram.parts["a"].mid);
    assert!(pins.contains(&"uno.GND".into()) && !pins.contains(&"b.K".into()), "{pins:?}");

    // The same holds behind a resistor when its supply pin has no symbol.
    let supply = c.diagram.wires.iter().position(|pair| pair.contains(&"up.1".into())).unwrap();
    c.diagram.marks.remove("up.1");
    c.routes.paths[supply] = vec![c.diagram.pins["up.1"].0, c.diagram.pins["uno.5V"].0];
    let (_, pins) = lit(&c, c.diagram.pins["uno.D4"].0);
    assert!(pins.contains(&"up.1".into()) && pins.contains(&"uno.5V".into()), "{pins:?}");

    // A multi-hop fallback follows drawn wires until a symbol or named rail.
    let mut chain = circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","a":"LED","b":"LED","c":"LED"},
        "layout":{"uno":[0,0],"a":[300,-120],"b":[300,0],"c":[300,120]},
        "wires":[["a.K","b.K"],["b.K","c.K"],["c.K","uno.GND"]]}));
    chain.diagram.marks.remove("a.K");
    chain.diagram.marks.remove("b.K");
    for (i, pair) in chain.diagram.wires.iter().enumerate() {
        if pair.contains(&"a.K".into()) || pair.contains(&"b.K".into()) {
            chain.routes.paths[i] = vec![chain.diagram.pins[&pair[0]].0, chain.diagram.pins[&pair[1]].0];
        }
    }
    let (_, pins) = lit(&chain, chain.diagram.parts["a"].mid);
    assert!(pins.contains(&"b.K".into()) && pins.contains(&"c.K".into()), "{pins:?}");
}

#[test]
fn nothing_lights_up_while_the_mode_is_off() {
    let mut c = leds();
    c.highlight = false;
    let wire = c.routes.paths.iter().find(|path| path.len() > 1).unwrap();
    let places = [
        c.diagram.parts["r"].mid,
        c.diagram.pins["uno.D2"].0,
        c.diagram.marks["a.K"].area.center_bottom(),
        wire[0].lerp(wire[1], 0.5),
    ];
    for pt in places {
        let trace = settled(&c, Some(pt));
        assert!(trace.waves.is_empty() && trace.shade() == 0. && trace.veil() == 0.);
    }
    c.select(Selection::from(["r".into()]));
    for menu in [CanvasMenu::Edit(Pos2::ZERO), CanvasMenu::Pin("uno.D2".into())] {
        c.menu = Some(menu);
        assert!(settled(&c, None).waves.is_empty());
    }
    // What the code points at still lights up, and nothing goes dark for it.
    c.menu = None;
    c.called = vec!["D2".into()];
    let trace = settled(&c, None);
    assert_eq!((trace.glow("uno.D2"), trace.veil(), trace.shade()), (1., 1., 0.));
    assert_eq!((trace.called("a"), trace.called("b")), (1., 0.));
    assert!(trace.calls("a") && !trace.calls("b"));
}

#[test]
fn a_menu_lights_up_every_selected_part() {
    let mut c = rgb();
    c.select(Selection::from(["pull".into(), "a".into()]));
    c.menu = Some(CanvasMenu::Edit(Pos2::ZERO));
    let trace = settled(&c, None);
    let pins = &trace.current().unwrap().pins;
    for pin in ["pull.1", "pull.2", "a.A", "a.B"] {
        assert_eq!(pins[pin].distance, 0., "{pin}");
    }
    assert!(pins.contains_key("uno.D2") && !pins.contains_key("uno.D3"));
}

/// Every light in the drawing.
fn lights(t: &Trace, c: &Canvas) -> Vec<(String, f32)> {
    let mut all = vec![("shade".into(), t.shade()), ("veil".into(), t.veil())];
    for id in c.diagram.parts.keys() {
        all.push((format!("dark {id}"), t.shade_of(id)));
        all.push((format!("called {id}"), t.called(id)));
    }
    for pin in c.diagram.pins.keys() {
        all.push((format!("dark {pin}"), t.shade_of_pin(pin)));
        all.push((format!("glow {pin}"), t.glow(pin)));
    }
    for (i, (pin, at)) in c.routes.branches.iter().enumerate() {
        all.push((format!("branch {i}"), t.glow_of_branch(pin, *at)));
    }
    for (pair, path) in c.diagram.wires.iter().zip(&c.routes.paths) {
        let lights = t.lights(pair, path);
        let glow = lights.last().map_or(0., |light| light.glow);
        all.push((format!("wire {pair:?}"), glow));
        // At a few places, so the way of the light counts too.
        for (k, s) in path.windows(2).enumerate() {
            let light = lights.iter().filter(|light| light.reaches(s[0].lerp(s[1], 0.5)));
            all.push((format!("place {pair:?} {k}"), light.map(|light| light.glow).fold(0., f32::max)));
        }
    }
    all
}

impl Light {
    fn reaches(&self, at: Pos2) -> bool {
        self.lines.iter().any(|[a, b]| Rect::from_two_pos(*a, *b).distance_to_pos(at) < 0.1)
    }

    fn length(&self) -> f32 {
        self.lines.iter().map(|[a, b]| a.distance(*b)).sum()
    }
}

fn rest(t: &mut Trace, time: f64) {
    let input = RawInput { time: Some(time), ..Default::default() };
    let _ = Context::default().run(input, |ctx| t.rest(ctx));
}

#[test]
fn no_light_ever_jumps_however_the_pointer_moves() {
    let mut c = leds();
    let mut places: Vec<_> = c.diagram.parts.values().map(|part| Some(part.mid)).collect();
    places.extend(c.diagram.pins.values().map(|(at, _)| Some(*at)));
    places.extend(c.diagram.marks.values().map(|mark| Some(mark.area.center())));
    places
        .extend(c.routes.paths.iter().filter(|path| path.len() > 1).map(|path| Some(path[0].lerp(path[1], 0.5))));
    places.extend([None; 12]);
    let mut seed = 7_u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % below
    };
    let ctx = Context::default();
    let (mut t, mut time) = (Trace::default(), 0.);
    let mut before = lights(&t, &c);
    for step in 0..150 {
        let pt = places[random(places.len())];
        match random(20) {
            0 | 5 => c.called = vec!["D3".into()],
            4 => c.called = vec!["D4".into(), "D3".into()],
            1 => c.called.clear(),
            2 => c.highlight = false,
            3 => t.changed(),
            _ => c.highlight = true,
        }
        let busy = random(10) == 0;
        for _ in 0..1 + random(60) {
            // Some frames are late.
            let dt = FRAME * if random(12) == 0 { 3. } else { 1. };
            time += dt;
            let input = RawInput { time: Some(time), ..Default::default() };
            if busy {
                let _ = ctx.run(input, |ctx| t.rest(ctx));
            } else {
                let _ = ctx.run(input, |ctx| t.update(ctx, &c, pt, 1.));
            }
            let after = lights(&t, &c);
            for ((name, was), (_, now)) in before.iter().zip(&after) {
                // The front of the light is an edge that runs along a wire. It may only switch light on.
                if name.starts_with("place") && now > was {
                    continue;
                }
                // The steepest part of the way up or down.
                // A pin comes up with its wave and as the light arrives.
                let pin = name.starts_with("glow") || name.starts_with("branch");
                let seconds = if pin { ARRIVE / 1.3 } else { GLOW[0] };
                let limit = 1.5 * dt as f32 / seconds + 0.02;
                assert!((now - was).abs() <= limit, "step {step}, {name} from {was} to {now}");
            }
            before = after;
        }
    }
    t.waves.iter().for_each(|wave| assert!(wave.age > 0. || t.lit));
    c.highlight = true;
    c.called.clear();
    stay(&mut t, &c, &mut time, 1., None);
    assert!(t.waves.is_empty() && t.shade() == 0. && t.last.is_none(), "nothing is left and nothing repaints");
}

#[test]
fn what_two_targets_share_stays_lit_between_them() {
    let c = leds();
    let (mut t, mut time) = (Trace::default(), 0.);
    stay(&mut t, &c, &mut time, 1., Some(c.diagram.parts["r"].mid));
    for pt in [c.diagram.pins["uno.D2"].0, c.diagram.parts["a"].mid, c.diagram.parts["r"].mid] {
        for _ in 0..15 {
            stay(&mut t, &c, &mut time, FRAME, Some(pt));
            assert_eq!((t.shade(), t.shade_of("a"), t.shade_of("r"), t.shade_of_pin("uno.D2")), (1., 0., 0., 0.));
            assert_eq!((t.glow("a.A"), t.glow("uno.D2")), (1., 1.));
            let i = c.diagram.wires.iter().position(|pair| pair.contains(&"a.A".into())).unwrap();
            let lights = t.lights(&c.diagram.wires[i], &c.routes.paths[i]);
            let full = c.routes.paths[i].windows(2).map(|s| s[0].distance(s[1])).sum::<f32>();
            assert!(lights.iter().any(|light| light.glow == 1. && (light.length() - full).abs() < 0.1));
        }
    }
}

#[test]
fn the_rest_goes_dark_without_a_flicker_between_parts() {
    let c = leds();
    let on = |id: &str| Some(c.diagram.parts[id].mid);
    let (mut t, mut time) = (Trace::default(), 0.);
    stay(&mut t, &c, &mut time, ENTER - 0.02, on("a"));
    assert!(t.waves.is_empty() && t.shade() == 0., "a pointer that only passes changes nothing");
    for _ in 0..144 {
        stay(&mut t, &c, &mut time, FRAME, on("a"));
        assert_eq!(t.shade_of("a"), 0., "what is lit never gets darker on the way");
    }
    assert_eq!((t.shade(), t.shade_of("b")), (1., 1.));

    // Over a gap and back.
    stay(&mut t, &c, &mut time, LEAVE - 0.03, None);
    stay(&mut t, &c, &mut time, 0.1, on("a"));
    assert_eq!((t.shade(), t.glow("a.A"), t.waves.len(), t.last), (1., 1., 1, None));

    // Over a gap to another part. The rest dips a little and turns around on arrival.
    stay(&mut t, &c, &mut time, 0.1, None);
    let mut shade = t.shade();
    assert!((0.6..1.).contains(&shade), "{shade}");
    for _ in 0..144 {
        stay(&mut t, &c, &mut time, FRAME, on("b"));
        assert!(t.shade() > shade || t.shade() == 1., "it does not wait for the next light");
        shade = t.shade();
    }
    assert_eq!((t.shade_of("a"), t.shade_of("b")), (1., 0.));

    // Back to a light that still fades: it turns around where it is.
    stay(&mut t, &c, &mut time, SWITCH + 0.05, on("a"));
    stay(&mut t, &c, &mut time, SWITCH + 0.02, on("b"));
    assert_eq!(t.waves.len(), 2);
    stay(&mut t, &c, &mut time, 1., on("b"));

    // Away from everything it ends, soon enough to feel like an answer to the pointer.
    stay(&mut t, &c, &mut time, 0.13, None);
    assert!((0.3..0.6).contains(&t.shade()) && t.shade_of("b") == 0.);
    stay(&mut t, &c, &mut time, 0.12, None);
    assert!(t.waves.is_empty() && t.shade() == 0. && t.last.is_none());
}

#[test]
fn leaving_a_part_for_a_called_pin_never_darkens_every_part() {
    let mut c = leds();
    c.called = vec!["D3".into()];
    let (mut t, mut time) = (Trace::default(), 0.);
    stay(&mut t, &c, &mut time, 1., Some(c.diagram.parts["a"].mid));
    assert_eq!((t.shade(), t.shade_of("a")), (1., 0.));
    for _ in 0..144 {
        stay(&mut t, &c, &mut time, FRAME, None);
        assert_eq!(t.shade_of("a"), 0.);
    }
    assert_eq!((t.veil(), t.shade()), (1., 0.));
    assert!(t.calls("b") && !t.calls("a"));
}

#[test]
fn a_wire_that_moves_keeps_the_same_share_of_its_light() {
    let mut c = leds();
    let (mut t, mut time) = (Trace::default(), 0.);
    stay(&mut t, &c, &mut time, ENTER + 0.1, Some(c.diagram.parts["r"].mid));
    let i = c.diagram.wires.iter().position(|pair| pair.contains(&"uno.D2".into())).unwrap();
    let share = |t: &Trace, c: &Canvas| {
        let path = &c.routes.paths[i];
        let light = t.lights(&c.diagram.wires[i], path).pop().unwrap();
        light.length() / path.windows(2).map(|s| s[0].distance(s[1])).sum::<f32>()
    };
    let before = share(&t, &c);
    assert!((0.05..0.95).contains(&before), "{before}");
    for pt in &mut c.routes.paths[i] {
        pt.x += 13.;
    }
    let end = *c.routes.paths[i].last().unwrap();
    c.routes.paths[i].push(end + vec2(0., 60.));
    assert!((share(&t, &c) - before).abs() < 0.01);
}

#[test]
fn a_part_stays_marked_when_the_code_points_at_its_other_pin() {
    let mut c = circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","key":"Pushbutton"},
        "layout":{"uno":[0,0],"key":[300,0]},"wires":[["key.A","uno.D2"],["key.B","uno.D3"]]}));
    c.called = vec!["D2".into()];
    let (mut t, mut time) = (Trace::default(), 0.);
    stay(&mut t, &c, &mut time, 1., None);
    c.called = vec!["D3".into()];
    for _ in 0..144 {
        stay(&mut t, &c, &mut time, FRAME, None);
        assert_eq!(t.called("key"), 1.);
    }
    assert_eq!((t.glow("uno.D2"), t.glow("uno.D3")), (0., 1.));
}

#[test]
fn light_goes_from_wire_to_wire_on_a_shared_line() {
    // All three wires go along the middle, and the first and last have no pin in common.
    let mut c = Canvas::default();
    for (id, x, y) in [("a", 20., -20.), ("b", 80., -20.), ("c", 20., 20.), ("d", 80., 20.)] {
        c.diagram.pins.insert(id.into(), (pos2(x, y), Vec2::ZERO));
    }
    let wires = [["a", "b"], ["b", "c"], ["c", "d"]];
    c.diagram.wires = wires.map(|pair| pair.map(String::from)).to_vec();
    let way = |pair: &[String; 2]| {
        let [a, b] = [&pair[0], &pair[1]].map(|pin| c.diagram.pins[pin].0);
        vec![a, pos2(a.x, 0.), pos2(b.x, 0.), b]
    };
    c.routes.paths = c.diagram.wires.iter().map(way).collect();
    c.routes.branches = [20., 80.].map(|x| ("a".to_owned(), pos2(x, 0.))).to_vec();
    c.info = json!({"nets": [["a", "b", "c", "d"]]});
    let wave = Trace::build(&c, Target::Wire(2), pos2(50., 1.));
    assert!(wave.pins.values().all(|pin| pin.distance == 50.) && wave.pins.len() == 4);
    assert!(wave.branches["a"].iter().all(|(_, distance, _)| *distance == 30.));
    // The light also gets on where a wire passes a junction, here in the middle of the first one.
    c.diagram.pins.insert("j".into(), (pos2(50., 0.), Vec2::ZERO));
    c.diagram.wires.push(["j".into(), "c".into()]);
    c.info = json!({"nets": [["a", "b", "c", "d", "j"]]});
    c.routes.paths.push(vec![pos2(50., 0.), pos2(20., 0.), pos2(20., 20.)]);
    let wave = Trace::build(&c, Target::Pin("j".into()), Pos2::ZERO);
    assert!(["a", "b", "c", "d"].iter().all(|pin| wave.pins[*pin].distance == 50.));
}

#[test]
fn a_dot_that_the_light_does_not_reach_stays_dark() {
    let mut c = fixture();
    c.routes.branches.push(("a".into(), pos2(300., 300.)));
    c.highlight = true;
    let t = settled(&c, Some(c.diagram.pins["b"].0));
    assert_eq!((t.glow_of_branch("a", pos2(40., 0.)), t.glow_of_branch("a", pos2(300., 300.))), (1., 0.));
}

#[test]
fn dragging_and_changes_let_the_light_fade() {
    let mut c = leds();
    let mut time = 0.;
    let mut t = Trace::default();
    stay(&mut t, &c, &mut time, 1., Some(c.diagram.parts["r"].mid));
    // Another circuit, with the wires in another order and one of them moved.
    t.changed();
    c.diagram.wires.reverse();
    c.routes.paths.reverse();
    let i = c.diagram.wires.iter().position(|pair| pair.contains(&"uno.D2".into())).unwrap();
    c.routes.paths[i][0] += vec2(20., 0.);
    assert_eq!(t.lights(&c.diagram.wires[i], &c.routes.paths[i]).len(), 1);
    let mut shade = t.shade();
    for _ in 0..144 {
        time += FRAME;
        rest(&mut t, time);
        assert!(shade - t.shade() < 0.06 && t.shade() <= shade);
        shade = t.shade();
    }
    assert!(t.waves.is_empty() && shade == 0.);
}
