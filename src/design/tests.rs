use super::*;

fn issue_text(info: &Value) -> String {
    summarize_issues(&issues(info))
}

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
    assert_eq!(before["ready"], true, "{}", issue_text(&before));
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
    assert!(issue_text(&check(&graph).unwrap()).contains("5 V"));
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
    assert!(issue_text(&check(&graph).unwrap()).contains("l.1"));
    let mut graph = digital_parts();
    graph["wires"][11] = json!(["uno.5V", "l.1"]);
    graph["wires"][12] = json!(["Common.GND", "l.2"]);
    graph["wires"].as_array_mut().unwrap().push(json!(["uno.D4", "buzz.+"]));
    let short = issues(&check(&graph).unwrap());
    assert_eq!(short[0].severity, IssueSeverity::Error);
    assert!(short[0].title.contains("5V shorted to GND"), "{short:?}");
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
    let mut graph = json!({
        "version": 2,
        "parts": {
            "uno": "Uno Rev3",
            "sw": "Switch",
            "r2": "Resistor",
            "r1": "Resistor",
            "led": "LED",
            "j": "Junction"
        },
        "layout": {
            "uno": [60, 124],
            "sw": [360, 154],
            "r2": [360, 36],
            "r1": [360, 286],
            "led": [604, 286],
            "j": [0, 0]
        },
        "wires": [
            ["uno.D9", "j.J"],
            ["j.J", "sw.B"],
            ["sw.A", "uno.GND"],
            ["uno.5V", "r2.2"],
            ["sw.B", "r2.1"],
            ["uno.D4", "r1.2"],
            ["r1.1", "led.A"],
            ["led.K", "uno.GND"]
        ]
    });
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
    let a_issues = issues(&a);
    assert_eq!(a_issues[0].severity, IssueSeverity::Error);
    assert!(a_issues[0].title.contains("when switches close"), "{a_issues:?}");
    plan["layout"]["s"] = json!([-5, 0]);
    plan["wires"] = json!([["uno.GND", "s.B"], ["s.A", "uno.5V"], ["s.B", "b.-"]]);
    let b = check(&plan).unwrap();
    assert_eq!(a["connectivity_sha256"], b["connectivity_sha256"]);
    plan["wires"] = json!([["uno.5V", "b.+"], ["b.+", "uno.3V3"]]);
    let rail_issues = issues(&check(&plan).unwrap());
    assert_eq!(rail_issues[0].severity, IssueSeverity::Error);
    assert!(rail_issues[0].title.contains("5V shorted to 3V3"), "{rail_issues:?}");
    assert_eq!(rail_issues[0].targets, ["uno.5V", "uno.3V3"]);
    plan["wires"] = json!([]);
    let unwired = issues(&check(&plan).unwrap());
    assert_eq!(unwired.len(), 2, "{unwired:?}");
    assert!(unwired.iter().all(|item| item.severity == IssueSeverity::Incomplete));
    assert_eq!(unwired[0].title, "b has 2 unwired pins");
    assert_eq!(unwired[0].targets, ["b.+", "b.-"]);
    assert_eq!(unwired[1].title, "s has 2 unwired pins");
    assert_eq!(unwired[1].targets, ["s.A", "s.B"]);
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
        plan["parts"][&id] = json!("LED");
        plan["layout"][&id] = json!([0, 0]);
    }
    assert!(check(&plan).is_ok(), "circuits have no part count limit");
    plan["parts"]["a".repeat(MAX_ID + 1)] = json!("LED");
    plan["layout"]["a".repeat(MAX_ID + 1)] = json!([0, 0]);
    assert!(check(&plan).is_err());
    assert!(describe(&[b' '; 65537]).is_err());
}

#[test]
fn static_checks_flag_shorts_and_polarity() {
    let mut plan = design();
    plan["parts"]["b"] = json!("LED");
    plan["wires"] = json!([["b.A", "uno.GND"], ["b.K", "uno.5V"]]);
    let list = issues(&check(&plan).unwrap());
    assert_eq!(list[0].severity, IssueSeverity::Error);
    assert_eq!(list[0].targets, ["b"]);
    assert!(list[0].title.contains("reverse-biased"), "{list:?}");
    // Unwired part `s` is reported alongside the error, ordered below it.
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].severity, IssueSeverity::Incomplete);
    assert_eq!(list[1].title, "s has 2 unwired pins");

    plan["wires"] = json!([["uno.D2", "uno.D3"]]);
    let list = issues(&check(&plan).unwrap());
    assert_eq!(list[0].severity, IssueSeverity::Error);
    assert_eq!(list[0].targets, ["uno.D2", "uno.D3"]);
    assert!(list[0].title.contains("Possible MCU pin short"), "{list:?}");

    plan["wires"] = json!([["b.A", "b.K"]]);
    let list = issues(&check(&plan).unwrap());
    assert_eq!(list[0].severity, IssueSeverity::Error);
    assert_eq!(list[0].targets, ["b"]);
    assert!(list[0].title.contains("LED b is shorted"), "{list:?}");

    // A shorted LED on a shorted rail net should not also claim it is reverse-biased.
    plan["wires"] = json!([["b.A", "b.K"], ["b.A", "uno.GND"], ["b.K", "uno.5V"]]);
    let list = issues(&check(&plan).unwrap());
    assert!(!list.iter().any(|item| item.title.contains("reverse-biased")), "{list:?}");
}

#[test]
fn diagnostics_omit_jargon_and_group_unwired_pins_by_part() {
    let mut g = graph(UNO, &[("MATRIX1", "LED matrix"), ("LED1", "LED")], json!([["LED1.A", "uno.D5"]]));
    g["parts"]["R1"] = json!("Resistor");
    g["layout"]["R1"] = json!([200, 100]);
    let info = check(&g).unwrap();
    let list = issues(&info);
    assert_eq!(list.len(), 3, "{list:?}");
    assert!(list.iter().all(|i| i.severity == IssueSeverity::Incomplete));
    assert_eq!(list[0].title, "LED1.K is unwired");
    assert_eq!(list[0].targets, ["LED1.K"]);
    assert_eq!(list[1].title, "MATRIX1 has 5 unwired pins");
    assert_eq!(list[1].targets, ["MATRIX1.CLK", "MATRIX1.CS", "MATRIX1.DIN", "MATRIX1.GND", "MATRIX1.VCC"]);
    assert_eq!(list[2].title, "R1 has 2 unwired pins");
    let summary = summarize_issues(&list);
    assert!(!summary.contains("F5 digital"), "{summary}");
    assert!(!summary.contains("(uno)"), "{summary}");
    assert!(summary.ends_with("(+2 more)"), "{summary}");
}

#[test]
fn unwired_parts_do_not_hide_digital_issues_on_wired_parts_and_multiple_issues_collect() {
    // Exact diode-without-resistor + unrelated unwired parts scenario.
    let mut g = graph(
        UNO,
        &[("D1", "Diode"), ("R1", "Resistor"), ("MATRIX1", "LED matrix")],
        json!([["uno.D0", "D1.A"], ["D1.K", "uno.GND"]]),
    );
    let info = check(&g).unwrap();
    assert_eq!(info["ready"], false);
    let list = issues(&info);
    assert!(
        list.iter()
            .any(|i| i.severity == IssueSeverity::Warning && i.title.contains("D1 needs a series resistor")),
        "expected D1 warning alongside unwired parts, got: {list:?}"
    );
    assert_eq!(list.iter().filter(|i| i.severity == IssueSeverity::Incomplete).count(), 2);

    // Two wired outputs both missing resistors are reported together instead of one at a time.
    g = graph(
        UNO,
        &[("L1", "LED"), ("L2", "Diode")],
        json!([["uno.D2", "L1.A"], ["L1.K", "uno.GND"], ["uno.D3", "L2.A"], ["L2.K", "uno.GND"]]),
    );
    let list = issues(&check(&g).unwrap());
    assert!(list.iter().any(|i| i.title.contains("L1 needs a series resistor")), "{list:?}");
    assert!(list.iter().any(|i| i.title.contains("L2 needs a series resistor")), "{list:?}");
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
fn boards_without_a_simulator_have_no_plan_but_wiring_checks() {
    let boards: Vec<_> = crate::boards::fixed().filter(|b| !can_simulate(b.id)).collect();
    assert_eq!(boards.len(), 3);
    for board in boards {
        let kind = wiring_kind(board.id).unwrap();
        for pin in [0, 5, 12, 16] {
            let result = check(&led_graph(&kind, pin)).unwrap();
            assert_eq!((&result["ready"], &result["interactive"]), (&json!(false), &Value::Null), "{kind}");
            assert!(issues(&result).is_empty(), "{kind} GPIO{pin}");
        }
        for (pin, reason) in
            [(6, "The flash memory of"), (11, "The flash memory of"), (17, "Unknown pin uno.GPIO17")]
        {
            let error = check(&led_graph(&kind, pin)).unwrap_err().to_string();
            assert!(error.starts_with(reason), "{kind}: {error}");
        }
        let short = json!([["uno.GPIO4", "sw.A"], ["uno.GPIO5", "sw.A"], ["sw.B", "uno.GND"]]);
        let result = check(&graph(&kind, &[("sw", "Pushbutton")], short)).unwrap();
        let list = issues(&result);
        let pins = ["uno.GPIO4", "uno.GPIO5"].map(|pin| pin_name(&kind, pin)).join(" and ");
        assert_eq!(list[0].severity, IssueSeverity::Error);
        assert!(list[0].title.starts_with(&format!("Possible MCU pin short: {pins}")), "{list:?}");
    }
}

#[test]
fn all_profiles_validate_gpio_modes_conflicts_and_invalid_pins() {
    for id in ["uno", "mega2560", "esp32", "esp32s3", "esp32c3"] {
        let board = crate::boards::find(id).unwrap();
        let kind = wiring_kind(board.id).unwrap();
        let pfx = prefix(&kind);
        let label = |pin: u8| format!("{pfx}{pin}");

        let [lamp, first, second, third, fourth] = usable(board.id, [13, 2, 3, 4, 5]);

        let g = led_graph(&kind, lamp);
        let result = check(&g).unwrap();
        assert_eq!(result["ready"], true, "{}", issue_text(&result));
        assert_eq!(result["interactive"]["outputs"]["led"], lamp);

        for (component, pin, toggle) in [("Pushbutton", first, false), ("Switch", second, true)] {
            let g = contact_graph(&kind, component, pin, false, None);
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], true, "{}", issue_text(&result));
            let contact = &result["interactive"]["inputs"]["sw"];
            assert_eq!(contact["pin"], pin);
            assert_eq!(contact["pull"], false);
            assert_eq!(contact["toggle"], toggle);
            assert!(contact.get("active_high").is_none());
        }

        let g = contact_graph(&kind, "Pushbutton", third, false, Some("pullup"));
        let result = check(&g).unwrap();
        assert_eq!(result["ready"], true, "{}", issue_text(&result));
        assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);
        assert!(result["interactive"]["inputs"]["sw"].get("active_high").is_none());

        let esp = esp_gpio(board.id).is_some();
        let g = contact_graph(&kind, "Pushbutton", fourth, true, None);
        let result = check(&g).unwrap();
        if esp {
            assert_eq!(result["ready"], true, "{}", issue_text(&result));
            let contact = &result["interactive"]["inputs"]["sw"];
            assert_eq!(contact["pull"], false);
            assert_eq!(contact["active_high"], true);
        } else {
            assert_eq!(result["ready"], false);
            assert!(result["interactive"].is_null());
            let issue = issue_text(&result);
            for expected in [&label(fourth), "pull-down resistor to GND", "AVR has no internal pull-down"] {
                assert!(issue.contains(expected), "{kind}: missing {expected:?} in {issue}");
            }
        }
        let g = contact_graph(&kind, "Pushbutton", fourth, true, Some("pulldown"));
        let result = check(&g).unwrap();
        assert_eq!(result["ready"], true, "{}", issue_text(&result));
        assert_eq!(result["interactive"]["inputs"]["sw"]["active_high"], true);
        assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);

        for active_high in [true, false] {
            let g = contact_graph(&kind, "Pushbutton", fourth, active_high, Some("opposing"));
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], false, "{kind} active_high={active_high}");
            let list = issues(&result);
            assert_eq!(list[0].severity, IssueSeverity::Warning);
            assert!(list[0].title.contains("Conflicting pull resistor"), "{list:?}");
            assert!(list[0].targets.iter().any(|t| t == &format!("uno.{}", label(fourth))), "{list:?}");
        }

        let rail = if low_voltage(&kind) { "3V3" } else { "5V" };
        for (common, target) in [("GND", rail), (rail, "GND")] {
            let mut g = two_pull_graph(&kind, third);
            g["wires"][1][1] = json!(format!("uno.{common}"));
            g["wires"][3][1] = json!(format!("uno.{target}"));
            let result = check(&g).unwrap();
            assert_eq!(result["ready"], false, "{kind}");
            let issue = issue_text(&result);
            assert!(
                issue.contains("Conflicting pull resistors") && issue.contains(&format!("from sw.A to {target}")),
                "{issue}"
            );
            assert!(!issue.contains("internal pull"), "{issue}");
        }

        let mut g = led_graph(&kind, lamp);
        let bad = if esp { "GPIO63".to_owned() } else { format!("D{}", gpio_count(board.id).unwrap()) };
        g["wires"] = json!([[format!("uno.{bad}"), "r.1"], ["r.2", "led.A"], ["led.K", "uno.GND"]]);
        let error = check(&g).unwrap_err().to_string();
        assert!(error.contains("Unknown pin") && error.contains(&bad), "{error}");

        let lamp_pin = format!("uno.{}", label(lamp));
        let mut no_resistor = graph(&kind, &[("led", "LED")], json!([[lamp_pin, "led.A"], ["led.K", "uno.GND"]]));
        no_resistor["properties"] = json!({"led":{"color":"red"}});
        let result = check(&no_resistor).unwrap();
        assert_eq!(result["ready"], false, "{kind}");
        assert!(issue_text(&result).contains("series resistor"));

        let shared_pin = format!("uno.{}", label(first));
        let shared = graph(
            &kind,
            &[("a", "Pushbutton"), ("b", "Pushbutton")],
            json!([[shared_pin.clone(), "a.A"], ["a.B", "uno.GND"], [shared_pin, "b.A"], ["b.B", "uno.GND"]]),
        );
        let result = check(&shared).unwrap();
        assert_eq!(result["ready"], false, "{kind}");
        assert!(issue_text(&result).contains("shared by"));
    }
}

#[test]
fn all_profiles_enforce_esp_input_only_and_external_pulls() {
    for (id, pin) in [("esp32", 34u8), ("esp32s2", 46u8)] {
        let board = crate::boards::find(id).unwrap();
        let kind = wiring_kind(board.id).unwrap();
        let label = format!("GPIO{pin}");
        let result = check(&led_graph(&kind, pin)).unwrap();
        assert_eq!(result["ready"], false, "{kind} {label}");
        assert!(issue_text(&result).contains("input-only"));
        for active_high in [false, true] {
            let result = check(&contact_graph(&kind, "Pushbutton", pin, active_high, None)).unwrap();
            if id == "esp32s2" {
                assert_eq!(result["ready"], true, "{}", issue_text(&result));
                let contact = &result["interactive"]["inputs"]["sw"];
                assert_eq!(contact["pull"], false);
                assert_eq!(contact["active_high"] == true, active_high);
            } else {
                assert_eq!(result["ready"], false, "{kind} {label}");
                assert!(issue_text(&result).contains("needs an external pull resistor"));
            }
            let wrong = check(&contact_graph(&kind, "Pushbutton", pin, active_high, Some("opposing"))).unwrap();
            let issue = issue_text(&wrong);
            assert!(
                issue.contains(if active_high { "to GND for a pull-down" } else { "to 3V3 and use INPUT" }),
                "{issue}"
            );
            let direction = if active_high { "pulldown" } else { "pullup" };
            let result = check(&contact_graph(&kind, "Pushbutton", pin, active_high, Some(direction))).unwrap();
            assert_eq!(result["ready"], true, "{}", issue_text(&result));
            assert_eq!(result["interactive"]["inputs"]["sw"]["pull"], true);
            assert_eq!(result["interactive"]["inputs"]["sw"]["active_high"] == true, active_high);
        }
    }
}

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

#[test]
fn esp_adc_pins_remain_digital_and_input_only_rules_still_apply() {
    for id in ["esp32", "esp32s2", "esp32s3", "esp32c3", "esp32c6"] {
        let (_, outputs) = esp_gpio(id).unwrap();
        let kind = wiring_kind(id).unwrap();
        for (pin, mapping) in (0..=63u8).filter_map(|pin| esp_adc(id, pin).map(|adc| (pin, adc))) {
            assert!(!analog_only(&kind, &format!("uno.GPIO{pin}")));
            let input = contact_graph(&kind, "Pushbutton", pin, false, Some("pullup"));
            let result = check(&input).unwrap();
            assert_eq!(result["ready"], true, "{id} GPIO{pin}: {}", issue_text(&result));
            assert_eq!(result["interactive"]["inputs"]["sw"]["pin"], pin);
            let high = contact_graph(&kind, "Pushbutton", pin, true, Some("pulldown"));
            let result = check(&high).unwrap();
            assert_eq!(result["ready"], true, "{id} GPIO{pin} active-high: {}", issue_text(&result));
            let result = check(&led_graph(&kind, pin)).unwrap();
            if outputs & (1u64 << pin) != 0 {
                assert_eq!(result["ready"], true, "{id} GPIO{pin} output: {}", issue_text(&result));
                assert_eq!(result["interactive"]["outputs"]["led"], pin);
            } else {
                assert_eq!(result["ready"], false, "{id} GPIO{pin}");
                assert!(issue_text(&result).contains("input-only"));
            }
            assert_eq!(esp_adc(id, pin), Some(mapping));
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
            .map(|info| issue_text(&info))
            .unwrap_or_else(|error| error.to_string())
    };
    assert_eq!(
        issue(json!([["uno.GPIO6", "s.A"]])),
        "The flash memory of LOLIN (WEMOS) D1 mini (d1-mini) needs GPIO6. Fix: use another pin \
         (GPIO 0–5, 12–16 or A0 for an analog input)."
    );
    let short = issue(json!([["uno.GPIO5", "s.A"], ["uno.GPIO4", "s.A"], ["s.B", "uno.GND"]]));
    assert!(short.starts_with("Possible MCU pin short: D2 (GPIO4) and D1 (GPIO5)"), "{short}");
    assert_eq!(issue(json!([["uno.A0", "s.A"], ["s.B", "uno.GND"]])), "");
    assert!(issue(json!([["uno.A1", "s.A"]])).starts_with("Unknown pin uno.A1"));
}
