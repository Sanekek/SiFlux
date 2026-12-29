use super::*;

fn canvas(parts: &[(&str, &str, [i32; 2])]) -> (Canvas, Value) {
    let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[]});
    for (id, kind, at) in parts {
        (g["parts"][id], g["layout"][id]) = (json!(kind), json!(at));
    }
    (Canvas::load(&g).unwrap(), g)
}

/// The pairs of parts without a gap.
fn stacked(c: &Canvas) -> Vec<(&str, &str)> {
    let parts: Vec<_> = c.diagram.parts.iter().map(|(id, part)| (id.as_str(), areas(id, part))).collect();
    let pairs = parts.iter().enumerate().flat_map(|(i, a)| parts[..i].iter().map(move |b| (a, b)));
    pairs.filter(|(a, b)| blocks(&a.1, &b.1, Vec2::ZERO)).map(|(a, b)| (a.0, b.0)).collect()
}

fn hold(c: &mut Canvas, id: &str) -> Pos2 {
    let start = c.diagram.parts[id].mid;
    if !c.selected.contains(id) {
        c.select(Selection::from([id.to_owned()]));
    }
    c.gesture = Some(Gesture::Move { start, anchor: start, turns: 0 });
    start
}

#[test]
fn a_part_over_another_one_lands_beside_it() {
    let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60])]);
    let (original, board) = (g.clone(), c.diagram.parts["uno"].clone());
    hold(&mut c, "R1");
    c.drag(&mut g, board.mid + vec2(80., -10.), false);
    let shown = c.preview.as_ref().unwrap();
    let ghost = shown.diagram.parts["R1"].mid;
    assert!(shown.held[0].1.mid.distance(board.mid + vec2(80., -10.)) < 15., "it is at the pointer");
    assert!(ghost.x > board.bounds.right() && ghost.x < board.bounds.right() + 100., "{ghost}");
    assert_eq!(g, original);
    c.drag(&mut g, board.mid + vec2(80., -10.), true);
    assert_eq!(c.diagram.parts["R1"].mid, ghost);
    assert_eq!((stacked(&c), c.undo.len()), (vec![], 1));
    c.execute(&mut g, Command::Undo);
    assert_eq!(g, original);
    // On a free place nothing is held.
    hold(&mut c, "R1");
    c.drag(&mut g, pos2(600., 300.), false);
    assert!(c.preview.as_ref().unwrap().held.is_empty());
}

#[test]
fn the_landing_place_changes_sides_once_on_the_way_over_a_board() {
    for free in [false, true] {
        let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60])]);
        c.free = free;
        let board = c.diagram.parts["uno"].bounds;
        hold(&mut c, "R1");
        let (mut last, mut jumps) = (None::<Pos2>, 0);
        // A shaking hand goes back and forth on its way.
        for x in (0..400).flat_map(|x| [x as f32, x as f32 + 14.]) {
            c.drag(&mut g, pos2(board.right() + 90. - x, board.center().y), false);
            let at = c.preview.as_ref().unwrap().diagram.parts["R1"].mid;
            jumps += usize::from(last.is_some_and(|last| last.distance(at) > 70.));
            last = Some(at);
        }
        assert!(last.unwrap().x < board.left());
        assert!((1..=2).contains(&jumps), "{jumps} jumps");
    }
}

#[test]
fn a_group_keeps_its_form_and_goes_back_if_nothing_is_free() {
    let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60]), ("LED1", "LED", [560, 60])]);
    c.select(Selection::from(["R1".into(), "LED1".into()]));
    let way = c.diagram.parts["LED1"].mid - c.diagram.parts["R1"].mid;
    hold(&mut c, "R1");
    let middle = c.diagram.parts["uno"].mid;
    c.drag(&mut g, middle, true);
    assert_eq!(c.diagram.parts["LED1"].mid - c.diagram.parts["R1"].mid, way);
    assert!(stacked(&c).is_empty());

    // The project ends here, so there is no place.
    let before = g.clone();
    hold(&mut c, "R1");
    c.drag(&mut g, pos2(9000., 0.), false);
    let shown = c.preview.as_ref().unwrap();
    assert!(shown.landing.is_none() && shown.held.len() == 2);
    assert!(shown.diagram.parts == c.diagram.parts);
    c.drag(&mut g, pos2(9000., 0.), true);
    assert_eq!(g, before);
    assert_eq!(c.error, NO_ROOM);
}

#[test]
fn parts_that_were_on_each_other_stay_until_they_are_touched() {
    let all = [("R1", "Resistor", [400, 60]), ("R2", "Resistor", [410, 70]), ("R3", "Resistor", [700, 60])];
    let (mut c, mut g) = canvas(&all);
    c.select(Selection::from(["R3".into()]));
    c.execute(&mut g, Command::Rotate);
    c.select(Selection::from(["R1".into()]));
    c.change_value(&mut g, "Resistor", "4.7k");
    assert_eq!([&g["layout"]["R1"], &g["layout"]["R2"]], [&json!([400, 60]), &json!([410, 70])]);
    // Together they stay as they are, and alone they come apart.
    c.select(Selection::from(["R1".into(), "R2".into()]));
    let start = hold(&mut c, "R1");
    c.drag(&mut g, start + vec2(0., 200.), true);
    let at = |id| origin(&g, id);
    assert_eq!(at("R2") - at("R1"), vec2(10., 10.));
    assert!((at("R1") - vec2(400., 260.)).abs().max_elem() <= 10.);
    c.select(Selection::new());
    let start = hold(&mut c, "R1");
    c.drag(&mut g, start + vec2(20., 0.), true);
    assert!(stacked(&c).is_empty());
}

#[test]
fn no_edit_puts_a_part_on_another_one() {
    let (mut c, mut g) = canvas(&[
        ("R1", "Resistor", [400, 40]),
        ("R2", "Resistor", [400, 120]),
        ("R3", "Resistor", [400, 200]),
        ("LED1", "LED", [560, 120]),
        ("M1", "LED matrix", [1300, 40]),
        ("R4", "Resistor", [1160, 180]),
    ]);
    let check = |c: &Canvas, what: &str| {
        assert_eq!(c.error, "", "{what}");
        assert!(stacked(c).is_empty(), "{what}: {:?}", stacked(c));
    };
    check(&c, "start");
    c.select(Selection::from(["R1".into(), "R2".into(), "R3".into()]));
    c.execute(&mut g, Command::Rotate);
    check(&c, "turned");
    c.execute(&mut g, Command::Copy);
    for _ in 0..4 {
        c.execute(&mut g, Command::Paste);
        check(&c, "pasted");
    }
    c.select(Selection::from(["M1".into()]));
    let place = c.diagram.parts["M1"].mid;
    c.change_field(&mut g, symbol::MATRIX, "4x8");
    check(&c, "a bigger matrix");
    assert_eq!(c.diagram.parts["M1"].mid, place, "the others give way");
    c.rename(&mut g, "R2", "RESISTORWITHALONGNAME");
    check(&c, "a longer name");
    let count = c.undo.len();
    for at in [vec2(0., 0.), vec2(80., 90.), place.to_vec2(), vec2(470., 100.)] {
        let mut held = Placement {
            kind: "LCD display".into(),
            value: None,
            angle: 90,
            drag: false,
            slot: None,
            last: None,
            part: None,
            aim: None,
        };
        c.aim(&g, &mut held, Some(at));
        let (_, landing) = held.aim.unwrap();
        c.place(&mut g, &mut held, at);
        check(&c, "a new part");
        assert_eq!(Some(c.diagram.parts[c.selected.first().unwrap()].mid.to_vec2()), landing);
    }
    assert_eq!(c.undo.len(), count + 4);
}

#[test]
fn drops_match_the_preview_anywhere() {
    let mut seed = 1_u32;
    let mut any = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) % n
    };
    let mut g = crate::project::Project::new("RGB").graph.unwrap();
    let mut c = Canvas::load(&g).unwrap();
    // What the example starts with is up to the example.
    let ids: Vec<_> = c.diagram.parts.keys().cloned().collect();
    for id in &ids {
        let start = hold(&mut c, id);
        c.drag(&mut g, start + vec2(20., 0.), true);
    }
    for round in 0..120 {
        c.free = round % 2 == 1;
        c.select((0..=any(3)).map(|_| ids[any(ids.len() as u32) as usize].clone()).collect());
        let first = c.selected.first().unwrap().clone();
        hold(&mut c, &first);
        if let Some(Gesture::Move { turns, .. }) = &mut c.gesture {
            *turns = u64::from(any(4));
        }
        let mut to = Pos2::ZERO;
        for _ in 0..3 {
            to = pos2(any(800) as f32, any(500) as f32);
            c.drag(&mut g, to, false);
        }
        let shown = c.preview.as_ref().unwrap().diagram.parts.clone();
        c.drag(&mut g, to, true);
        assert!(c.diagram.parts == shown, "round {round}");
        let inside: Vec<_> = stacked(&c);
        assert!(inside.is_empty(), "round {round}: {inside:?}");
    }
}

fn first_example() -> (Canvas, Value) {
    let g: Value = serde_json::from_str(include_str!("../../../../fixtures/button.json")).unwrap();
    assert_eq!(g["version"], 1);
    (Canvas::load(&g).unwrap(), g)
}

#[test]
fn the_first_circuits_change_only_with_an_edit_that_needs_it() {
    let (mut c, _) = first_example();
    let mut g = c.info["graph"].clone();
    let before = g.clone();
    let start = hold(&mut c, "led");
    c.drag(&mut g, start + vec2(30., 0.), false);
    c.drag(&mut g, start, true);
    assert_eq!((&g, c.undo.len()), (&before, 0));
    // Their board gets another size with the first bigger edit, but it stays where it is.
    g["layout"]["sw"] = json!([240, 154]);
    c = Canvas::load(&g).unwrap();
    let corner = g["layout"]["uno"].clone();
    let mut held = Placement {
        kind: "LED".into(),
        value: None,
        angle: 0,
        drag: false,
        slot: None,
        last: None,
        part: None,
        aim: None,
    };
    let over = c.diagram.parts["uno"].mid.to_vec2();
    c.aim(&g, &mut held, Some(over));
    let landing = held.aim.unwrap().1;
    c.place(&mut g, &mut held, over);
    assert_eq!((c.error.as_str(), &g["version"], &g["layout"]["uno"]), ("", &json!(2), &corner));
    assert_eq!(Some(c.diagram.parts["D1"].mid.to_vec2()), landing);
    assert!(stacked(&c).is_empty(), "{:?}", stacked(&c));
}

#[test]
fn parts_that_grow_together_come_apart() {
    let (mut c, mut g) = canvas(&[("SENSORR1", "Resistor", [400, 40]), ("SENSORR2", "Resistor", [540, 40])]);
    c.select(Selection::from(["SENSORR1".into(), "SENSORR2".into()]));
    c.change_value(&mut g, "Resistor", "1");
    let mut c = Canvas::load(&g).unwrap();
    c.select(Selection::from(["SENSORR1".into(), "SENSORR2".into()]));
    c.change_value(&mut g, "Resistor", "123.456k");
    assert_eq!(c.error, "");
    assert!(stacked(&c).is_empty(), "{:?}", stacked(&c));
}

#[test]
fn a_turned_group_shows_its_wires_and_lands_where_it_shows() {
    let (_, mut g) = canvas(&[("R1", "Resistor", [400, 40]), ("R2", "Resistor", [400, 120])]);
    g["wires"] = json!([["uno.D2", "R1.1"], ["uno.D3", "R2.1"], ["R2.2", "uno.GND"]]);
    let mut c = Canvas::load(&g).unwrap();
    c.select(Selection::from(["R1".into(), "R2".into()]));
    let start = hold(&mut c, "R1");
    c.gesture = Some(Gesture::Move { start, anchor: start, turns: 1 });
    c.drag(&mut g, start + vec2(100., 0.), false);
    let shown = c.preview.as_ref().unwrap().diagram.clone();
    assert!(shown.parts.values().flat_map(|part| &part.pins).all(|(pin, port)| shown.pins[pin] == *port));
    c.drag(&mut g, start + vec2(100., 0.), true);
    assert!(shown.pins == c.diagram.pins && shown.marks == c.diagram.marks);

    // A junction does not turn, but it is one of them.
    let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60]), ("J1", "Junction", [440, 80])]);
    c.select(Selection::from(["R1".into(), "J1".into()]));
    let start = hold(&mut c, "R1");
    c.gesture = Some(Gesture::Move { start, anchor: start, turns: 1 });
    c.drag(&mut g, start, false);
    let shown = c.preview.as_ref().unwrap().diagram.parts.clone();
    c.drag(&mut g, start, true);
    assert!(shown == c.diagram.parts);
}

#[test]
fn a_landing_place_that_jumps_is_reached_soon_but_not_at_once() {
    let mut glide = Glide::default();
    let mut to = |x: f32, aside: bool| {
        glide.follow(Some((vec2(x, 0.), aside)), 1. / 60.);
        glide.off.x
    };
    // With the pointer, nothing lags.
    assert_eq!([to(0., false), to(20., false), to(40., false)], [0.; 3]);
    let first = to(140., true);
    assert!((-90. ..-20.).contains(&first), "{first}");
    assert!(to(140., true) > first);
    assert!((0..12).any(|_| to(140., true) == 0.), "it takes less than a quarter of a second");
    assert!(to(60., false) > 0., "also on the way back to the pointer");
    glide.follow(None, 0.);
    assert_eq!(glide.off, Vec2::ZERO);
}

#[test]
fn a_copy_at_the_edge_stays_in_the_drawing() {
    let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60])]);
    c.select(Selection::from(["R1".into()]));
    c.execute(&mut g, Command::Copy);
    for at in [pos2(4190., 300.), pos2(-9000., 9000.)] {
        c.paste_at(&mut g, Some(at));
        assert_eq!(c.error, "");
        let mid = c.diagram.parts[c.selected.first().unwrap()].mid.to_vec2();
        assert_eq!(snap(mid, false), mid);
        assert!(mid.abs().max_elem() > EDGE - 200., "{mid:?}");
    }
    assert_eq!(c.diagram.parts.len(), 4);
}

#[test]
fn parts_land_where_they_show_in_many_circuits() {
    for (n, (name, g)) in super::super::route::quality::circuits(7).into_iter().enumerate() {
        let mut c = Canvas::load(&g).unwrap();
        let mut g = c.info["graph"].clone();
        let ids: Vec<_> = c.diagram.parts.keys().cloned().collect();
        let own = |pairs: Vec<(&str, &str)>| -> std::collections::BTreeSet<_> {
            pairs.into_iter().map(|(a, b)| (a.to_owned(), b.to_owned())).collect()
        };
        for i in 0..6 {
            let step = n * 7 + i * 5;
            let held = &ids[step % ids.len()];
            c.select((0..=i % 3).map(|k| ids[(step + k * 2) % ids.len()].clone()).collect());
            let before = own(stacked(&c));
            let start = hold(&mut c, held);
            c.gesture = Some(Gesture::Move { start, anchor: start, turns: step as u64 % 4 });
            let to = c.diagram.parts[&ids[(step + 3) % ids.len()]].mid + vec2(13., -8.) * i as f32;
            c.drag(&mut g, to, false);
            let shown = c.preview.as_ref().map(|shown| (shown.landing, shown.diagram.clone()));
            c.drag(&mut g, to, true);
            let Some((Some(_), shown)) = shown else { continue };
            assert_eq!(c.error, "", "{name} {i}");
            assert!(shown.parts == c.diagram.parts, "{name} {i}: {:?}", c.selected);
            assert!(shown.pins == c.diagram.pins, "{name} {i}: {:?}", c.selected);
            assert!(own(stacked(&c)).is_subset(&before), "{name} {i}: {:?}", c.selected);
        }
    }
}
