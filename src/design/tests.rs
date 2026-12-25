use super::*;

fn design() -> Value {
    json!({"version":2,"parts":{"uno":UNO,"s":"Pushbutton","b":"Buzzer"},
           "layout":{"uno":[0,0],"s":[20,40],"b":[100,100]},
           "wires":[["uno.5V","s.A"],["s.B","b.-"],["b.-","uno.GND"]]})
}

fn check(value: &Value) -> crate::Result<Value> {
    describe(value.to_string().as_bytes())
}

fn digital_parts() -> Value {
    let mut graph = json!({"version":2, "parts":{
        "uno":UNO, "Common":"Ground", "g":"Ground", "c":"Capacitor", "l":"Inductor",
        "f":"Fuse", "b":"Battery", "pot":"Potentiometer", "sensor":"Photoresistor",
        "buzz":"Buzzer", "d":"Diode", "r":"Resistor", "pull":"Resistor"
    }, "layout":{}, "wires":[
        ["Common.GND","b.-"], ["b.+","f.2"], ["f.1","pot.2"], ["pot.1","g.GND"],
        ["pot.W","uno.D2"], ["sensor.2","uno.D3"], ["sensor.1","Common.GND"],
        ["pull.1","sensor.2"], ["pull.2","uno.5V"], ["c.1","uno.5V"], ["c.2","g.GND"],
        ["uno.D4","l.1"], ["l.2","buzz.+"], ["buzz.-","g.GND"],
        ["uno.D5","r.2"], ["r.1","d.A"], ["d.K","Common.GND"]
    ]});
    for id in graph["parts"].clone().as_object().unwrap().keys() {
        graph["layout"][id] = json!([0, 0]);
    }
    graph
}

#[test]
fn digital_library_models_share_ground_and_preserve_physical_nets() {
    let mut graph = digital_parts();
    let before = check(&graph).unwrap();
    assert_eq!(before["ready"], true, "{}", before["issue"]);
    assert_eq!(
        before["interactive"],
        json!({"inputs":{
        "pot":{"pin":2,"toggle":true,"pull":true,"driven":true},
        "sensor":{"pin":3,"toggle":true,"pull":true}
    },"outputs":{"buzz":4,"d":5}})
    );
    let nets: Nets = serde_json::from_value(before["nets"].clone()).unwrap();
    assert!(connected(&nets, "Common.GND", "uno.GND") && connected(&nets, "g.GND", "Common.GND"));
    assert!(!connected(&nets, "l.1", "l.2"));
    graph["wires"].as_array_mut().unwrap().reverse();
    for pair in graph["wires"].as_array_mut().unwrap() {
        pair.as_array_mut().unwrap().reverse();
    }
    assert_eq!(check(&graph).unwrap(), before);
    graph["wires"].as_array_mut().unwrap().push(json!(["Common.GND", "uno.GND"]));
    assert_eq!(check(&graph).unwrap()["interactive"], before["interactive"]);
}

#[test]
fn digital_models_fail_closed_on_invalid_branches_and_sources() {
    for (a, b) in [
        ("g.GND", "uno.5V"),
        ("f.1", "uno.5V"),
        ("l.2", "uno.D6"),
        ("f.1", "b.+"),
        ("pot.W", "uno.5V"),
        ("sensor.2", "uno.GND"),
        ("d.K", "d.A"),
        ("buzz.+", "uno.3V3"),
    ] {
        let mut graph = digital_parts();
        graph["wires"].as_array_mut().unwrap().push(json!([a, b]));
        let result = check(&graph).unwrap();
        assert_eq!(result["ready"], false, "{a} {b}");
        assert!(result["interactive"].is_null());
    }
    let mut graph = digital_parts();
    graph["properties"] = json!({"b":{"millivolts":9000}});
    assert!(check(&graph).unwrap()["issue"].as_str().unwrap().contains("5 V"));
    for (i, pair) in [(9, json!(["c.1", "pot.W"])), (9, json!(["c.1", "b.+"])), (10, json!(["c.2", "uno.D3"]))] {
        let mut graph = digital_parts();
        graph["wires"][i] = pair;
        assert_eq!(check(&graph).unwrap()["ready"], i == 9);
    }
}

#[test]
fn series_links_cannot_hide_dead_ends_or_supply_shorts() {
    let mut graph = digital_parts();
    graph["parts"]["j"] = json!("Junction");
    graph["layout"]["j"] = json!([0, 0]);
    graph["wires"][11] = json!(["j.J", "l.1"]);
    graph["wires"].as_array_mut().unwrap().push(json!(["uno.D4", "buzz.+"]));
    assert!(check(&graph).unwrap()["issue"].as_str().unwrap().contains("l.1"));
    let mut graph = digital_parts();
    graph["wires"][11] = json!(["uno.5V", "l.1"]);
    graph["wires"][12] = json!(["Common.GND", "l.2"]);
    graph["wires"].as_array_mut().unwrap().push(json!(["uno.D4", "buzz.+"]));
    assert!(check(&graph).unwrap()["issue"].as_str().unwrap().contains("Supply conflict"));
}

#[test]
fn avr_profiles_validate_gpio_bounds_and_aliases() {
    for board in crate::boards::fixed() {
        let Some(count) = gpio_count(board.id) else {
            assert!(esp_gpio(board.id).is_some());
            continue;
        };
        let mut g = design();
        g["parts"]["uno"] = json!(wiring_kind(board.id));
        g["wires"] = json!([
            ["uno.D0", "s.A"],
            ["s.B", "uno.GND"],
            [format!("uno.D{}", count - 1), "b.+"],
            ["b.-", "uno.GND"]
        ]);
        let info = check(&g).unwrap();
        assert_eq!(info["ready"], true, "{info}");
        assert_eq!(info["interactive"]["outputs"]["b"], count - 1);
        assert_eq!(info["interactive"]["inputs"]["s"]["pin"], 0);
        g["wires"][2][0] = json!(format!("uno.D{count}"));
        assert!(check(&g).is_err());
    }
    let mut g = design();
    g["wires"] = json!([["uno.A0", "s.A"], ["uno.D14", "b.+"]]);
    assert!(check(&g).is_err());
    g["parts"]["uno"] = json!("AVR pro328-8");
    g["parts"]["r"] = json!("Resistor");
    g["layout"]["r"] = json!([30, 30]);
    g["wires"] = json!([
        ["uno.D1", "s.A"],
        ["s.B", "uno.GND"],
        ["uno.D19", "b.+"],
        ["b.-", "uno.GND"],
        ["r.1", "s.A"],
        ["r.2", "uno.3V3"]
    ]);
    assert_eq!(check(&g).unwrap()["ready"], true);
    g["wires"][5][1] = json!("uno.5V");
    assert!(check(&g).is_err());
}

#[test]
fn all_twelve_pins_can_be_inputs_or_outputs() {
    for input in [true, false] {
        let mut graph = json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[0,0]},"wires":[]});
        for n in 2..=13 {
            let id = format!("p{n}");
            let r = format!("r{n}");
            graph["parts"][&id] = json!(if input { "Switch" } else { "LED" });
            graph["layout"][&id] = json!([n * 10, 20]);
            graph["parts"][&r] = json!("Resistor");
            graph["layout"][&r] = json!([n * 10, 40]);
            let wires = graph["wires"].as_array_mut().unwrap();
            let pin = format!("uno.D{n}");
            wires.push(json!([format!("{id}.A"), format!("{r}.1")]));
            if input {
                wires.push(json!([pin, format!("{id}.A")]));
                wires.push(json!([format!("{id}.B"), "uno.GND"]));
                wires.push(json!([format!("{r}.2"), "uno.5V"]));
            } else {
                wires.push(json!([pin, format!("{r}.2")]));
                wires.push(json!([format!("{id}.K"), "uno.GND"]));
            }
        }
        let result = check(&graph).unwrap();
        assert_eq!(result["ready"], true, "{}", result["issue"]);
        let group = if input { "inputs" } else { "outputs" };
        assert_eq!(result["interactive"][group].as_object().unwrap().len(), 12);
    }
}

#[test]
fn multiple_channels_are_independent_and_order_invariant() {
    let mut graph: Value = serde_json::from_str(include_str!("../../fixtures/multi.json")).unwrap();
    let plan = check(&graph).unwrap()["interactive"].clone();
    assert_eq!(plan["outputs"], json!({"red":13,"green":12,"blue":5}));
    assert_eq!(plan["inputs"]["b"], json!({"pin":3,"toggle":true,"pull":false}));
    assert_eq!(plan["inputs"]["a"]["pull"], true);
    graph["wires"].as_array_mut().unwrap().reverse();
    assert_eq!(check(&graph).unwrap()["interactive"], plan);
    for (from, to) in [("uno.D3", "uno.D2"), ("uno.D8", "uno.D5"), ("uno.D12", "uno.D13"), ("uno.D5", "uno.D2")] {
        let bad: Value = serde_json::from_str(&graph.to_string().replace(from, to)).unwrap();
        assert_eq!(check(&bad).unwrap()["ready"], false);
    }
}

#[test]
fn interactive_uses_exact_nets_and_custom_pins() {
    let mut graph: Value = serde_json::from_str(include_str!("../../fixtures/button.json")).unwrap();
    graph["version"] = json!(2);
    graph["parts"]["sw"] = json!("Switch");
    graph["parts"]["j"] = json!("Junction");
    graph["layout"]["j"] = json!([0, 0]);
    graph["wires"] = json!([
        ["uno.D9", "j.J"],
        ["j.J", "sw.B"],
        ["sw.A", "uno.GND"],
        ["uno.5V", "r2.2"],
        ["sw.B", "r2.1"],
        ["uno.D4", "r1.2"],
        ["r1.1", "led.A"],
        ["led.K", "uno.GND"]
    ]);
    let plan = check(&graph).unwrap()["interactive"].clone();
    assert_eq!(plan, json!({"inputs":{"sw":{"pin":9,"toggle":true,"pull":true}},"outputs":{"led":4}}));
    graph["wires"].as_array_mut().unwrap().reverse();
    assert_eq!(check(&graph).unwrap()["interactive"], plan);
    graph["wires"].as_array_mut().unwrap().push(json!(["uno.3V3", "led.A"]));
    assert_eq!(check(&graph).unwrap()["ready"], false);
    graph["wires"].as_array_mut().unwrap().pop();
    graph["wires"].as_array_mut().unwrap().drain(3..5);
    for key in ["layout", "parts"] {
        graph[key].as_object_mut().unwrap().remove("r2");
    }
    assert_eq!(check(&graph).unwrap()["interactive"]["inputs"]["sw"]["pull"], false);
    graph["wires"].as_array_mut().unwrap().push(json!(["uno.D4", "j.J"]));
    assert_eq!(check(&graph).unwrap()["ready"], false);
}

#[test]
fn board_slots_are_bounded_layout_and_share_aliases() {
    let mut plan: Value = serde_json::from_str(include_str!("../../fixtures/avr-light.json")).unwrap();
    let before = check(&plan).unwrap();
    plan["board_slots"] = json!({"5V":-1,"A15":2,"D53":1});
    let after = check(&plan).unwrap();
    assert_eq!(after["graph"]["board_slots"], plan["board_slots"]);
    assert_eq!(after["pin_aliases"]["A15"], "D69");
    assert_eq!(after["pin_aliases"]["D69"], "A15");
    for key in ["pins", "nets", "interactive", "connectivity_sha256"] {
        assert_eq!(after[key], before[key]);
    }
    for bad in [
        json!({"D70":1}),
        json!({"D5":0}),
        json!({"D5":-128}),
        json!({"GND":90}),
        json!({"A15":1,"D69":2}),
        json!({"5V":1,"GND":1}),
    ] {
        plan["board_slots"] = bad;
        assert!(check(&plan).is_err());
    }
}

#[test]
fn rotations_are_layout_only() {
    let mut plan: Value = serde_json::from_str(include_str!("../../fixtures/multi.json")).unwrap();
    let before = check(&plan).unwrap();
    plan["rotations"] = json!({"uno":90,"a":180,"red":270});
    let after = check(&plan).unwrap();
    assert_eq!(after["graph"]["rotations"], plan["rotations"]);
    for key in ["nets", "interactive", "connectivity_sha256"] {
        assert_eq!(before[key], after[key]);
    }
    for bad in [json!({"missing":90}), json!({"a":45}), json!({"a":360}), json!({"red":-90})] {
        plan["rotations"] = bad;
        assert!(check(&plan).is_err());
    }
}

#[test]
fn stable_nets_and_conditional_conflicts() {
    let mut plan = design();
    let a = check(&plan).unwrap();
    assert_eq!(a["ready"], false);
    assert!(a["issue"].as_str().unwrap().contains("switches closed"));
    plan["layout"]["s"] = json!([-5, 0]);
    plan["wires"] = json!([["uno.GND", "s.B"], ["s.A", "uno.5V"], ["s.B", "b.-"]]);
    let b = check(&plan).unwrap();
    assert_eq!(a["connectivity_sha256"], b["connectivity_sha256"]);
    plan["wires"] = json!([["uno.5V", "b.+"], ["b.+", "uno.3V3"]]);
    assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("5V, uno.3V3"));
    plan["wires"] = json!([]);
    assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("4 unwired"));
}

#[test]
fn properties_are_typed_bounded_and_part_of_the_design() {
    let mut plan = design();
    plan["parts"]["s"] = json!("Resistor");
    plan["parts"]["b"] = json!("LED");
    plan["wires"] = json!([["b.A", "s.2"]]);
    plan["properties"] = json!({"s":{"ohms":4700},"b":{"color":"amber"}});
    let a = check(&plan).unwrap();
    assert_eq!(a["graph"], plan);
    assert_eq!(a["components"]["s"]["value"]["ohms"], 4700);
    plan["properties"]["s"]["ohms"] = json!(220);
    let b = check(&plan).unwrap();
    assert_eq!(a["nets"], b["nets"]);
    assert_ne!(a["connectivity_sha256"], b["connectivity_sha256"]);
    for bad in [
        json!({"s":{"ohms":0}}),
        json!({"s":{"ohms":1000000001}}),
        json!({"b":{"ohms":1}}),
        json!({"s":{"ohms":1.5}}),
        json!({"b":{"color":"purple"}}),
        json!({"gone":{"ohms":47}}),
        json!({"b":{"color":"red","ohms":47}}),
    ] {
        plan["properties"] = bad;
        assert!(check(&plan).is_err());
    }
    let kit = describe(include_bytes!("../../fixtures/button.json")).unwrap();
    assert_eq!(kit["components"]["r2"]["value"]["ohms"], 10000);
    assert_eq!(kit["components"]["led"]["value"]["color"], "red");
    assert_eq!(check(&kit["graph"]).unwrap()["graph"], kit["graph"]);
}

#[test]
fn junctions_join_only_explicit_endpoints() {
    let mut plan = design();
    plan["parts"]["s"] = json!("Junction");
    plan["wires"] = json!([["uno.5V", "s.J"], ["s.J", "b.-"], ["s.J", "uno.GND"]]);
    let report = check(&plan).unwrap();
    assert_eq!(report["nets"].as_array().unwrap().len(), 1);
    assert!(report["issue"].as_str().unwrap().contains("Supply conflict"));
}

#[test]
fn invalid_designs_are_rejected() {
    for wires in [
        json!([["s.A", "s.A"]]),
        json!([["b.-", "uno.D20"]]),
        json!([["missing.A", "s.B"]]),
        json!([["s.A", "b.+"], ["b.+", "s.A"]]),
        json!(vec![["uno.D0", "uno.D1"]; 65]),
    ] {
        let mut plan = design();
        plan["wires"] = wires;
        assert!(check(&plan).is_err());
    }
    for (path, value) in [
        ("/parts/b", json!("Unknown")),
        ("/parts/uno", json!("Buzzer")),
        ("/version", json!(3)),
        ("/layout/s", json!([4097, 0])),
    ] {
        let mut plan = design();
        *plan.pointer_mut(path).unwrap() = value;
        assert!(check(&plan).is_err());
    }
    let mut plan = design();
    for i in 0..150 {
        let id = format!("p{i}");
        plan["parts"][&id] = json!("Green LED");
        plan["layout"][&id] = json!([0, 0]);
    }
    assert!(check(&plan).is_ok(), "circuits have no part count limit");
    plan["parts"]["a".repeat(MAX_ID + 1)] = json!("Green LED");
    plan["layout"]["a".repeat(MAX_ID + 1)] = json!([0, 0]);
    assert!(check(&plan).is_err());
    assert!(describe(&[b' '; 65537]).is_err());
}

#[test]
fn new_parts_have_typed_values_and_one_or_two_terminals() {
    for (kind, property, key, value) in [
        ("Battery", json!({"millivolts": 9000}), "millivolts", 9000),
        ("Fuse", json!({"milliamps": 1000}), "milliamps", 1000),
        ("Photoresistor", json!({"ohms": 4700}), "ohms", 4700),
    ] {
        let mut plan = design();
        plan["parts"]["s"] = json!(kind);
        plan["properties"] = json!({"s": property});
        plan["wires"] = json!([]);
        let report = check(&plan).unwrap();
        assert_eq!(report["components"]["s"]["kind"], kind);
        assert_eq!(report["components"]["s"]["value"][key], value);
    }
    for kind in ["Ground", "Switch"] {
        let mut plan = design();
        plan["parts"]["s"] = json!(kind);
        plan["wires"] = json!([]);
        check(&plan).unwrap();
    }
    for bad in [json!({"s": {"ohms": 5}}), json!({"s": {"millivolts": 5}}), json!({"s": {"color": "red"}})] {
        let mut plan = design();
        plan["parts"]["s"] = json!("Battery");
        plan["properties"] = bad;
        assert!(check(&plan).is_err());
    }
}

#[test]
fn raised_limits_accept_a_real_sized_plan() {
    let mut plan = json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[0,0]},"wires":[]});
    for i in 0..99 {
        let id = format!("r{i}");
        plan["parts"][&id] = json!("Resistor");
        plan["layout"][&id] = json!([0, 0]);
    }
    let mut seen = BTreeSet::new();
    let mut wires = vec![];
    'outer: for i in 0..99 {
        for j in 0..99 {
            if i == j {
                continue;
            }
            let mut wire = [format!("r{i}.1"), format!("r{j}.2")];
            wire.sort();
            if seen.insert(wire.clone()) {
                wires.push(wire);
            }
            if wires.len() == 200 {
                break 'outer;
            }
        }
    }
    plan["wires"] = json!(wires);
    let report = check(&plan).unwrap();
    assert_eq!(report["graph"]["parts"].as_object().unwrap().len(), 100);
    assert_eq!(report["graph"]["wires"].as_array().unwrap().len(), 200);
}

#[test]
fn static_checks_flag_shorts_and_polarity() {
    let mut plan = design();
    plan["parts"]["b"] = json!("LED");
    plan["wires"] = json!([["b.A", "uno.GND"], ["b.K", "uno.5V"]]);
    assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("reverse-biased"));
    plan["wires"] = json!([["uno.D2", "uno.D3"]]);
    assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("MCU pin short"));
    plan["wires"] = json!([["b.A", "b.K"]]);
    assert!(check(&plan).unwrap()["issue"].as_str().unwrap().contains("Shorted part: b (LED)"));
}

fn graph(kind: &str, parts: &[(&str, &str)], wires: Value) -> Value {
    let mut part_map = json!({"uno": kind});
    let mut layout = json!({"uno": [0, 0]});
    for (i, (id, part)) in parts.iter().enumerate() {
        part_map[*id] = json!(part);
        layout[*id] = json!([20 + i as i32 * 40, 100]);
    }
    json!({"version":2,"parts":part_map,"layout":layout,"wires":wires})
}

fn led_graph(kind: &str, pin: u8) -> Value {
    let pin_net = format!("uno.{}{pin}", prefix(kind));
    let mut g = graph(
        kind,
        &[("r", "Resistor"), ("led", "LED")],
        json!([[pin_net, "r.1"], ["r.2", "led.A"], ["led.K", "uno.GND"]]),
    );
    g["properties"] = json!({"r":{"ohms":330},"led":{"color":"red"}});
    g
}

fn contact_graph(kind: &str, component: &str, pin: u8, active_high: bool, resistor: Option<&str>) -> Value {
    let signal = format!("uno.{}{pin}", prefix(kind));
    let rail = if low_voltage(kind) { "uno.3V3" } else { "uno.5V" };
    let mut parts = vec![("sw", component)];
    let mut wires = vec![json!([signal, "sw.A"])];
    if active_high {
        wires.push(json!(["sw.B", rail]));
    } else {
        wires.push(json!(["sw.B", "uno.GND"]));
    }
    if let Some(direction) = resistor {
        parts.push(("r", "Resistor"));
        let target = match direction {
            "pullup" => rail,
            "pulldown" => "uno.GND",
            "opposing" => {
                if active_high {
                    rail
                } else {
                    "uno.GND"
                }
            }
            other => other,
        };
        wires.push(json!(["sw.A", "r.1"]));
        wires.push(json!(["r.2", target]));
    }
    let mut g = graph(kind, &parts, json!(wires));
    if resistor.is_some() {
        g["properties"] = json!({"r":{"ohms":10000}});
    }
    g
}

fn two_pull_graph(kind: &str, pin: u8) -> Value {
    let signal = format!("uno.{}{pin}", prefix(kind));
    let rail = if low_voltage(kind) { "uno.3V3" } else { "uno.5V" };
    let mut g = graph(
        kind,
        &[("sw", "Pushbutton"), ("r1", "Resistor"), ("r2", "Resistor")],
        json!([
            [signal, "sw.A"],
            ["sw.B", "uno.GND"],
            ["sw.A", "r1.1"],
            ["r1.2", rail],
            ["sw.A", "r2.1"],
            ["r2.2", rail]
        ]),
    );
    g["properties"] = json!({"r1":{"ohms":10000},"r2":{"ohms":10000}});
    g
}

#[test]
fn circuits_name_the_board_and_its_family() {
    for board in crate::boards::fixed() {
        let kind = wiring_kind(board.id).unwrap();
        assert_eq!(wiring_board(&kind), Some(board.id));
        assert_eq!(wiring_family(&kind), Some(board.family()));
    }
    for kind in ["", "uno", "AVR", "AVR uno", "ESP uno", "ESP nano", "AVR esp32", "AVR  nano", "ESP none", "LED"] {
        assert_eq!(wiring_board(kind), None, "{kind}");
        assert_eq!(wiring_family(kind), None, "{kind}");
    }
}

#[test]
fn boards_without_a_simulator_have_no_plan_but_wiring_checks() {
    let boards: Vec<_> = crate::boards::fixed().filter(|b| !can_simulate(b.id)).collect();
    assert_eq!(boards.len(), 3);
    for board in boards {
        let kind = wiring_kind(board.id).unwrap();
        for pin in [0, 5, 12, 16] {
            let result = check(&led_graph(&kind, pin)).unwrap();
            assert_eq!((&result["ready"], &result["interactive"]), (&json!(false), &Value::Null), "{kind}");
            assert_eq!(result["issue"], "", "{kind} GPIO{pin}");
        }
        for (pin, reason) in
            [(6, "The flash memory of"), (11, "The flash memory of"), (17, "Unknown pin uno.GPIO17")]
        {
            let error = check(&led_graph(&kind, pin)).unwrap_err().to_string();
            assert!(error.starts_with(reason), "{kind}: {error}");
        }
        let short = json!([["uno.GPIO4", "sw.A"], ["uno.GPIO5", "sw.A"], ["sw.B", "uno.GND"]]);
        let result = check(&graph(&kind, &[("sw", "Pushbutton")], short)).unwrap();
        let issue = result["issue"].as_str().unwrap();
        let pins = ["uno.GPIO4", "uno.GPIO5"].map(|pin| pin_name(&kind, pin)).join(", ");
        assert!(issue.starts_with(&format!("Possible MCU pin short: {pins}")), "{issue}");
    }
}

#[test]
fn all_profiles_validate_gpio_modes_conflicts_and_invalid_pins() {
    for board in crate::boards::fixed().filter(|b| can_simulate(b.id)) {
        let kind = wiring_kind(board.id).unwrap();
        let pfx = prefix(&kind);
        let label = |pin: u8| format!("{pfx}{pin}");

        let [lamp, first, second, third, fourth] = usable(board.id, [13, 2, 3, 4, 5]);

        let g = led_graph(&kind, lamp);
        let result = check(&g).unwrap();
        assert_eq!(result["ready"], true, "{}", result["issue"]);
        assert_eq!(result["interactive"]["outputs"]["led"], lamp);
        let round: Value = serde_json::from_slice(&serde_json::to_vec(&result["graph"]).unwrap()).unwrap();
        let again = check(&round).unwrap();
        assert_eq!(again["interactive"], result["interactive"]);
        assert_eq!(again["graph"], result["graph"]);

        for (component, pin, toggle) in [("Pushbutton", first, false), ("Switch", second, true)] {
            let g = contact_graph(&kind, component, pin, false, None);
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], true, "{}", result["issue"]);
            let contact = &result["interactive"]["inputs"]["sw"];
            assert_eq!(contact["pin"], pin);
            assert_eq!(contact["pull"], false);
            assert_eq!(contact["toggle"], toggle);
            assert!(contact.get("active_high").is_none());
            assert_eq!(result["interactive"]["inputs"]["sw"]["pin"], pin);
        }

        let g = contact_graph(&kind, "Pushbutton", third, false, Some("pullup"));
        let result = check(&g).unwrap();
        assert_eq!(result["ready"], true, "{}", result["issue"]);
        assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);
        assert!(result["interactive"]["inputs"]["sw"].get("active_high").is_none());

        let esp = esp_gpio(board.id).is_some();
        let g = contact_graph(&kind, "Pushbutton", fourth, true, None);
        let result = check(&g).unwrap();
        if esp {
            assert_eq!(result["ready"], true, "{}", result["issue"]);
            let contact = &result["interactive"]["inputs"]["sw"];
            assert_eq!(contact["pull"], false);
            assert_eq!(contact["active_high"], true);
        } else {
            assert_eq!(result["ready"], false);
            assert!(result["interactive"].is_null());
            let issue = result["issue"].as_str().unwrap();
            for expected in [
                board.id,
                board.name,
                &label(fourth),
                "needs a pull-down resistor to GND",
                "AVR has no internal pull-down",
                "floating",
                "INPUT",
                "Fix",
            ] {
                assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
            }
        }
        let g = contact_graph(&kind, "Pushbutton", fourth, true, Some("pulldown"));
        let result = check(&g).unwrap();
        assert_eq!(result["ready"], true, "{}", result["issue"]);
        assert_eq!(result["interactive"]["inputs"]["sw"]["active_high"], true);
        assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);

        for (active_high, direction) in [(true, "opposing"), (false, "opposing")] {
            let g = contact_graph(&kind, "Pushbutton", fourth, active_high, Some(direction));
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], false, "{kind} active_high={active_high}");
            let issue = result["issue"].as_str().unwrap();
            for expected in [board.id, board.name, &label(fourth), "Conflicting pull resistor", "GND", "Fix"] {
                assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
            }
        }

        let rail = if low_voltage(&kind) { "3V3" } else { "5V" };
        for (common, target) in [("GND", rail), (rail, "GND")] {
            let mut g = two_pull_graph(&kind, third);
            g["wires"][1][1] = json!(format!("uno.{common}"));
            g["wires"][3][1] = json!(format!("uno.{target}"));
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], false, "{kind}");
            let issue = result["issue"].as_str().unwrap();
            for expected in [board.id, board.name, &label(third), "Conflicting pull resistors", "r1", "r2", "Fix"]
            {
                assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
            }
            assert!(issue.contains(&format!("from sw.A to {target}")), "{issue}");
            assert!(!issue.contains("internal pull"), "{issue}");
        }

        let mut g = led_graph(&kind, lamp);
        let bad = if esp { "GPIO63".to_owned() } else { format!("D{}", gpio_count(board.id).unwrap()) };
        g["wires"] = json!([[format!("uno.{bad}"), "r.1"], ["r.2", "led.A"], ["led.K", "uno.GND"]]);
        let error = check(&g).unwrap_err().to_string();
        for expected in ["Unknown pin", board.id, board.name, &bad, "Fix"] {
            assert!(error.contains(expected), "{kind}: missing {expected:?} in {error}");
        }

        let lamp_pin = format!("uno.{}", label(lamp));
        let mut no_resistor = graph(&kind, &[("led", "LED")], json!([[lamp_pin, "led.A"], ["led.K", "uno.GND"]]));
        no_resistor["properties"] = json!({"led":{"color":"red"}});
        let result = check(&no_resistor).unwrap();
        assert_eq!(result["ready"], false, "{kind}");
        let issue = result["issue"].as_str().unwrap();
        for expected in [board.id, "led.A", "series resistor", "Fix"] {
            assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
        }

        let shared_pin = format!("uno.{}", label(first));
        let shared = graph(
            &kind,
            &[("a", "Pushbutton"), ("b", "Pushbutton")],
            json!([[shared_pin.clone(), "a.A"], ["a.B", "uno.GND"], [shared_pin, "b.A"], ["b.B", "uno.GND"]]),
        );
        let result = check(&shared).unwrap();
        assert_eq!(result["ready"], false, "{kind}");
        let issue = result["issue"].as_str().unwrap();
        for expected in [board.id, &label(first), "shared by", "use separate pins", "Fix"] {
            assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
        }
    }
}

#[test]
fn all_profiles_enforce_esp_input_only_and_external_pulls() {
    let mut checked = 0;
    for board in crate::boards::fixed() {
        let Some((valid, outputs)) = esp_gpio(board.id) else { continue };
        let kind = wiring_kind(board.id).unwrap();
        let pfx = prefix(&kind);
        let input_only = valid & !outputs;
        for pin in (0..64).filter(|pin| input_only & (1u64 << pin) != 0) {
            checked += 1;
            let label = format!("{pfx}{pin}");
            let g = led_graph(&kind, pin as u8);
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], false, "{kind} {label}");
            let issue = result["issue"].as_str().unwrap();
            for expected in [board.id, board.name, &label, "input only", "output-capable", "Fix"] {
                assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
            }
            for active_high in [false, true] {
                let g = contact_graph(&kind, "Pushbutton", pin as u8, active_high, None);
                let result = check(&g).unwrap();
                if board.id == "esp32s2" {
                    assert_eq!(pin, 46);
                    assert_eq!(result["ready"], true, "{}", result["issue"]);
                    let contact = &result["interactive"]["inputs"]["sw"];
                    assert_eq!(contact["pull"], false);
                    assert_eq!(contact["active_high"] == true, active_high);
                } else {
                    assert_eq!(result["ready"], false, "{kind} {label}");
                    let issue = result["issue"].as_str().unwrap();
                    for expected in
                        [board.id, board.name, &label, "needs an external pull resistor", "floating input", "Fix"]
                    {
                        assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
                    }
                }
                let wrong = contact_graph(&kind, "Pushbutton", pin as u8, active_high, Some("opposing"));
                let wrong = check(&wrong).unwrap();
                let issue = wrong["issue"].as_str().unwrap();
                assert!(
                    issue.contains(if active_high { "to GND for a pull-down" } else { "to 3V3 and use INPUT" }),
                    "{issue}"
                );
                assert!(!issue.contains("INPUT_PULL"), "{issue}");
                let direction = if active_high { "pulldown" } else { "pullup" };
                let g = contact_graph(&kind, "Pushbutton", pin as u8, active_high, Some(direction));
                let result = check(&g).unwrap();
                assert_eq!(result["ready"], true, "{}", result["issue"]);
                assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);
                assert_eq!(
                    result["interactive"]["inputs"]["sw"]["active_high"] == true,
                    active_high,
                    "{kind} {label}"
                );
            }
        }
    }
    assert_eq!(checked, 5 * 6 + 1, "five classic profiles and S2 GPIO46");
}

const CLASSIC_ADC: &[(u8, u8, u8)] = &[
    (0, 2, 1),
    (2, 2, 2),
    (4, 2, 0),
    (12, 2, 5),
    (13, 2, 4),
    (14, 2, 6),
    (15, 2, 3),
    (25, 2, 8),
    (26, 2, 9),
    (27, 2, 7),
    (32, 1, 4),
    (33, 1, 5),
    (34, 1, 6),
    (35, 1, 7),
    (36, 1, 0),
    (37, 1, 1),
    (38, 1, 2),
    (39, 1, 3),
];
const S2_ADC: &[(u8, u8, u8)] = &[
    (1, 1, 0),
    (2, 1, 1),
    (3, 1, 2),
    (4, 1, 3),
    (5, 1, 4),
    (6, 1, 5),
    (7, 1, 6),
    (8, 1, 7),
    (9, 1, 8),
    (10, 1, 9),
    (11, 2, 0),
    (12, 2, 1),
    (13, 2, 2),
    (14, 2, 3),
    (15, 2, 4),
    (16, 2, 5),
    (17, 2, 6),
    (18, 2, 7),
    (19, 2, 8),
    (20, 2, 9),
];
const S3_ADC: &[(u8, u8, u8)] = &[
    (1, 1, 0),
    (2, 1, 1),
    (3, 1, 2),
    (4, 1, 3),
    (5, 1, 4),
    (6, 1, 5),
    (7, 1, 6),
    (8, 1, 7),
    (9, 1, 8),
    (10, 1, 9),
    (11, 2, 0),
    (12, 2, 1),
    (13, 2, 2),
    (14, 2, 3),
    (15, 2, 4),
    (16, 2, 5),
    (17, 2, 6),
    (18, 2, 7),
    (19, 2, 8),
    (20, 2, 9),
];
const C3_ADC: &[(u8, u8, u8)] = &[(0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3), (4, 1, 4), (5, 2, 0)];
const C6_ADC: &[(u8, u8, u8)] = &[(0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3), (4, 1, 4), (5, 1, 5), (6, 1, 6)];

/// These pins, or others that the board has if one is missing. UART0 stays free for Serial.
pub(crate) fn usable<const N: usize>(board: &str, wanted: [u8; N]) -> [u8; N] {
    let Some((valid, outputs)) = esp_gpio(board) else { return wanted };
    if wanted.iter().all(|pin| valid & (1 << pin) != 0) {
        return wanted;
    }
    let uart: &[u8] = match crate::boards::find(board).unwrap().pins {
        crate::boards::Pins::Esp32(5, _) => &[20, 21],
        crate::boards::Pins::Esp32(13, _) => &[16, 17],
        _ => &[43, 44],
    };
    let mut free = (0..64).filter(|pin| outputs & (1 << pin) != 0 && !uart.contains(pin));
    std::array::from_fn(|_| free.next().unwrap())
}

/// How a sketch names a pin such as GPIO5.
pub(crate) fn written(board: &str, pin: u8) -> String {
    printed_name(&wiring_kind(board).unwrap(), &format!("GPIO{pin}")).map_or(pin.to_string(), Into::into)
}

fn mapped(board: &str) -> Vec<(u8, u8, u8)> {
    let mut pins: Vec<_> =
        (0..=u8::MAX).filter_map(|pin| esp_adc(board, pin).map(|adc| (pin, adc.unit, adc.channel))).collect();
    pins.sort_unstable();
    pins
}

#[test]
fn esp_adc_mapping_matches_headers_for_each_chip_family_and_profile() {
    for board in ["esp32", "esp32cam", "nodemcu-32s", "esp32doit-devkit-v1", "lolin32"] {
        assert_eq!(mapped(board), CLASSIC_ADC, "{board}");
    }
    assert_eq!(mapped("esp32s2"), S2_ADC);
    assert_eq!(mapped("esp32s3"), S3_ADC);
    assert_eq!(mapped("esp32c3"), C3_ADC);
    assert_eq!(mapped("esp32c6"), C6_ADC);
    assert_eq!(crate::boards::fixed().filter(|b| b.family() == crate::boards::Family::Esp32).count(), 15);
    // Small boards have the channels of their chip at the pins that they have.
    for (board, chip, count) in [
        ("c3-supermini", C3_ADC, 6),
        ("xiao-c3", C3_ADC, 4),
        ("c6-supermini", C6_ADC, 7),
        ("xiao-c6", C6_ADC, 3),
        ("xiao-s3", S3_ADC, 9),
        ("nano-esp32", S3_ADC, 16),
    ] {
        let (valid, _) = esp_gpio(board).unwrap();
        let expected: Vec<_> = chip.iter().copied().filter(|(pin, ..)| valid & (1 << pin) != 0).collect();
        assert_eq!((mapped(board), expected.len()), (expected, count), "{board}");
    }
    for id in ["uno", "nano", "mega2560", "nodemcu", "unknown", ""] {
        assert_eq!(mapped(id), Vec::new(), "{id}");
        assert_eq!(esp_adc_pin(id, EspAdc { unit: 1, channel: 0 }), None);
    }
}

#[test]
fn esp_adc_pins_and_channels_are_unique_valid_and_bidirectional() {
    for board in crate::boards::fixed() {
        let Some((valid, outputs)) = esp_gpio(board.id) else { continue };
        let table = mapped(board.id);
        let mut pins = BTreeSet::new();
        let mut channels = BTreeSet::new();
        for &(pin, unit, channel) in &table {
            assert!(pin < 64);
            assert_ne!(valid & (1u64 << pin), 0, "{} GPIO{pin}", board.id);
            assert!(pins.insert(pin), "{} duplicate GPIO{pin}", board.id);
            assert!(channels.insert((unit, channel)), "{} duplicate ADC{unit} ch{channel}", board.id);
            assert!(matches!(unit, 1 | 2));
            assert!(channel < 10);
            assert_eq!(esp_adc(board.id, pin), Some(EspAdc { unit, channel }));
            assert_eq!(esp_adc_pin(board.id, EspAdc { unit, channel }), Some(pin));
        }
        for unit in 0..=3u8 {
            for channel in 0..=15u8 {
                let expected = table.iter().find(|&&(_, u, c)| u == unit && c == channel).map(|&(pin, _, _)| pin);
                assert_eq!(esp_adc_pin(board.id, EspAdc { unit, channel }), expected);
            }
        }
        for pin in 0..=63u8 {
            let expected =
                table.iter().find(|&&(p, _, _)| p == pin).map(|&(_, unit, channel)| EspAdc { unit, channel });
            assert_eq!(esp_adc(board.id, pin), expected, "{} GPIO{pin}", board.id);
        }
        assert_eq!(esp_adc(board.id, 64), None);
        assert_eq!(esp_adc(board.id, u8::MAX), None);
        let kind = wiring_kind(board.id).unwrap();
        for pin in (0..=63u8).filter(|p| outputs & (1u64 << p) == 0 && valid & (1u64 << p) != 0) {
            assert!(!analog_only(&kind, &format!("uno.GPIO{pin}")));
        }
        if let Some(&(pin, _, _)) = table.iter().find(|&&(p, _, _)| outputs & (1u64 << p) != 0) {
            let g = led_graph(&kind, pin);
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], true, "{} GPIO{pin}: {}", board.id, result["issue"]);
            assert_eq!(result["interactive"]["outputs"]["led"], pin);
        }
    }
    for pin in 34..=39 {
        assert!(esp_adc("esp32", pin).is_some());
        assert_eq!(esp_gpio("esp32").unwrap().1 & (1u64 << pin), 0);
    }
    let classic = mapped("esp32");
    assert!(!classic.contains(&(1, 1, 0)));
    assert_eq!(esp_adc_pin("esp32", EspAdc { unit: 1, channel: 8 }), None);
    assert_eq!(esp_adc_pin("esp32c3", EspAdc { unit: 2, channel: 1 }), None);
    assert_eq!(esp_adc_pin("esp32c6", EspAdc { unit: 2, channel: 0 }), None);
    assert_eq!(esp_adc_pin("esp32s2", EspAdc { unit: 1, channel: 10 }), None);
    assert_eq!(esp_adc_pin("esp32s3", EspAdc { unit: 0, channel: 0 }), None);
    assert!(analog_only(&wiring_kind("nano").unwrap(), "uno.A6"));
    assert!(analog_only(&wiring_kind("nano").unwrap(), "uno.A7"));
}

#[test]
fn esp_adc_mapping_rejects_invalid_endpoints_and_pin_shorts() {
    for (board, bad) in [
        ("esp32", "uno.GPIO40"),
        ("esp32", "uno.GPIO46"),
        ("esp32", "uno.GPIO"),
        ("esp32", "uno.GPIO36x"),
        ("esp32s2", "uno.GPIO22"),
        ("esp32s2", "uno.GPIO47"),
        ("esp32c3", "uno.GPIO22"),
        ("esp32c6", "uno.GPIO31"),
        ("esp32", "uno.A0"),
    ] {
        let kind = wiring_kind(board).unwrap();
        let g = graph(&kind, &[("b", "Pushbutton")], json!([[bad, "b.A"], ["b.B", "uno.GND"]]));
        let error = check(&g).unwrap_err().to_string();
        for expected in ["Unknown pin", bad, "Fix"] {
            assert!(error.contains(expected), "{board} {bad}: missing {expected} in {error}");
        }
    }
    for (board, a, b) in [("esp32", "uno.GPIO36", "uno.GPIO4"), ("esp32s2", "uno.GPIO10", "uno.GPIO11")] {
        let kind = wiring_kind(board).unwrap();
        let g = graph(&kind, &[("sw", "Pushbutton")], json!([[a, "sw.A"], [b, "sw.A"], ["sw.B", "uno.GND"]]));
        let result = check(&g).unwrap();
        assert_eq!(result["ready"], false, "{board}");
        let issue = result["issue"].as_str().unwrap();
        for expected in
            ["Possible MCU pin short", a.strip_prefix("uno.").unwrap(), b.strip_prefix("uno.").unwrap()]
        {
            assert!(issue.contains(expected), "{board}: missing {expected} in {issue}");
        }
    }
}

#[test]
fn esp_adc_pins_remain_digital_and_input_only_rules_still_apply() {
    for board in crate::boards::fixed() {
        let Some((_, outputs)) = esp_gpio(board.id) else { continue };
        let kind = wiring_kind(board.id).unwrap();
        for (pin, mapping) in (0..=63u8).filter_map(|pin| esp_adc(board.id, pin).map(|adc| (pin, adc))) {
            assert!(!analog_only(&kind, &format!("uno.GPIO{pin}")));
            let input = contact_graph(&kind, "Pushbutton", pin, false, Some("pullup"));
            let result = check(&input).unwrap();
            assert_eq!(result["ready"], true, "{} GPIO{pin}: {}", board.id, result["issue"]);
            assert_eq!(result["interactive"]["inputs"]["sw"]["pin"], pin);
            let high = contact_graph(&kind, "Pushbutton", pin, true, Some("pulldown"));
            let result = check(&high).unwrap();
            assert_eq!(result["ready"], true, "{} GPIO{pin} active-high: {}", board.id, result["issue"]);
            let result = check(&led_graph(&kind, pin)).unwrap();
            if outputs & (1u64 << pin) != 0 {
                assert_eq!(result["ready"], true, "{} GPIO{pin} output: {}", board.id, result["issue"]);
                assert_eq!(result["interactive"]["outputs"]["led"], pin);
            } else {
                assert_eq!(result["ready"], false, "{} GPIO{pin}", board.id);
                assert!(result["issue"].as_str().unwrap().contains("input only"));
            }
            assert_eq!(esp_adc(board.id, pin), Some(mapping));
        }
    }
}

#[test]
fn esp_adc_capabilities_separate_physical_mapping_from_driver_availability() {
    assert_eq!(
        esp_adc_capability("esp32c3", 5),
        Some(EspAdcCapability { adc: EspAdc { unit: 2, channel: 0 }, firmware: EspAdcFirmware::Restricted })
    );
    assert_eq!(esp_adc_capability("esp32c3", 5).unwrap().warning(), Some(ESP_ADC2_FIRMWARE_RESTRICTED));
    assert_eq!(
        esp_adc_capability("esp32c3", 0),
        Some(EspAdcCapability {
            adc: EspAdc { unit: 1, channel: 0 },
            firmware: EspAdcFirmware::NoKnownRestriction
        })
    );
    assert_eq!(esp_adc_capability("esp32c3", 0).unwrap().warning(), None);
    assert_eq!(
        esp_adc_capability("esp32", 36),
        Some(EspAdcCapability {
            adc: EspAdc { unit: 1, channel: 0 },
            firmware: EspAdcFirmware::NoKnownRestriction
        })
    );
    assert_eq!(
        esp_adc_capability("esp32", 4),
        Some(EspAdcCapability {
            adc: EspAdc { unit: 2, channel: 0 },
            firmware: EspAdcFirmware::NoKnownRestriction
        })
    );
    assert_eq!(esp_adc_capability("esp32", 23), None);
    assert_eq!(esp_adc_capability("esp32c3", 6), None);
    assert_eq!(esp_adc_capability("esp32c3", 64), None);
    assert_eq!(esp_adc_capability("nano", 0), None);
    assert_eq!(esp_adc_capability("unknown", 0), None);
    for board in crate::boards::fixed() {
        let Some((valid, _)) = esp_gpio(board.id) else { continue };
        for pin in 0..=63u8 {
            let mapped = esp_adc(board.id, pin);
            let capability = esp_adc_capability(board.id, pin);
            assert_eq!(capability.map(|c| c.adc), mapped, "{} GPIO{pin}", board.id);
            if let Some(cap) = capability {
                let c3 = matches!(board.pins, crate::boards::Pins::Esp32(5, _));
                let restricted = c3 && cap.adc.unit == 2;
                assert_eq!(cap.firmware == EspAdcFirmware::Restricted, restricted, "{} GPIO{pin}", board.id);
                assert_eq!(cap.warning().is_some(), restricted, "{} GPIO{pin}", board.id);
            } else {
                assert!(mapped.is_none(), "{} GPIO{pin}", board.id);
            }
            if valid & (1u64 << pin) == 0 {
                assert!(esp_adc_capability(board.id, pin).is_none());
                assert!(esp_gpio_direction(board.id, pin).is_none());
            }
        }
    }
}

#[test]
fn pins_of_a_sketch_have_the_names_of_the_wiring_editor() {
    for (board, written, name) in [
        ("uno", "13", Some("D13")),
        ("uno", "LED_BUILTIN", Some("D13")),
        ("uno", "A0", Some("A0")),
        ("uno", "14", Some("D14")),
        ("uno", "A6", None),
        ("uno", "20", None),
        ("mega2560", "A15", Some("A15")),
        ("mega2560", "69", Some("D69")),
        ("esp32", "4", Some("GPIO4")),
        ("esp32", "GPIO_NUM_23", Some("GPIO23")),
        ("esp32", "24", None),
        // The core decides about these, and not every board has them.
        ("esp32", "A0", None),
        ("esp32", "LED_BUILTIN", None),
        ("esp32", "D1", None),
        ("uno", "D1", None),
        ("nodemcu", "5", Some("GPIO5")),
        ("nodemcu", "D1", Some("GPIO5")),
        ("nodemcu", "D10", Some("GPIO1")),
        // It prints them, but its sketches do not have them.
        ("nodemcu", "RX", None),
        ("nodemcu", "LED_BUILTIN", Some("GPIO2")),
        ("nodemcu", "A0", Some("A0")),
        ("d1-mini", "D8", Some("GPIO15")),
        ("d1-mini", "RX", Some("GPIO3")),
        // Only NodeMCU counts further than D8, and the flash needs GPIO6.
        ("d1-mini", "D9", None),
        ("d1-mini", "6", None),
        ("d1-mini", "A1", None),
        ("esp8266", "5", Some("GPIO5")),
        ("esp8266", "D1", None),
        ("esp8266", "A0", Some("A0")),
        ("uno", "", None),
        ("uno", "999", None),
        ("uno", "+1", None),
        ("no such board", "1", None),
    ] {
        assert_eq!(board_pin(board, written).as_deref(), name, "{board} {written}");
    }
    for board in crate::boards::fixed() {
        let kind = wiring_kind(board.id).unwrap();
        let labels = super::pins::labels(&kind);
        for written in (0..90).map(|n| n.to_string()).chain((0..20).map(|n| format!("A{n}"))) {
            if let Some(name) = board_pin(board.id, &written) {
                assert!(labels.contains(&name), "{} {name}", board.id);
            }
        }
    }
}

#[test]
fn esp8266_boards_have_the_names_that_are_printed_on_them() {
    let names = |board: &str| {
        let kind = wiring_kind(board).unwrap();
        let graph = json!({"version":2,"parts":{"uno":kind},"layout":{"uno":[0,0]},"wires":[]});
        let info = describe(graph.to_string().as_bytes()).unwrap();
        let labels = super::pins::labels(&kind);
        for field in ["pin_names", "pin_notes"] {
            for label in info[field].as_object().unwrap().keys() {
                assert!(labels.contains(label), "{board} has no {label} for {field}");
            }
        }
        (info["pin_names"].clone(), info["pin_notes"].clone())
    };
    let printed = json!({"GPIO16":"D0","GPIO5":"D1","GPIO4":"D2","GPIO0":"D3","GPIO2":"D4","GPIO14":"D5",
        "GPIO12":"D6","GPIO13":"D7","GPIO15":"D8","GPIO3":"RX","GPIO1":"TX"});
    for board in ["nodemcu", "d1-mini"] {
        let (names, notes) = names(board);
        assert_eq!(names, printed, "{board}");
        assert_eq!(notes["A0"], "0 to 3.2 V");
        assert_eq!(notes["GPIO15"], "Must be LOW during start-up");
        // The pin list has one line for the name, the number and the note.
        assert!(notes.as_object().unwrap().values().all(|note| note.as_str().unwrap().chars().count() < 30));
    }
    let (names, notes) = names("esp8266");
    assert_eq!((names, &notes["A0"]), (json!({}), &json!("0 to 1 V only")));
    for board in ["ESP esp32", UNO] {
        assert_eq!((printed_name(board, "GPIO5"), pin_note(board, "GPIO0")), (None, None));
        assert!(!flash_pin(board, "GPIO6"));
    }
    assert_eq!(pin_name("ESP d1-mini", "uno.GPIO5"), "D1 (GPIO5)");
    assert_eq!(pin_name("ESP esp8266", "uno.GPIO5"), "GPIO5");
    assert_eq!(pin_name("ESP d1-mini", "uno.3V3"), "3V3");
    // A part can have such a name too.
    assert_eq!(pin_name("ESP d1-mini", "GPIO5"), "GPIO5");
}

#[test]
fn small_esp32_boards_only_have_the_pins_at_their_edge() {
    let count = |board: &str| esp_gpio(board).unwrap().0.count_ones();
    for (board, chip, pins, printed) in [
        ("c3-supermini", "esp32c3", 13, 0),
        ("c6-supermini", "esp32c6", 20, 2),
        ("xiao-c3", "esp32c3", 11, 11),
        ("xiao-c6", "esp32c6", 11, 11),
        ("xiao-s3", "esp32s3", 11, 11),
        ("nano-esp32", "esp32s3", 22, 22),
    ] {
        let kind = wiring_kind(board).unwrap();
        assert_eq!((count(board), chip_gpio(board)), (pins, chip_gpio(chip)), "{board}");
        assert!(count(chip) > pins);
        let labels = super::pins::labels(&kind);
        assert_eq!(labels.len(), pins as usize + 2);
        let names: BTreeSet<_> = labels.iter().filter_map(|label| printed_name(&kind, label)).collect();
        assert_eq!(names.len(), printed, "{board}");
        // A sketch and an assistant can use every one of them.
        for (label, name) in labels.iter().filter_map(|label| Some((label, printed_name(&kind, label)?))) {
            assert_eq!(board_pin(board, name).as_ref(), Some(label), "{board} {name}");
            assert_eq!(super::pins::wiring_name(&kind, format!("uno.{name}")), format!("uno.{label}"));
        }
    }
    let error = check(&led_graph("ESP xiao-c3", 0)).unwrap_err().to_string();
    assert!(error.contains("Unknown pin uno.GPIO0") && error.contains("GPIO 2–10, 20–21"), "{error}");
    assert_eq!(pin_name("ESP xiao-s3", "uno.GPIO43"), "D6 (GPIO43)");
    // RX and TX come after the numbers.
    let mut pins = ["uno.GPIO17", "uno.GPIO4", "uno.GPIO16", "uno.GPIO1"];
    pins.sort_by_key(|pin| super::pins::pin_order("ESP c6-supermini", pin));
    assert_eq!(pins, ["uno.GPIO1", "uno.GPIO4", "uno.GPIO17", "uno.GPIO16"]);
    for (board, label, taken) in [
        ("xiao-c3", "GPIO21", true),
        ("nano-esp32", "GPIO44", true),
        ("c6-supermini", "GPIO16", true),
        ("xiao-c3", "GPIO2", false),
        // Its Serial is on these pins on the board too.
        ("esp32c3", "GPIO21", false),
        ("d1-mini", "GPIO1", false),
    ] {
        assert_eq!(simulated_serial(&wiring_kind(board).unwrap(), label), taken, "{board} {label}");
    }
}

#[test]
fn sketches_name_the_pins_of_small_boards_like_arduino() {
    for (board, written, pin) in [
        ("c3-supermini", "8", Some("GPIO8")),
        ("c3-supermini", "LED_BUILTIN", Some("GPIO8")),
        ("c3-supermini", "13", None),
        ("c6-supermini", "D10", Some("GPIO14")),
        ("c6-supermini", "10", None),
        ("xiao-c3", "D10", Some("GPIO10")),
        ("xiao-c3", "A0", Some("GPIO2")),
        ("xiao-c3", "2", Some("GPIO2")),
        ("xiao-c3", "GPIO_NUM_2", Some("GPIO2")),
        ("xiao-c3", "LED_BUILTIN", None),
        // Its LED is not at the edge.
        ("xiao-s3", "LED_BUILTIN", None),
        ("xiao-s3", "TX", Some("GPIO43")),
        ("nano-esp32", "13", Some("GPIO48")),
        ("nano-esp32", "LED_BUILTIN", Some("GPIO48")),
        ("nano-esp32", "0", Some("GPIO44")),
        ("nano-esp32", "15", None),
        ("nano-esp32", "17", Some("GPIO1")),
        ("nano-esp32", "A7", Some("GPIO14")),
        ("nano-esp32", "24", Some("GPIO14")),
        ("nano-esp32", "25", None),
        ("nano-esp32", "48", None),
        // It means D5 to Arduino and GPIO5 to the functions of the chip.
        ("nano-esp32", "GPIO_NUM_5", None),
        ("esp32s3", "13", Some("GPIO13")),
        ("esp32s3", "D5", None),
    ] {
        assert_eq!(board_pin(board, written).as_deref(), pin, "{board} {written}");
    }
    for (board, pin) in
        [("esp32c3", true), ("c6-supermini", false), ("c3-supermini", false), ("nano-esp32", false)]
    {
        assert!(can_simulate(board));
        assert_eq!(crate::live::check_pin(board).is_some(), pin, "{board}");
    }
}

/// Compares the tables with the files that sketches are built with.
#[test]
#[ignore = "simulator esp32: pin names of small boards"]
fn pin_names_are_those_of_the_core() {
    let root = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap());
    let folder = root.join("esp32/data/packages/esp32/hardware/esp32/3.3.12/variants");
    for (board, variant) in [
        ("c3-supermini", "makergo_c3_supermini"),
        ("c6-supermini", "makergo_c6_supermini"),
        ("xiao-c3", "XIAO_ESP32C3"),
        ("xiao-c6", "XIAO_ESP32C6"),
        ("xiao-s3", "XIAO_ESP32S3"),
        ("nano-esp32", "arduino_nano_nora"),
    ] {
        let read = |name: &str| std::fs::read_to_string(folder.join(variant).join(name)).unwrap();
        let mut text = read("pins_arduino.h");
        if board == "nano-esp32" {
            // The numbers of the chip come second. Numbers in a sketch go through the other file.
            let remap = read("io_pin_remap.cpp");
            let table = remap.split_once("TO_GPIO_NUMBER[] = {").unwrap().1.split_once("};").unwrap().0;
            for (n, line) in table.lines().filter(|line| line.contains("// [")).enumerate() {
                let gpio = line.trim().split_once(',').unwrap().0;
                // Its RGB LED is not at the edge.
                let expected = (!(14..=16).contains(&n)).then(|| format!("GPIO{gpio}"));
                assert_eq!(board_pin(board, &n.to_string()), expected, "{n}");
            }
            text = text.split_once("#else").unwrap().1.to_owned();
        }
        let mut values = BTreeMap::new();
        for line in text.lines().filter(|line| line.contains(" uint8_t ")) {
            let (name, value) =
                line.split_once(" uint8_t ").unwrap().1.split_once(';').unwrap().0.split_once(" = ").unwrap();
            let value = value.parse::<u8>().ok().or_else(|| values.get(value).copied());
            values.extend(value.map(|value| (name, value)));
        }
        let mut compared = 0;
        let (edge, _) = esp_gpio(board).unwrap();
        for (name, gpio) in values {
            let numbered = name.strip_prefix(['A', 'D']).is_some_and(|n| n.parse::<u8>().is_ok());
            if numbered || matches!(name, "RX" | "TX" | "LED_BUILTIN") {
                let expected = (edge & (1 << gpio) != 0).then(|| format!("GPIO{gpio}"));
                assert_eq!(board_pin(board, name), expected, "{board} {name}");
                compared += 1;
            }
        }
        assert!(compared >= 9, "{board}: {compared}");
    }
}

#[test]
fn esp8266_wiring_explains_pins_that_are_missing_or_shorted() {
    let issue = |wires: Value| {
        let graph = json!({"version":2,"parts":{"uno":"ESP d1-mini","s":"Pushbutton"},
            "layout":{"uno":[0,0],"s":[300,0]},"wires":wires});
        describe(graph.to_string().as_bytes())
            .map(|info| info["issue"].as_str().unwrap().to_owned())
            .unwrap_or_else(|error| error.to_string())
    };
    assert_eq!(
        issue(json!([["uno.GPIO6", "s.A"]])),
        "The flash memory of LOLIN (WEMOS) D1 mini (d1-mini) needs GPIO6. Fix: use another pin \
         (GPIO 0–5, 12–16 or A0 for an analog input)."
    );
    let short = issue(json!([["uno.GPIO5", "s.A"], ["uno.GPIO4", "s.A"], ["s.B", "uno.GND"]]));
    assert!(short.starts_with("Possible MCU pin short: D2 (GPIO4), D1 (GPIO5) on"), "{short}");
    assert_eq!(issue(json!([["uno.A0", "s.A"], ["s.B", "uno.GND"]])), "");
    assert!(issue(json!([["uno.A1", "s.A"]])).starts_with("Unknown pin uno.A1"));
}

#[test]
fn esp_gpio_direction_reports_input_only_and_bidirectional_pins() {
    assert_eq!(esp_gpio_direction("esp32", 36), Some(EspGpioDirection::InputOnly));
    assert_eq!(esp_gpio_direction("esp32", 34), Some(EspGpioDirection::InputOnly));
    assert_eq!(esp_gpio_direction("esp32", 23), Some(EspGpioDirection::InputOutput));
    assert_eq!(esp_gpio_direction("esp32s2", 46), Some(EspGpioDirection::InputOnly));
    assert_eq!(esp_gpio_direction("esp32c3", 5), Some(EspGpioDirection::InputOutput));
    assert_eq!(esp_gpio_direction("esp32c6", 6), Some(EspGpioDirection::InputOutput));
    assert_eq!(esp_gpio_direction("esp32", 40), None);
    assert_eq!(esp_gpio_direction("esp32c3", 22), None);
    assert_eq!(esp_gpio_direction("esp32", 64), None);
    assert_eq!(esp_gpio_direction("uno", 2), None);
    assert_eq!(esp_gpio_direction("unknown", 2), None);
    for board in crate::boards::fixed() {
        let Some((valid, outputs)) = esp_gpio(board.id) else { continue };
        for pin in 0..=63u8 {
            let expected = (valid & (1u64 << pin) != 0).then_some(if outputs & (1u64 << pin) == 0 {
                EspGpioDirection::InputOnly
            } else {
                EspGpioDirection::InputOutput
            });
            assert_eq!(esp_gpio_direction(board.id, pin), expected, "{} GPIO{pin}", board.id);
        }
    }
}
