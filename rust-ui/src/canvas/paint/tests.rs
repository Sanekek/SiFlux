use super::*;

#[test]
fn signal_colors_follow_branches_and_survive_unrelated_edits() {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let canvas = Canvas::load(&graph).unwrap();
    let colors = &canvas.colors;
    let color = |pin| colors.preview(pin, None);
    assert_eq!(color("uno.D2"), color("pull.2"));
    assert_ne!(color("uno.D2"), color("uno.D3"));
    assert_eq!(color("a.B"), rgb(0x70767d));
    assert_eq!(color("pull.1"), rgb(0xff5050));

    let first = WireColors::default().updated(&json!({"nets":[["z.1", "uno.D3"]]}));
    let next = first.updated(&json!({"nets":[["a.1", "uno.D2"], ["z.1", "uno.D3"]]}));
    assert_eq!(first.preview("uno.D3", None), next.preview("uno.D3", None));
    assert_eq!(first.preview("a.1", None), next.preview("uno.D2", None));
    let joined = next.updated(&json!({"nets":[["a.1", "uno.D2", "z.1", "uno.D3"]]}));
    assert_eq!(next.preview("uno.D2", Some("z.1")), joined.preview("a.1", None));
    let split = joined.updated(&json!({"nets":[["a.1", "uno.D2"], ["z.1", "uno.D3"]]}));
    assert_ne!(split.preview("a.1", None), split.preview("z.1", None));
}

#[test]
fn a_signal_keeps_its_color_through_resistors_but_not_to_another_board_pin() {
    let colors = |nets: Value, kinds: &[(&str, &str)]| {
        let components: serde_json::Map<_, _> =
            kinds.iter().map(|(id, kind)| ((*id).to_owned(), json!({"kind":kind}))).collect();
        WireColors::default().updated(&json!({"nets":nets,"components":components}))
    };
    let c = colors(
        json!([
            ["led.A", "r.2"],
            ["f.1", "r.1"],
            ["f.2", "uno.D2"],
            ["led.K", "uno.GND"],
            ["c.1", "uno.D3"],
            ["c.2", "x.A"]
        ]),
        &[("r", "Resistor"), ("f", "Fuse"), ("c", "Capacitor")],
    );
    assert_eq!(c.of("led.A"), c.of("uno.D2"));
    assert_eq!(c.of("r.1"), c.of("uno.D2"));
    assert_ne!(c.of("c.1"), c.of("c.2"));

    // A pull-up keeps red on one side and the signal on the other.
    let c = colors(json!([["r.1", "uno.5V"], ["r.2", "uno.D2"]]), &[("r", "Resistor")]);
    assert_eq!(c.of("r.1"), Some(Net::Power.color()));
    assert_ne!(c.of("r.2"), c.of("r.1"));

    // Between two signals is a third one, whatever the names are.
    for middle in ["a.1", "z.1"] {
        let nets = json!([[middle, "r.2", "s.2"], ["r.1", "uno.D2"], ["s.1", "uno.D3"]]);
        let c = colors(nets, &[("r", "Resistor"), ("s", "Resistor")]);
        let [a, b, between] = ["uno.D2", "uno.D3", middle].map(|pin| c.of(pin).unwrap());
        assert!(a != b && a != between && b != between);
    }
    let c = colors(json!([["r.1", "uno.D2"], ["r.2", "uno.D3"]]), &[("r", "Resistor")]);
    assert_ne!(c.of("uno.D2"), c.of("uno.D3"));

    // A second board pin on the far side takes no color from the first.
    let before = colors(json!([["led.A", "r.2"], ["r.1", "uno.D2"]]), &[("r", "Resistor")]);
    let after = before.updated(&json!({"nets":[["led.A", "r.2", "uno.D3"], ["r.1", "uno.D2"]],
        "components":{"r":{"kind":"Resistor"}}}));
    assert_eq!(before.of("uno.D2"), after.of("uno.D2"));
    assert_ne!(after.of("uno.D2"), after.of("uno.D3"));

    // No board pin at all.
    let c = colors(json!([["r.1", "x.A"], ["r.2", "y.A"]]), &[("r", "Resistor")]);
    assert_eq!(c.of("x.A"), c.of("y.A"));
}

#[test]
fn selected_parts_have_a_frame_each_and_one_around_them() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","R2":"Resistor","R3":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40],"R2":[400,2000],"R3":[600,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    // R2 is out of sight.
    let view = View { bounds: Rect::from_min_size(Pos2::ZERO, vec2(900., 600.)), z: 1., zero: Pos2::ZERO };
    let frames = |c: &Canvas| -> Vec<_> {
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let shapes = output.shapes.into_iter().filter_map(|s| match s.shape {
            Shape::Rect(r) if r.stroke.color == SELECTED || r.stroke.color == SELECTED.gamma_multiply(0.35) => {
                Some(r)
            }
            _ => None,
        });
        shapes.map(|r| (r.rect, r.fill.a() > 0)).collect()
    };
    assert_eq!(frames(&c), []);
    c.select(Selection::from(["R1".into()]));
    assert_eq!(frames(&c), [(frame(&c.diagram.parts["R1"]), true)]);
    c.select(Selection::from(["R1".into(), "R2".into()]));
    let [one, (all, false)] = frames(&c)[..] else { panic!("{:?}", frames(&c)) };
    assert_eq!(one, (frame(&c.diagram.parts["R1"]), true));
    assert!(["R1", "R2"].iter().all(|id| all.contains_rect(c.diagram.parts[*id].body())));
    // The area that selects them is enough while it is drawn.
    c.gesture = Some(Gesture::Box { start: Pos2::ZERO, base: Selection::new() });
    assert_eq!(frames(&c), [one]);
}

#[test]
fn only_a_part_that_a_click_would_select_is_outlined() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    let mut g = c.info["graph"].clone();
    let ctx = Context::default();
    let mut at = |c: &mut Canvas, pt: Pos2, locked: bool| {
        for _ in 0..2 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 800.))),
                events: vec![Event::PointerMoved(pt)],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .show(ctx, |ui| c.draw(ui, &mut g, Default::default(), locked, &mut Default::default()));
            });
        }
        c.pointed.clone()
    };
    at(&mut c, Pos2::ZERO, false);
    let [left, right] = ["R1.1", "R1.2"].map(|pin| c.test_pins[pin]);
    let middle = left + (right - left) / 2.;
    assert_eq!(at(&mut c, middle, false).as_deref(), Some("R1"));
    assert_eq!(at(&mut c, middle, true), None);
    assert_eq!(at(&mut c, left, false), None, "it starts a wire");
    assert_eq!(at(&mut c, middle + vec2(0., 150.), false), None);
    c.pending = Some("uno.D2".into());
    assert_eq!(at(&mut c, middle, false), None);
}

#[test]
fn pin_names_that_the_symbol_explains_show_only_up_close() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","d":"LED","r":"Resistor","b":"Battery","m":"LED matrix"},
        "layout":{"uno":[0,0],"d":[400,40],"r":[400,200],"b":[400,360],"m":[700,40]},"wires":[]});
    let c = Canvas::load(&g).unwrap();
    let shown = |z: f32| {
        let view = View { bounds: Rect::EVERYTHING, z, zero: Pos2::ZERO };
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let texts: BTreeSet<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        ["A", "K", "1", "2", "+", "DIN"].map(|name| texts.contains(name))
    };
    assert_eq!(shown(1.1), [false, false, false, false, true, true]);
    assert_eq!(shown(1.7), [true; 6]);
}

#[test]
fn supplies_of_the_board_are_brighter_than_its_other_pins() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[],
        "board_slots":{"5V":1,"3V3":2,"GND":3,"D2":4,"A0":5}});
    let c = Canvas::load(&g).unwrap();
    let output = Context::default().run(RawInput::default(), |ctx| {
        let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
        c.render(&ctx.debug_painter(), view, None, None, None);
    });
    let shown = |name: &str| {
        let mut texts = output.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Text(text) if text.galley.text() == name => Some(text.galley.job.sections[0].format.color),
            _ => None,
        });
        texts.next()
    };
    assert_eq!(["5V", "3V3", "GND", "D2", "A0"].map(shown), [NAME, NAME, NAME, PIN, PIN].map(Some));
}

#[test]
fn a_part_that_is_pointed_at_is_half_as_blue_as_a_selected_one() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    // More blue than red, in the name of the part and in its body.
    let blue = |c: &Canvas| {
        let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let more = |color: Color32| i32::from(color.b()) - i32::from(color.r());
        let (mut name, mut body) = (0, 0);
        for shape in output.shapes {
            match shape.shape {
                Shape::Text(text) if text.galley.text().starts_with("R1") => {
                    name = more(text.galley.job.sections[0].format.color)
                }
                Shape::Rect(r) if r.rect.center() == c.diagram.parts["R1"].mid && r.stroke.width > 2. => {
                    body = more(r.stroke.color)
                }
                _ => {}
            }
        }
        [name, body]
    };
    let plain = blue(&c);
    c.pointed = Some("R1".into());
    let pointed = blue(&c);
    c.select(Selection::from(["R1".into()]));
    let selected = blue(&c);
    assert!(
        (0..2).all(|i| plain[i] + 10 < pointed[i] && pointed[i] + 10 < selected[i]),
        "{plain:?} {pointed:?} {selected:?}"
    );
}

#[test]
fn a_part_over_others_is_drawn_where_it_lands_with_a_light_copy_at_the_pointer() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor"},
        "layout":{"uno":[0,0],"R1":[500,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
    // The names of resistors, the frames of selected parts and the frames of copies with their color.
    let drawn = |c: &Canvas| {
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let (mut names, mut frames, mut copies) = (vec![], vec![], vec![]);
        for shape in output.shapes {
            match shape.shape {
                Shape::Text(text) if text.galley.text().starts_with('R') => {
                    names.push(text.galley.text()[..2].to_owned())
                }
                Shape::Rect(r) if r.stroke.color == SELECTED => frames.push(r.rect),
                Shape::Rect(r) if r.stroke.width == 1. && r.fill.a() == 0 => {
                    copies.push((r.rect, r.stroke.color.r() > r.stroke.color.b()))
                }
                _ => {}
            }
        }
        (names, frames, copies)
    };
    c.select(Selection::from(["R1".into()]));
    let over = c.diagram.parts["uno"].mid - c.diagram.parts["R1"].mid;
    c.preview_drag(&g, (over, 0));
    let shown = c.preview.as_ref().unwrap();
    let (lands, held) = (frame(&shown.diagram.parts["R1"]), frame(&shown.held[0].1));
    assert_eq!(drawn(&c), (vec!["R1".into()], vec![lands], vec![(held, false)]));
    // Without room it stays, and the copy is red.
    let stays = frame(&c.diagram.parts["R1"]);
    let shown = c.preview.as_mut().unwrap();
    (shown.landing, shown.diagram) = (None, c.diagram.clone());
    assert_eq!(drawn(&c), (vec!["R1".into()], vec![stays], vec![(held, true)]));

    // A new part does the same, and only it looks selected.
    c.preview = None;
    let part = c.sample("Resistor", None, 0, "R2");
    let (at, landing) = (c.diagram.parts["uno"].mid.to_vec2(), vec2(500., 300.));
    let [lands, held] = [landing, at].map(|at| frame(&part.as_ref().unwrap().2).translate(at));
    let new = Placement {
        kind: "Resistor".into(),
        value: None,
        angle: 0,
        drag: false,
        slot: None,
        last: None,
        part,
        aim: Some((at, Some(landing))),
    };
    c.placement = Some(new);
    assert_eq!(drawn(&c), (vec!["R1".into(), "R2".into()], vec![lands], vec![(held, false)]));
    c.placement.as_mut().unwrap().aim = Some((at, None));
    assert_eq!(drawn(&c), (vec!["R1".into()], vec![], vec![(held, true)]));
}

#[test]
fn a_part_without_any_wire_is_dim_until_someone_turns_to_it() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","R2":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40],"R2":[400,200]},"wires":[["uno.D2","R2.1"]]});
    let mut c = Canvas::load(&g).unwrap();
    // The color of each name, and those of a name and a value before they are dimmed.
    let names = |c: &Canvas| {
        let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let texts = output.shapes.into_iter().filter_map(|s| match s.shape {
            Shape::Text(text) if text.galley.text().starts_with('R') => {
                let colors: Vec<_> = text.galley.job.sections.iter().map(|part| part.format.color).collect();
                Some((text.galley.text()[..2].to_owned(), (text.fallback_color, colors)))
            }
            // Nothing shows through the rings of the pins.
            Shape::Circle(ring) if c.pending.is_none() => {
                assert_eq!((ring.fill.a(), ring.stroke.color.a() % 255), (255, 0));
                None
            }
            _ => None,
        });
        texts.collect::<BTreeMap<_, _>>()
    };
    let shown = names(&c);
    assert_eq!(shown["R1"].0, dulled(NAME, LOOSE));
    assert_eq!(shown["R2"], (NAME, vec![NAME, DETAIL]), "one wire is enough");
    c.pointed = Some("R1".into());
    let half = NAME.lerp_to_gamma(SELECTED_INK, 0.5);
    assert_eq!(names(&c)["R1"].0, dulled(half, (LOOSE + 1.) / 2.));
    c.pointed = None;
    c.pending = Some("R1.2".into());
    assert_eq!(names(&c)["R1"].0, NAME);
    c.pending = None;
    c.select(Selection::from(["R1".into()]));
    assert_eq!(names(&c)["R1"].0, SELECTED_INK);
}

#[test]
fn both_names_of_board_pins_have_room_at_every_zoom() {
    let g = json!({"version":2,"parts":{"uno":"ESP nodemcu"},"layout":{"uno":[0,0]},"wires":[],
        "board_slots":{"GPIO16":1,"GPIO5":2,"GPIO4":3,"GPIO14":-1,"GPIO12":-2,"GPIO13":-3}});
    let c = Canvas::load(&g).unwrap();
    let mut both = vec![];
    // Further away, no pin has a name.
    for zoom in 22..80 {
        let z = zoom as f32 / 50.;
        let view = View { bounds: Rect::EVERYTHING, z, zero: Pos2::ZERO };
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let names: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().contains("GPIO") || t.galley.text().starts_with('D') => {
                    Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                }
                _ => None,
            })
            .collect();
        assert!(names.len() >= 6, "{names:?}");
        for (i, (name, area)) in names.iter().enumerate() {
            for (other, rect) in &names[..i] {
                // Names in rows below each other may touch, those beside each other must not.
                let beside = (area.center().y - rect.center().y).abs() < 2.;
                assert!(!beside || !area.intersects(*rect), "{name} and {other} at {z}");
            }
        }
        both.push(names.iter().all(|(name, _)| name.contains("GPIO")));
    }
    assert!(!both[0] && both[8..].iter().all(|both| *both), "{both:?}");
}
