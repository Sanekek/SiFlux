use super::*;

fn circuit() -> (Canvas, Value) {
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","R2":"Resistor","l":"LED"},
        "layout":{"uno":[0,0],"R1":[400,100],"R2":[400,300],"l":[600,100]},
        "properties":{"R1":{"ohms":330},"R2":{"ohms":330},"l":{"color":"red"}},
        "wires":[["l.A","R1.2"],["l.K","uno.GND"],["R1.1","uno.D13"],["R2.1","uno.D2"],["R2.2","uno.GND"]]});
    let canvas = Canvas::load(&graph).unwrap();
    let graph = canvas.info["graph"].clone();
    (canvas, graph)
}

/// What an assistant does.
fn changed(canvas: &mut Canvas, g: &mut Value, change: impl FnOnce(&mut Value)) {
    let mut next = g.clone();
    change(&mut next);
    canvas.take_over(g, &next, true).unwrap();
}

fn typed(canvas: &mut Canvas, g: &mut Value, change: impl FnOnce(&mut Value)) {
    canvas.edit(g, |_, next| change(next));
    assert_eq!(canvas.error, "");
}

fn undo_all(canvas: &mut Canvas, g: &mut Value) {
    canvas.decide(g, false).unwrap();
    assert!(!canvas.marked() && *g == canvas.info["graph"]);
}

fn wires(g: &mut Value) -> &mut Vec<Value> {
    g["wires"].as_array_mut().unwrap()
}

fn unwire(g: &mut Value, a: &str, b: &str) {
    let count = wires(g).len();
    wires(g).retain(|wire| *wire != json!([a, b]) && *wire != json!([b, a]));
    assert_eq!(wires(g).len() + 1, count, "{a} {b}");
}

fn wired(g: &Value, a: &str, b: &str) -> bool {
    g["wires"].as_array().unwrap().iter().any(|wire| *wire == json!([a, b]) || *wire == json!([b, a]))
}

fn led(g: &mut Value, id: &str, at: [i32; 2]) {
    g["parts"][id] = json!("LED");
    g["layout"][id] = json!(at);
}

#[test]
fn undo_all_gives_back_exactly_what_was_there() {
    let (mut canvas, mut g) = circuit();
    let base = g.clone();
    changed(&mut canvas, &mut g, |next| {
        remove(next, "R2", None);
        next["properties"]["R1"]["ohms"] = json!(470);
        next["rotations"] = json!({"l":90});
        led(next, "d", [600, 300]);
        // The same supply by another way.
        unwire(next, "l.K", "uno.GND");
        wires(next).extend([json!(["d.K", "l.K"]), json!(["d.K", "uno.GND"]), json!(["d.A", "uno.D5"])]);
    });
    changed(&mut canvas, &mut g, |next| next["properties"]["R1"]["ohms"] = json!(1000));
    assert_ne!(g, base);
    undo_all(&mut canvas, &mut g);
    assert_eq!(g, base);
    // Another way to the same supply is a change too, although it looks the same.
    changed(&mut canvas, &mut g, |next| {
        unwire(next, "l.K", "uno.GND");
        wires(next).push(json!(["l.K", "R2.2"]));
    });
    assert_eq!(canvas.marks.as_ref().unwrap().summary(), "Wires changed");
    undo_all(&mut canvas, &mut g);
    assert_eq!(g, base);
}

#[test]
fn undo_all_keeps_what_the_user_changed() {
    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| {
        led(next, "d", [600, 300]);
        wires(next).extend([json!(["d.K", "uno.GND"]), json!(["d.A", "uno.D5"])]);
        next["properties"]["R1"]["ohms"] = json!(470);
    });
    typed(&mut canvas, &mut g, |next| {
        next["properties"]["R1"]["ohms"] = json!(12000);
        next["layout"]["d"] = json!([600, 400]);
        next["parts"]["mine"] = json!("Resistor");
        next["layout"]["mine"] = json!([800, 300]);
        next["properties"]["mine"] = json!({"ohms":220});
        wires(next).extend([json!(["d.A", "mine.1"]), json!(["mine.2", "uno.D6"])]);
    });
    assert!(!canvas.marks.as_ref().unwrap().new.parts.contains_key("R1"), "the value is the user's now");
    // An assistant can change it again. Then it goes back to what the user chose.
    changed(&mut canvas, &mut g, |next| next["properties"]["R1"]["ohms"] = json!(1000));
    undo_all(&mut canvas, &mut g);
    assert_eq!(g["properties"]["R1"]["ohms"], 12000);
    assert!(g["parts"].get("d").is_none() && g["layout"].get("d").is_none());
    assert_eq!(g["properties"]["mine"]["ohms"], 220);
    assert!(wired(&g, "mine.2", "uno.D6") && !g["wires"].to_string().contains("d."));
}

#[test]
fn what_the_user_took_back_is_no_longer_open() {
    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| next["properties"]["R1"]["ohms"] = json!(470));
    let first = g.clone();
    changed(&mut canvas, &mut g, |next| next["properties"]["R2"]["ohms"] = json!(470));
    // Undo last AI change.
    canvas.take_over(&mut g, &first, false).unwrap();
    assert_eq!(canvas.marks.as_ref().unwrap().new.parts.keys().collect::<Vec<_>>(), ["R1"]);
    typed(&mut canvas, &mut g, |next| next["properties"]["R2"]["ohms"] = json!(12000));
    undo_all(&mut canvas, &mut g);
    assert_eq!((&g["properties"]["R1"]["ohms"], &g["properties"]["R2"]["ohms"]), (&json!(330), &json!(12000)));
    // By hand, without a button.
    changed(&mut canvas, &mut g, |next| unwire(next, "R2.1", "uno.D2"));
    assert!(canvas.marked());
    typed(&mut canvas, &mut g, |next| wires(next).push(json!(["R2.1", "uno.D2"])));
    assert!(!canvas.marked());
}

#[test]
fn a_wire_that_the_user_moved_on_stays_there() {
    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| {
        unwire(next, "R1.1", "uno.D13");
        wires(next).push(json!(["R1.1", "uno.D5"]));
    });
    typed(&mut canvas, &mut g, |next| {
        unwire(next, "R1.1", "uno.D5");
        wires(next).push(json!(["R1.1", "uno.D6"]));
    });
    assert!(!canvas.marked());
    canvas.decide(&mut g, false).unwrap();
    assert!(wired(&g, "R1.1", "uno.D6") && !wired(&g, "R1.1", "uno.D13"), "two pins would be joined");
}

#[test]
fn names_of_removed_parts_stay_free_until_they_are_kept() {
    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| remove(next, "R1", None));
    assert_eq!(canvas.next_id(&g, "Resistor"), "R3");
    canvas.rename(&mut g, "R2", "R1");
    assert!(canvas.error.contains("unique") && g["parts"].get("R1").is_none());
    // However it gets the name, its wires are not mixed with those of the other part.
    typed(&mut canvas, &mut g, |next| {
        next["parts"]["R1"] = json!("Resistor");
        next["layout"]["R1"] = json!([400, 500]);
        next["properties"]["R1"] = json!({"ohms":100});
        wires(next).push(json!(["R1.1", "uno.D7"]));
    });
    undo_all(&mut canvas, &mut g);
    assert!(wired(&g, "R1.1", "uno.D7") && !wired(&g, "R1.1", "uno.D13"));
    assert_eq!(g["properties"]["R1"]["ohms"], 100);

    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| remove(next, "R1", None));
    canvas.decide(&mut g, true).unwrap();
    assert_eq!(canvas.next_id(&g, "Resistor"), "R1");
}

#[test]
fn renamed_parts_keep_their_marks() {
    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| {
        led(next, "D9", [600, 300]);
        next["properties"]["R1"]["ohms"] = json!(470);
    });
    canvas.rename(&mut g, "D9", "Lamp");
    canvas.rename(&mut g, "R1", "Rled");
    assert_eq!(canvas.marks.as_ref().unwrap().summary(), "1 added · 1 changed");
    undo_all(&mut canvas, &mut g);
    assert!(g["parts"].get("Lamp").is_none() && g["parts"].get("D9").is_none());
    assert_eq!(g["properties"]["Rled"]["ohms"], 330);
    assert!(wired(&g, "Rled.1", "uno.D13"));
}

#[test]
fn undo_and_redo_bring_the_marks_along() {
    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| next["properties"]["R1"]["ohms"] = json!(470));
    typed(&mut canvas, &mut g, |next| next["properties"]["R2"]["ohms"] = json!(100));
    let go = |canvas: &mut Canvas, g: &mut Value, command| {
        canvas.execute(g, command);
        canvas.marked()
    };
    assert!(go(&mut canvas, &mut g, Command::Undo));
    assert!(!go(&mut canvas, &mut g, Command::Undo));
    assert!(go(&mut canvas, &mut g, Command::Redo));
    undo_all(&mut canvas, &mut g);
    assert_eq!(g["properties"]["R1"]["ohms"], 330);
    assert!(go(&mut canvas, &mut g, Command::Undo), "undoing all is a step too");
    // What was kept once is not asked about again.
    canvas.decide(&mut g, true).unwrap();
    assert!(!go(&mut canvas, &mut g, Command::Undo) && !go(&mut canvas, &mut g, Command::Redo));
    assert_eq!(g["properties"]["R1"]["ohms"], 470);
}

#[test]
fn a_part_comes_back_beside_what_is_there_now() {
    let (mut canvas, mut g) = circuit();
    changed(&mut canvas, &mut g, |next| remove(next, "R2", None));
    typed(&mut canvas, &mut g, |next| next["layout"]["l"] = json!([400, 300]));
    undo_all(&mut canvas, &mut g);
    let [a, b] = ["R2", "l"].map(|id| canvas.diagram.parts[id].body());
    assert!(!a.intersects(b), "{a:?} {b:?}");
}

#[test]
fn an_edit_that_does_not_fit_to_the_old_wiring_wins() {
    let (mut canvas, mut g) = circuit();
    typed(&mut canvas, &mut g, |next| wires(next).push(json!(["R2.1", "uno.A0"])));
    changed(&mut canvas, &mut g, |next| {
        unwire(next, "R2.1", "uno.A0");
        next["properties"]["R1"]["ohms"] = json!(470);
    });
    // D14 is A0.
    typed(&mut canvas, &mut g, |next| wires(next).push(json!(["l.A", "uno.D14"])));
    undo_all(&mut canvas, &mut g);
    assert_eq!(g["properties"]["R1"]["ohms"], 330);
    assert!(g["wires"].to_string().contains("l.A"));
}
