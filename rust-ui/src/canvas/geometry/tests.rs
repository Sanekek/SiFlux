use super::*;

#[test]
fn a_value_is_below_the_name_beside_a_part_and_after_it_above_one() {
    for angle in [0, 90, 180, 270] {
        let g = serde_json::json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED"},
            "layout":{"uno":[0,0],"R1":[400,40],"LED1":[700,40]},"rotations":{"R1":angle,"LED1":angle},"wires":[]});
        let canvas = super::super::Canvas::load(&g).unwrap();
        let part = &canvas.diagram.parts["R1"];
        assert!(part.label.contains_rect(part.name) && part.label.contains_rect(part.value));
        assert!(!part.name.shrink(0.1).intersects(part.value));
        if angle % 180 == 0 {
            assert_eq!(part.name.top(), part.value.top());
        } else {
            assert_eq!(part.name.bottom(), part.value.top());
            assert_eq!(part.value.top(), part.mid.y);
            let edges = |r: Rect| if angle == 90 { r.left() } else { r.right() };
            assert_eq!(edges(part.name), edges(part.value));
            assert_eq!(angle == 90, part.name.left() > part.mid.x);
            assert!(part.names().all(|name| !name.intersects(part.label)));
            assert_eq!(canvas.diagram.parts["LED1"].name.center().y, part.mid.y, "one line is in the middle");
        }
    }
}

#[test]
fn rgb_reference() {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::super::Canvas::load(&graph).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}

    // Compact Uno in fixtures/multi.json, successive elbow coordinates along alternating axes.
    // Symbols replace the wires without a path.
    let expected: &[Option<&[f32]>] = &[
        Some(&[48., 108., 174., 420.]),
        Some(&[48., 108., 174., 100.]),
        None,
        None,
        Some(&[157., 120.]),
        Some(&[]),
        None,
        Some(&[48., 234.5, 191., 160.]),
        None,
        Some(&[610., 248., 448., 220.]),
        None,
        None,
        Some(&[440.5, 120.]),
        Some(&[]),
        Some(&[552., 108., 420.5, 100.]),
        Some(&[208., 140.]),
        None,
    ];
    assert_eq!(canvas.routes.paths.len(), expected.len());
    for (i, steps) in expected.iter().enumerate() {
        let [a, b] = &canvas.diagram.wires[i];
        let Some(steps) = steps else {
            assert!(canvas.routes.paths[i].is_empty(), "{a} to {b}");
            continue;
        };
        let mut at = canvas.diagram.pins[a].0;
        let mut points = vec![at];
        for (k, &v) in steps.iter().enumerate() {
            at[k % 2] = v;
            points.push(at);
        }
        points.push(canvas.diagram.pins[b].0);
        assert_eq!(canvas.routes.paths[i], points, "{a} to {b}");
    }
    assert_eq!(canvas.routes.branches, [("a.A".to_owned(), pos2(174., 108.))]);
}

#[test]
fn rgb_crossings_are_straight_and_clear_of_bends() {
    use crate::canvas::route::PITCH;
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::super::Canvas::load(&graph).unwrap();
    let d = &canvas.diagram;
    let routes = &mut canvas.routes;
    while routes.advance(d) {}

    let mut crossings = BTreeSet::new();
    for (i, pair) in d.wires.iter().enumerate() {
        for j in 0..i {
            if pair.iter().any(|pin| d.wires[j].contains(pin)) {
                continue;
            }
            let mut count = 0;
            for a in routes.paths[i].windows(2) {
                for b in routes.paths[j].windows(2) {
                    let first = Rect::from_two_pos(a[0], a[1]);
                    let second = Rect::from_two_pos(b[0], b[1]);
                    if first.intersects(second) {
                        assert_ne!(first.width() == 0., second.width() == 0.);
                        let at = first.intersect(second).min;
                        for point in a.iter().chain(b) {
                            assert!(point.distance(at) >= PITCH, "{pair:?} and {:?} at {at:?}", d.wires[j]);
                        }
                        assert!(routes.branches.iter().all(|(_, p)| p.distance(at) >= PITCH));
                        crossings.insert((at.x.to_bits(), at.y.to_bits()));
                        count += 1;
                    }
                }
            }
            assert!(count <= 1, "{pair:?} and {:?} cross twice", d.wires[j]);
        }
    }
    assert_eq!(crossings.len(), 4);
}

#[test]
fn moving_the_whole_design_and_adding_a_clear_part_preserve_routes() {
    let mut graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::super::Canvas::load(&graph).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}
    let before = canvas.routes.paths.clone();
    canvas.execute(&mut graph, super::super::Command::SelectAll);
    let start = canvas.diagram.parts["r1"].mid;
    canvas.free = true;
    canvas.gesture = Some(super::super::Gesture::Move { start, anchor: start, turns: 0 });
    let shift = vec2(-13., 21.);
    canvas.drag(&mut graph, start + shift, false);
    canvas.drag(&mut graph, start + shift, true);
    let mut next = graph.clone();
    canvas.add(&mut next, "Capacitor", None, vec2(1400., 890.), 0);
    canvas.apply(&mut graph, &next, true).unwrap();
    assert!(!canvas.routes.advance(&canvas.diagram), "nothing is laid again");
    for (i, path) in before.iter().enumerate() {
        let translated: Vec<_> = path.iter().map(|&p| p + shift).collect();
        assert_eq!(canvas.routes.paths[i], translated);
    }
}

#[test]
fn board_pin_targets_are_distinct_and_inside_the_rotated_board() {
    let mut g = crate::project::Project::new("Circuit").graph.unwrap();
    for (id, count) in [
        ("uno", 20),
        ("nano168", 20),
        ("mega2560", 70),
        ("micro", 24),
        ("esp32", 35),
        ("esp32s2", 43),
        ("esp32s3", 45),
        ("esp32c3", 22),
        ("esp32c6", 31),
        ("xiao-s3", 11),
        ("nano-esp32", 22),
        ("nodemcu", 11),
        ("esp8266", 11),
    ] {
        g.as_object_mut().unwrap().remove("board_slots");
        g["parts"]["uno"] = serde_json::json!(embedded_lab::desktop::wiring_kind(id));
        // Explicitly expose every GPIO, including digital aliases, for this dense layout test.
        let prefix = embedded_lab::desktop::family(id).unwrap().pin_prefix();
        let mut map = super::super::board::Slots::new();
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&g).unwrap()).unwrap();
        for (i, label) in info["pins"]["uno"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with(prefix))
            .enumerate()
        {
            map.insert(label.into(), (1 + i / 2) as i8 * if i % 2 == 0 { 1 } else { -1 });
        }
        g["board_slots"] = serde_json::json!(map);
        for angle in [0, 90, 180, 270] {
            g["rotations"] = serde_json::json!({"uno":angle});
            let canvas = super::super::Canvas::load(&g).unwrap();
            let diagram = &canvas.diagram;
            let prefix = format!("uno.{prefix}");
            let names: Vec<_> = diagram.pins.keys().filter(|name| name.starts_with(&prefix)).cloned().collect();
            assert_eq!(names.len(), count);
            for name in names {
                let pt = diagram.pins[&name].0;
                assert!(diagram.parts["uno"].bounds.contains(pt));
                assert_eq!(diagram.hit(pt), Some(name));
            }
        }
    }
}

#[test]
fn drag_preview_keeps_unaffected_wires_and_tracks_crossings() {
    let g = serde_json::json!({"version":2,
        "parts":{"uno":"Uno Rev3","r1":"Resistor","a":"LED","r2":"Resistor","b":"LED"},
        "layout":{"uno":[0,0],"r1":[300,-120],"a":[460,-120],"r2":[300,120],"b":[460,120]},
        "wires":[["uno.D2","r1.1"],["r1.2","a.A"],["a.K","uno.GND"],["uno.D3","r2.1"],["r2.2","b.A"],["b.K","uno.GND"]]});
    let mut canvas = super::super::Canvas::load(&g).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}
    assert_eq!(canvas.routes.crosses.len(), canvas.diagram.wires.len());
    assert!(canvas.routes.crosses.iter().all(|&c| !c), "parallel non-crossing wires need no crossing halo");

    let untouched = canvas.diagram.wires.iter().position(|w| w.contains(&"r2.2".into())).unwrap();
    let before = canvas.routes.paths[untouched].clone();
    let mut moved_g = g.clone();
    moved_g["layout"]["r1"] = serde_json::json!([340, -120]);
    let next_d = canvas.diagram.moved(&moved_g, &canvas.info, &BTreeSet::from(["r1".into()]));
    let mut preview = canvas.routes.next(&canvas.diagram, &next_d, true);
    assert_eq!(preview.paths[untouched], before, "unaffected wire stays routed immediately");
    while preview.advance(&next_d) {}
    assert_eq!(preview.paths[untouched], before);
    let moved_wire = next_d.wires.iter().position(|w| w.contains(&"r1.1".into())).unwrap();
    let [a, b] = &next_d.wires[moved_wire];
    assert_eq!(
        (preview.paths[moved_wire].first().copied(), preview.paths[moved_wire].last().copied()),
        (Some(next_d.pins[a].0), Some(next_d.pins[b].0))
    );
    assert!(preview.is_preview());

    // Dropping a dragged part keeps what the preview showed.
    let mut g_drop = g.clone();
    let start = canvas.diagram.parts["r1"].mid;
    canvas.gesture = Some(super::super::Gesture::Move { start, anchor: start, turns: 0 });
    canvas.select(super::super::Selection::from(["r1".into()]));
    canvas.drag(&mut g_drop, start + vec2(40., 0.), false);
    let super::super::apart::Preview { diagram: d, routes: preview, .. } = canvas.preview.as_mut().unwrap();
    assert!(preview.is_preview());
    while preview.advance(d) {}
    let shown = preview.paths.clone();
    canvas.drag(&mut g_drop, start + vec2(40., 0.), true);
    assert!(canvas.preview.is_none());
    assert!(!canvas.routes.is_preview());
    assert_eq!(canvas.routes.paths, shown, "never blank");
    while canvas.routes.advance(&canvas.diagram) {}
    assert_eq!(canvas.routes.paths, shown);
}
