use super::{super::route::quality, *};

fn tidy(g: &mut Value) -> Canvas {
    let mut c = Canvas::load(g).unwrap();
    c.execute(g, Command::Tidy);
    c.settle_tidy(g);
    c
}

#[test]
fn usual_circuits_get_easier_to_read_and_stay_the_same_circuits() {
    let mut all = quality::circuits(0);
    // The one with only a matrix is tidy from the start.
    all.retain(|(name, _)| !name.starts_with("mixed10") && !name.ends_with("around") && name != "matrix");
    let totals = quality::each(&all, |name, mut before| {
        before.settle_routes();
        let old = before.info["graph"].clone();
        let mut g = old.clone();
        let mut c = tidy(&mut g);
        assert_eq!(c.error, "", "{name}");
        c.settle_routes();
        assert!(!stacked(&c.diagram), "{name}");
        assert_eq!((&g["parts"], &g["wires"]), (&old["parts"], &old["wires"]), "{name}");
        let by = origin(&g, "uno") - origin(&old, "uno");
        assert!(by.abs().max_elem() <= GRID / 2., "{name}: the board stays about where it is");
        for (id, part) in &c.diagram.parts {
            let mid = part.mid.to_vec2();
            assert!(snap(mid, false) == mid, "{name}: {id} is on the grid");
            let display = matches!(part.kind.as_str(), symbol::MATRIX | symbol::OLED | symbol::LCD);
            assert!(!display || part.angle == 0, "{name}: {id} is upright");
        }
        let again = g.clone();
        c.execute(&mut g, Command::Tidy);
        c.settle_tidy(&mut g);
        assert_eq!((c.error.as_str(), &g), ("This circuit is tidy already.", &again), "{name}");
        c.execute(&mut g, Command::Undo);
        assert_eq!(g, old, "{name} is back after one step");
        let total = |c: &Canvas| score(&c.diagram, &c.routes).total();
        c.execute(&mut g, Command::Redo);
        c.settle_routes();
        (total(&before), total(&c))
    });
    let sum = |i: usize| totals.values().map(|t| [t.0, t.1][i]).sum::<f32>();
    assert!(sum(1) * 3. < sum(0), "{totals:?}");
}

#[test]
fn a_signal_goes_away_from_the_board_in_a_straight_line() {
    let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED","R2":"Resistor",
        "SW1":"Pushbutton"},"layout":{"uno":[0,0],"R1":[37,411],"LED1":[-301,-200],"R2":[41,415],"SW1":[500,3]},
        "rotations":{"R1":90,"LED1":180},"wires":[["uno.D9","R1.1"],["R1.2","LED1.A"],["LED1.K","uno.GND"],
        ["uno.D2","SW1.A"],["SW1.B","uno.GND"],["R2.1","uno.5V"],["R2.2","uno.D2"]]});
    let c = tidy(&mut g);
    let at = |pin: &str| c.diagram.pins[pin].0;
    let away = (at("uno.D9").x - c.diagram.parts["uno"].mid.x).signum();
    let way = ["uno.D9", "R1.1", "R1.2", "LED1.A", "LED1.K"].map(|pin| at(pin).x * away);
    assert!(way.is_sorted(), "{way:?}");
    assert_eq!(at("R1.2").y, at("LED1.A").y);
    assert!(at("R2.2").y < at("SW1.A").y, "the pull-up is above the button");
}

#[test]
fn a_part_goes_level_with_its_pin_also_if_the_board_was_off_the_grid() {
    let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED"},
        "layout":{"uno":[7,-4],"R1":[37,411],"LED1":[-301,-200]},
        "wires":[["uno.D9","R1.1"],["R1.2","LED1.A"],["LED1.K","uno.GND"]]});
    let mut c = tidy(&mut g);
    c.settle_routes();
    assert_eq!(g["layout"]["uno"], json!([0, -10]));
    assert!(c.routes.paths.iter().all(|path| path.len() <= 2), "{:?}", c.routes.paths);
}

#[test]
fn unusual_circuits_are_tidied_too_or_say_why_not() {
    // Parts without wires, some without a board, a junction, two supplies on one net and a turned board.
    let parts = json!({"uno":"Uno Rev3","A":"Resistor","B":"Battery","C":"DC motor","D":"Junction","E":"LED",
        "F":"Ground","G":"Potentiometer","H":"Buzzer","I":"Diode"});
    let wires = json!([
        ["B.+", "C.+"],
        ["C.-", "B.-"],
        ["uno.D3", "D.J"],
        ["D.J", "E.A"],
        ["D.J", "H.+"],
        ["E.K", "F.GND"],
        ["F.GND", "uno.GND"],
        ["I.A", "uno.5V"],
        ["I.A", "uno.GND"],
        ["G.W", "uno.A0"]
    ]);
    for angle in [0, 90, 180, 270] {
        let layout: serde_json::Map<_, _> =
            parts.as_object().unwrap().keys().map(|id| (id.clone(), json!([10, 20]))).collect();
        let mut g = json!({"version":2,"parts":parts,"layout":layout,"wires":wires});
        if angle != 0 {
            g["rotations"] = json!({"uno":angle});
        }
        let c = tidy(&mut g);
        assert_eq!(c.error, "", "{angle}");
        assert!(!stacked(&c.diagram), "{angle}");
        assert_eq!(c.diagram.parts["uno"].angle, angle);
    }
    // The board stays where it is, so parts may not fit beside it.
    let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","M":"LED matrix"},"wires":[["M.DIN","uno.D11"]],
        "layout":{"uno":[-4090,0],"M":[0,0]}});
    let before = g.clone();
    assert!(tidy(&mut g).error.contains("no room"));
    assert_eq!(g, before);
    // The first examples had no places for more parts.
    let mut g: Value = serde_json::from_str(include_str!("../../../../fixtures/button.json")).unwrap();
    let g = g.get_mut("graph").map(Value::take).unwrap_or(g);
    assert!(!tidy(&mut g.clone()).error.contains("failed"));
}

#[test]
fn an_edit_or_escape_ends_tidying() {
    let mut g = crate::project::Project::new("RGB").graph.unwrap();
    let mut c = Canvas::load(&g).unwrap();
    c.execute(&mut g, Command::Tidy);
    assert!(c.tidying.is_some() && !c.enabled(Command::Tidy));
    c.edit(&mut g, |_, next| next["layout"]["r1"] = json!([800, 40]));
    assert!(c.tidying.is_none());
    c.execute(&mut g, Command::Tidy);
    c.cancel();
    assert!(c.tidying.is_none() && c.undo.len() == 1);
}

#[test]
fn a_run_ends_tidying_even_if_it_is_ready() {
    let mut g = crate::project::Project::new("RGB").graph.unwrap();
    let mut c = Canvas::load(&g).unwrap();
    let before = c.info["graph"].clone();
    g.clone_from(&before);
    c.execute(&mut g, Command::Tidy);
    let work = c.tidying.take().unwrap();
    let (send, result) = channel();
    send.send(work.result.recv().unwrap()).unwrap();
    c.tidying = Some(Tidying { result, ..work });
    let _ = Context::default().run(RawInput::default(), |ctx| {
        CentralPanel::default()
            .show(ctx, |ui| c.draw(ui, &mut g, Default::default(), true, &mut Default::default()));
    });
    assert!(c.tidying.is_none() && c.undo.is_empty());
    assert_eq!(g, before);
}

#[test]
fn many_parts_on_one_pin_are_tidied_or_too_many() {
    for (count, error) in [(60, false), (200, true)] {
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","B":"Battery"},
            "layout":{"uno":[0,0],"B":[300,0]},"wires":[]});
        for i in 0..count {
            let id = format!("R{i}");
            (g["parts"][&id], g["layout"][&id]) = (json!("Resistor"), json!([600 + i % 7 * 9, i * 7]));
            g["wires"].as_array_mut().unwrap().push(json!(["B.+", format!("{id}.1")]));
        }
        let c = tidy(&mut g);
        assert_eq!(c.error.contains("too big"), error, "{count}: {}", c.error);
        assert_eq!(stacked(&c.diagram), error, "{count}");
    }
}

/// Prints how much better each circuit gets. `SIFLUX_ONLY`, `SIFLUX_SEED` and `SIFLUX_ROUTES` work as for the
/// routing report. The folder gets pictures from before and after.
#[test]
#[ignore = "benchmark: tidies up many circuits"]
fn tidy_report() {
    let folder = std::env::var_os("SIFLUX_ROUTES").map(std::path::PathBuf::from);
    let results = quality::each(&quality::chosen(folder.as_deref()), |name, mut before| {
        before.settle_routes();
        let start = std::time::Instant::now();
        let work = Tidying::start(&before.info["graph"]).unwrap();
        let next = work.result.recv().unwrap().unwrap();
        let took = start.elapsed().as_secs_f64() * 1000.;
        let mut after = Canvas::load(next.as_ref().unwrap_or(&before.info["graph"])).unwrap();
        after.settle_routes();
        quality::save(folder.as_deref(), &format!("{name}-1"), &before);
        quality::save(folder.as_deref(), &format!("{name}-2"), &after);
        let of = |c: &Canvas| (score(&c.diagram, &c.routes), spread(&c.diagram));
        (before.diagram.parts.len(), of(&before), of(&after), took)
    });
    println!("circuit parts total-before total-after crossings bends length spread stacked ms");
    for (name, (parts, (a, wide), (b, now), took)) in results {
        println!(
            "{name} {parts} {:.0} {:.0} {}>{} {}>{} {:.0}>{:.0} {wide:.0}>{now:.0} {}>{} {took:.0}",
            a.total(),
            b.total(),
            a.crossings,
            b.crossings,
            a.bends,
            b.bends,
            a.length,
            b.length,
            a.stacked,
            b.stacked
        );
    }
}
