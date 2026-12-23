use super::*;

/// A circuit on a board from `(id, kind)` pairs and `"a - b"` wires.
fn on(board: &str, parts: &[(&str, &str)], wires: &[&str], properties: Value) -> Value {
    let mut graph = json!({"version":2,"parts":{"uno":board},"layout":{"uno":[0,0]},"properties":properties});
    for (id, kind) in parts {
        graph["parts"][id] = json!(kind);
        graph["layout"][id] = json!([0, 0]);
    }
    graph["wires"] = wires.iter().map(|wire| json!(wire.split_once(" - ").unwrap())).collect();
    graph
}
fn uno(parts: &[(&str, &str)], wires: &[&str], properties: Value) -> Value {
    on(UNO, parts, wires, properties)
}
fn bench(graph: &Value) -> Bench {
    Bench::new(graph.to_string().as_bytes()).unwrap()
}
fn check(graph: &Value) -> Check {
    bench(graph).check(&Settings::new()).unwrap()
}
fn values(graph: &Value, chosen: &[(&str, Setting)]) -> Values {
    bench(graph).values(&chosen.iter().map(|(key, setting)| (key.to_string(), *setting)).collect()).unwrap()
}
fn volts<'a>(values: &'a Values, pin: &str) -> &'a Net {
    values.nets.iter().find(|net| net.pins.iter().any(|p| p == pin)).unwrap()
}
fn find<'a>(findings: &'a [Finding], problem: Problem, subject: &str) -> &'a Finding {
    let found = findings.iter().find(|f| f.problem == problem && f.subject == subject);
    found.unwrap_or_else(|| panic!("no {problem:?} of {subject} in {findings:#?}"))
}
fn close(value: f64, expected: f64) {
    assert!((value - expected).abs() <= 1e-6 * expected.abs().max(1.), "{value} is not {expected}");
}
const HIGH: Setting = Setting::Drive(Drive::High);
const LOW: Setting = Setting::Drive(Drive::Low);
const LED: [(&str, &str); 2] = [("r", "Resistor"), ("l", "LED")];
const LED_WIRES: [&str; 3] = ["uno.D3 - r.1", "r.2 - l.A", "l.K - uno.GND"];

/// Every example circuit that comes with SiFlux.
fn fixtures() -> Vec<(String, Value)> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut found = vec![];
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|end| end == "json") {
            let graph: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            if graph["version"] == 2 {
                found.push((path.file_name().unwrap().to_string_lossy().into_owned(), graph));
            }
        }
    }
    assert!(found.len() >= 8, "{}", found.len());
    found
}

#[test]
fn examples_have_nothing_to_complain_about() {
    for (name, graph) in fixtures() {
        let check = check(&graph);
        assert!(check.findings.is_empty() && check.complete && check.states > 0, "{name}: {:#?}", check.findings);
    }
}

#[test]
fn roles_agree_with_the_plan_of_a_run() {
    for (name, graph) in fixtures() {
        let report = describe(graph.to_string().as_bytes()).unwrap();
        let bench = bench(&graph);
        let prefix = prefix(report["graph"]["parts"]["uno"].as_str().unwrap());
        for (id, pin) in report["interactive"]["outputs"].as_object().unwrap() {
            assert_eq!(bench.roles[&format!("uno.{prefix}{pin}")], Role::Output, "{name} {id}");
        }
        for (id, input) in report["interactive"]["inputs"].as_object().unwrap() {
            let pull = match (input["pull"] == true, input["active_high"] == true) {
                (true, _) => Drive::Floating,
                (false, true) => Drive::PullDown,
                (false, false) => Drive::PullUp,
            };
            assert_eq!(bench.roles[&format!("uno.{prefix}{}", input["pin"])], Role::Input(pull), "{name} {id}");
        }
    }
}

/// Blocks on their own give what the whole circuit gives.
#[test]
fn values_match_the_solver_for_whole_circuits() {
    for (name, graph) in fixtures() {
        let values = values(&graph, &[]);
        let trace = analyze(graph.to_string().as_bytes(), &values.states, Analysis::Dc).unwrap();
        for (net, expected) in trace.nets.iter().zip(&trace.samples[0].volts) {
            let found = volts(&values, &net[0]);
            match found.volts {
                Some(volts) => assert!((volts - expected).abs() < 1e-6, "{name} {net:?}: {volts} {expected}"),
                None => panic!("{name}: no voltage for {net:?}"),
            }
        }
        for (branch, amps) in trace.branches.iter().zip(&trace.samples[0].amps) {
            let sign = if owner(branch) == "uno" { -1. } else { 1. };
            assert!((values.amps[branch] - sign * amps).abs() < 1e-9, "{name} {branch}");
        }
    }
}

#[test]
fn too_much_current_names_the_state_and_a_checked_resistor() {
    let mut graph = uno(&LED, &LED_WIRES, json!({"r":{"ohms":47}}));
    let found = check(&graph);
    assert!(found.complete && found.states == 2);
    let amps = (5. - 1.8) / (25. + 47. + 10.);
    let led = find(&found.findings, Problem::PartCurrent, "l");
    close(led.value.unwrap(), amps);
    assert_eq!((led.severity, led.limit, led.unit), (Severity::Error, Some(0.03), "A"));
    assert_eq!(led.when, Settings::from([("uno.D3".into(), HIGH)]));
    assert_eq!(led.text, "l gets 39 mA when D3 is HIGH. The limit is 30 mA.");
    assert_eq!(led.fix, "Use 150 Ω for r.");
    let pin = find(&found.findings, Problem::PinCurrent, "uno.D3");
    assert_eq!(pin.severity, Severity::Warning, "between 20 and 40 mA");
    assert_eq!(pin.text, "D3 gives 39 mA when D3 is HIGH. Up to 20 mA is recommended.");
    assert!(pin.source.contains("ATmega328P"));
    let change = led.change.clone().unwrap();
    assert_eq!((change.part.as_str(), change.ohms), ("r", 150));
    graph["properties"]["r"]["ohms"] = json!(change.ohms);
    assert!(check(&graph).findings.is_empty());
    // One standard value less would not do.
    graph["properties"]["r"]["ohms"] = json!(120);
    assert_eq!(find(&check(&graph).findings, Problem::PartCurrent, "l").severity, Severity::Warning);

    // Without a resistor there is no value to change.
    let bare = uno(&[("l", "LED")], &["uno.D3 - l.A", "l.K - uno.GND"], json!({}));
    let found = check(&bare);
    let led = find(&found.findings, Problem::PartCurrent, "l");
    assert!(led.change.is_none() && led.fix.contains("resistor in series"), "{led:?}");
}

#[test]
fn an_led_to_the_supply_lights_while_the_pin_is_low() {
    let graph = uno(&LED, &["uno.5V - l.A", "l.K - r.1", "r.2 - uno.D3"], json!({"r":{"ohms":10}}));
    let found = check(&graph);
    let pin = find(&found.findings, Problem::PinCurrent, "uno.D3");
    assert_eq!(pin.when, Settings::from([("uno.D3".into(), LOW)]));
    assert_eq!(pin.text, "D3 takes in 71.1 mA when D3 is LOW. The limit is 40 mA.");
    // The usual state shows outputs HIGH, where this LED is dark. Any other can be asked for.
    assert!(values(&graph, &[]).amps["l"] < 1e-6);
    let low = values(&graph, &[("uno.D3", LOW)]);
    close(low.amps["l"], 3.2 / 45.);
    close(low.amps["uno.D3"], -3.2 / 45.);
    close(low.amps["uno.5V"], 3.2 / 45.);
    assert_eq!(low.states["uno.D3"], LOW);
    assert!(find(&low.findings, Problem::PinCurrent, "uno.D3").when.is_empty());
}

#[test]
fn unfinished_circuits_keep_the_values_they_have() {
    // One LED is complete, one lacks its cathode, one resistor is not wired at all.
    let parts = [&LED[..], &[("r2", "Resistor"), ("l2", "LED"), ("spare", "Resistor")]].concat();
    let wires = [&LED_WIRES[..], &["uno.D4 - r2.1", "r2.2 - l2.A"]].concat();
    let graph = uno(&parts, &wires, json!({}));
    let found = values(&graph, &[]);
    close(found.amps["l"], 3.2 / 365.);
    assert!(found.amps["l2"].abs() < 1e-9);
    close(volts(&found, "l2.A").volts.unwrap(), 5.);
    let open = find(&found.findings, Problem::Unwired, "l2");
    assert_eq!((open.severity, open.text.as_str()), (Severity::Note, "l2.K is not connected."));
    assert_eq!(find(&found.findings, Problem::Unwired, "spare").text, "spare is not wired.");
    assert_eq!(check(&graph).findings.len(), 2);
    // An empty board and a missing GND wire are no errors.
    assert!(values(&uno(&[], &[], json!({})), &[]).findings.is_empty());
    let found = values(&uno(&[("r", "Resistor")], &["uno.D3 - r.1"], json!({})), &[]);
    close(volts(&found, "r.2").volts.unwrap(), 5.);
}

#[test]
fn a_potentiometer_can_be_a_plain_variable_resistor() {
    let graph = uno(
        &[("p", "Potentiometer"), ("l", "LED")],
        &["uno.D3 - p.1", "p.W - l.A", "l.K - uno.GND"],
        json!({"p":{"ohms":1000}}),
    );
    let found = check(&graph);
    assert_eq!(find(&found.findings, Problem::Unwired, "p").text, "p.2 is not connected.");
    // At the end of the track only the pin limits the current.
    let led = find(&found.findings, Problem::PartCurrent, "l");
    assert_eq!(led.when, Settings::from([("p".into(), Setting::Level(0.)), ("uno.D3".into(), HIGH)]));
    assert!(led.text.contains("when p is at 0 % and D3 is HIGH"), "{}", led.text);
    assert_eq!(find(&found.findings, Problem::PartCurrent, "p").source, "Bourns 3362, 0.5 W");
}

#[test]
fn a_circuit_of_its_own_counts_from_its_battery() {
    let graph = uno(
        &[&LED[..], &[("b", "Battery"), ("r2", "Resistor"), ("l2", "LED")]].concat(),
        &[&LED_WIRES[..], &["b.+ - r2.1", "r2.2 - l2.A", "l2.K - b.-"]].concat(),
        json!({}),
    );
    let found = values(&graph, &[]);
    close(found.amps["l2"], 3.2 / 340.);
    let plus = volts(&found, "b.+");
    assert_eq!((plus.volts, plus.zero.as_deref()), (Some(5.), Some("b.-")));
    assert_eq!(volts(&found, "r.2").zero, None);
    // Without a battery nothing sets a voltage, and none is made up.
    let graph = uno(&[("r", "Resistor")], &["r.1 - uno.A0"], json!({}));
    let found = check(&graph);
    assert_eq!(volts(&values(&graph, &[]), "r.2").volts, None);
    assert_eq!(find(&found.findings, Problem::Floating, "uno.A0").severity, Severity::Warning);
}

#[test]
fn inputs_that_float_are_found_in_the_state_that_leaves_them_open() {
    let parts = [("s", "Pushbutton"), ("r", "Resistor")];
    let graph = uno(&parts[..1], &["uno.D2 - s.A", "s.B - uno.5V"], json!({}));
    let found = check(&graph);
    let input = find(&found.findings, Problem::Floating, "uno.D2");
    assert_eq!(input.text, "Nothing sets the voltage of D2 when s is open.");
    assert_eq!(input.fix, "Wire a resistor, for example 10 kΩ, from D2 to GND or 5V.");
    let pulled =
        uno(&parts, &["uno.D2 - s.A", "s.B - uno.5V", "s.A - r.1", "r.2 - uno.GND"], json!({"r":{"ohms":10000}}));
    assert!(check(&pulled).findings.is_empty());
    let esp = |pin: &str| {
        let wires = [format!("uno.{pin} - s.A"), "s.B - uno.GND".to_owned()];
        check(&on("ESP esp32", &parts[..1], &[&wires[0], &wires[1]], json!({})))
    };
    assert!(esp("GPIO4").findings.is_empty(), "it has a pull-up");
    find(&esp("GPIO34").findings, Problem::Floating, "uno.GPIO34");
}

#[test]
fn shorts_and_conflicts_stay_in_their_block() {
    let graph = uno(
        &[&LED[..], &[("s", "Switch"), ("b", "Battery"), ("c", "Battery")]].concat(),
        &[&LED_WIRES[..], &["uno.5V - s.A", "s.B - uno.GND", "b.+ - c.+", "b.- - c.-"]].concat(),
        json!({"c":{"millivolts":9000}}),
    );
    let found = check(&graph);
    let short = find(&found.findings, Problem::Short, "uno.5V");
    assert_eq!(short.text, "Short circuit: 5V would give 500 A when s is closed.");
    let clash = find(&found.findings, Problem::Unsolved, "b");
    assert_eq!(clash.text, "b and c hold the same points at fixed voltages.");
    assert!(clash.fix.starts_with("Remove one of them"), "{}", clash.fix);
    assert_eq!(found.findings.len(), 2, "{:#?}", found.findings);
    let shown = values(&graph, &[]);
    close(shown.amps["l"], 3.2 / 365.);
    assert_eq!(volts(&shown, "b.+").volts, None);

    let found = check(&uno(&LED, &[&LED_WIRES[..], &["uno.5V - uno.GND"]].concat(), json!({})));
    assert_eq!(find(&found.findings, Problem::Short, "uno.5V").fix, "Remove a wire between 5V and GND.");
    let shown = values(&uno(&LED, &[&LED_WIRES[..], &["uno.5V - uno.GND"]].concat(), json!({})), &[]);
    assert!(shown.nets.iter().all(|net| net.volts.is_none()) && shown.amps.is_empty());
}

#[test]
fn board_limits_add_up_over_all_blocks() {
    // Each LED takes less than 20 mA, and all of them more than the chip can give.
    let (mut parts, mut wires, mut properties) = (vec![], vec![], json!({}));
    for pin in 2..14 {
        parts.extend([(format!("r{pin}"), "Resistor"), (format!("l{pin}"), "LED")]);
        wires.extend([
            format!("uno.D{pin} - r{pin}.1"),
            format!("r{pin}.2 - l{pin}.A"),
            format!("l{pin}.K - uno.GND"),
        ]);
        properties[format!("r{pin}")] = json!({"ohms":130});
    }
    let parts: Vec<_> = parts.iter().map(|(id, kind)| (id.as_str(), *kind)).collect();
    let wires: Vec<_> = wires.iter().map(String::as_str).collect();
    let found = check(&uno(&parts, &wires, properties));
    assert!(found.complete && found.states == 24, "blocks are independent: {}", found.states);
    assert_eq!(found.findings.len(), 1, "{:#?}", found.findings);
    let chip = find(&found.findings, Problem::ChipCurrent, "uno");
    close(chip.value.unwrap(), 12. * 3.2 / 165.);
    assert_eq!(chip.text, "All pins together give up to 233 mA. The limit is 200 mA.");

    let load = |rail: &str, ohms: u32| {
        let wires = [format!("uno.{rail} - m.+"), "m.- - uno.GND".to_owned()];
        check(&uno(&[("m", "DC motor")], &[&wires[0], &wires[1]], json!({"m":{"ohms":ohms}})))
    };
    assert!(load("3V3", 100).findings.is_empty());
    let weak = load("3V3", 30);
    let supply = find(&weak.findings, Problem::SupplyCurrent, "uno.3V3");
    assert_eq!((supply.severity, supply.limit), (Severity::Error, Some(0.05)));
    let strong = load("5V", 5);
    assert_eq!(find(&strong.findings, Problem::SupplyCurrent, "uno.5V").severity, Severity::Warning);
}

#[test]
fn parts_and_pins_have_their_own_limits() {
    let battery = |parts: &[(&str, &str)], wires: &[&str], mut properties: Value| {
        properties["b"] = json!({"millivolts":12000});
        let parts = [&[("b", "Battery")], parts].concat();
        check(&uno(&parts, &[&["b.- - uno.GND"], wires].concat(), properties)).findings
    };
    let heat = battery(&[("r", "Resistor")], &["b.+ - r.1", "r.2 - uno.GND"], json!({"r":{"ohms":100}}));
    let resistor = find(&heat, Problem::PartPower, "r");
    assert_eq!(resistor.text, "r turns 1.44 W into heat. The limit is 250 mW.");
    assert_eq!(resistor.change, Some(Change { part: "r".into(), ohms: 680 }));

    let backwards = battery(&LED, &["b.+ - l.K", "l.A - r.1", "r.2 - uno.GND"], json!({}));
    assert_eq!(
        find(&backwards, Problem::ReverseVoltage, "l").text,
        "l blocks 12 V the wrong way round. The limit is 5 V."
    );

    let zener = battery(
        &[("z", "Zener diode"), ("r", "Resistor")],
        &["b.+ - r.1", "r.2 - z.K", "z.A - uno.GND"],
        json!({"r":{"ohms":47}}),
    );
    let hot = find(&zener, Problem::PartPower, "z");
    assert!(hot.severity == Severity::Error && hot.value.unwrap() > 0.6, "{hot:?}");

    let divider = |lower: u32| {
        battery(
            &[("r", "Resistor"), ("q", "Resistor")],
            &["b.+ - r.1", "r.2 - uno.A0", "r.2 - q.1", "q.2 - uno.GND"],
            json!({"r":{"ohms":10000},"q":{"ohms":lower}}),
        )
    };
    assert!(divider(6800).is_empty());
    assert_eq!(find(&divider(7500), Problem::PinVoltage, "uno.A0").severity, Severity::Warning);
    let high = divider(10000);
    let pin = find(&high, Problem::PinVoltage, "uno.A0");
    assert_eq!(pin.text, "A0 gets 6 V. The limit is 5.5 V.");

    let fuse = battery(
        &[("f", "Fuse"), ("m", "DC motor")],
        &["b.+ - f.1", "f.2 - m.+", "m.- - uno.GND"],
        json!({"f":{"milliamps":100}}),
    );
    assert_eq!(find(&fuse, Problem::FuseOpens, "f").text, "f opens.");
}

#[test]
fn relays_are_checked_with_their_loads() {
    let graph = uno(
        &[("k", "Relay"), ("b", "Battery"), ("l", "LED"), ("r", "Resistor")],
        &[
            "uno.D7 - k.IN",
            "uno.5V - k.VCC",
            "k.GND - uno.GND",
            "b.+ - k.COM",
            "k.NO - r.1",
            "r.2 - l.A",
            "l.K - b.-",
        ],
        json!({"b":{"millivolts":12000},"r":{"ohms":220}}),
    );
    let found = check(&graph);
    let led = find(&found.findings, Problem::PartCurrent, "l");
    assert_eq!(led.when, Settings::from([("uno.D7".into(), HIGH)]));
    // The resistor gets too hot too. On its own 470 Ω would do, but one value should solve both.
    let resistor = find(&found.findings, Problem::PartPower, "r");
    assert_eq!(led.change, Some(Change { part: "r".into(), ohms: 560 }));
    assert_eq!(resistor.change, led.change);
    assert_eq!(found.findings.len(), 2, "{:#?}", found.findings);
    assert!(values(&graph, &[("uno.D7", LOW)]).amps["l"] < 1e-6);
}

/// More outputs in one block than can be combined.
fn matrix(size: usize) -> Value {
    let (mut parts, mut wires, mut properties) = (vec![], vec![], json!({}));
    for row in 0..size {
        parts.push((format!("r{row}"), "Resistor"));
        wires.push(format!("uno.D{} - r{row}.1", row + 2));
        properties[format!("r{row}")] = json!({"ohms":22});
        for column in 0..size {
            let led = format!("l{row}x{column}");
            wires.push(format!("r{row}.2 - {led}.A"));
            wires.push(format!("{led}.K - uno.D{}", column + 2 + size));
            parts.push((led, "LED"));
        }
    }
    let parts: Vec<_> = parts.iter().map(|(id, kind)| (id.as_str(), *kind)).collect();
    let wires: Vec<_> = wires.iter().map(String::as_str).collect();
    on("AVR mega2560", &parts, &wires, properties)
}

#[test]
fn too_many_states_are_sampled_and_the_check_says_so() {
    let found = check(&matrix(6));
    assert!(!found.complete && found.states > 20 && found.states < EVERY_STATE, "{}", found.states);
    let pin = find(&found.findings, Problem::PinCurrent, "uno.D2");
    assert_eq!(pin.when.get("uno.D2"), Some(&HIGH), "{pin:?}");
}

#[test]
fn states_can_be_held_and_are_validated() {
    let graph = uno(&LED, &LED_WIRES, json!({"r":{"ohms":10}}));
    let bench = bench(&graph);
    let held = bench.check(&Settings::from([("uno.D3".into(), LOW)])).unwrap();
    assert!(held.findings.is_empty() && held.states == 1);
    for (key, setting) in [
        ("uno.D4", HIGH),
        ("nothing", Setting::Closed(true)),
        ("l", Setting::Closed(true)),
        ("r", Setting::Level(10.)),
        ("uno.D3", Setting::Drive(Drive::Pulse)),
        ("uno.D3", Setting::Drive(Drive::PullDown)),
    ] {
        let error = bench.values(&Settings::from([(key.into(), setting)])).unwrap_err();
        assert!(error.starts_with(key) && error.contains("Choose"), "{error}");
        assert!(bench.check(&Settings::from([(key.into(), setting)])).is_err());
    }
    let pot = uno(&[("p", "Potentiometer")], &["uno.5V - p.1", "p.W - uno.A0", "p.2 - uno.GND"], json!({}));
    for level in [-1., 101., f64::NAN] {
        assert!(self::bench(&pot).values(&Settings::from([("p".into(), Setting::Level(level))])).is_err());
    }
    for bytes in [&b"{"[..], b"{}", br#"{"version":2,"parts":{},"layout":{},"wires":[]}"#] {
        assert!(Bench::new(bytes).is_err());
    }
}

#[test]
fn results_are_plain_data_for_other_programs() {
    let graph = uno(&LED, &LED_WIRES, json!({"r":{"ohms":47}}));
    let report = describe(graph.to_string().as_bytes()).unwrap();
    let check = serde_json::to_value(check(&graph)).unwrap();
    assert_eq!(check["identity"], report["connectivity_sha256"]);
    let led = &check["findings"][0];
    assert_eq!((&led["problem"], &led["severity"]), (&json!("part_current"), &json!("error")));
    assert_eq!(led["when"], json!({"uno.D3":{"drive":"high"}}));
    assert_eq!(led["change"], json!({"part":"r","ohms":150}));
    let values = serde_json::to_value(values(&graph, &[])).unwrap();
    assert_eq!(values["states"], json!({"uno.D3":{"drive":"high"}}));
}

#[test]
fn quantities_read_like_on_a_label() {
    for (value, unit, text) in [
        (0., "A", "0 A"),
        (0.0087671, "A", "8.77 mA"),
        (0.0999, "A", "99.9 mA"),
        (0.06, "A", "60 mA"),
        (0.233, "A", "233 mA"),
        (0.0000025, "A", "2.5 µA"),
        (-0.7, "V", "-700 mV"),
        (4.7123, "V", "4.71 V"),
        (4700., "Ω", "4.7 kΩ"),
        (150., "Ω", "150 Ω"),
        (100., "Ω", "100 Ω"),
    ] {
        assert_eq!(quantity(value, unit), text);
    }
}

#[test]
fn states_are_read_by_name_and_say_what_fits() {
    let graph = uno(
        &[("r", "Resistor"), ("l", "LED"), ("s", "Switch"), ("p", "Potentiometer")],
        &[
            "uno.D3 - r.1",
            "r.2 - l.A",
            "l.K - uno.GND",
            "uno.D4 - s.A",
            "s.B - uno.GND",
            "uno.5V - p.1",
            "p.W - uno.A0",
            "p.2 - uno.GND",
        ],
        json!({}),
    );
    let bench = bench(&graph);
    let read = |states: &[(&str, &str)]| {
        bench.settings(&states.iter().map(|(key, name)| (key.to_string(), name.to_string())).collect())
    };
    let chosen = read(&[("uno.D3", " LOW "), ("uno.D4", "pullup"), ("s", "on"), ("p", "12.5")]).unwrap();
    assert_eq!(chosen["uno.D3"], LOW);
    assert_eq!(chosen["p"], Setting::Level(12.5));
    let states = bench.values(&chosen).unwrap().states;
    let names: BTreeMap<_, _> = states.iter().map(|(key, setting)| (key.clone(), setting.name())).collect();
    assert_eq!(bench.settings(&names).unwrap(), states, "names read back as the same states");
    for (key, name, expected) in [
        ("uno.D3", "5", "uno.D3 cannot be \"5\". Use low, high, input, pullup or pulldown."),
        ("uno.D4", "pulldown", "uno.D4 cannot be in that state."),
        ("s", "closed", "s cannot be \"closed\". Use on or off."),
        ("p", "half", "p cannot be \"half\". Use a number from 0 to 100."),
        ("p", "NaN", "Use a number from 0 to 100."),
        ("p", "101", "p cannot be in that state."),
        ("r", "1000", "r has no state to choose. It follows from the circuit, so leave it out."),
        ("uno.D9", "high", "uno.D9 has no state to choose. Use wired pins"),
    ] {
        let error = read(&[(key, name)]).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn a_case_can_set_values_of_parts_without_states() {
    let graph = uno(&LED, &LED_WIRES, json!({"r":{"ohms":47}}));
    let bench = bench(&graph);
    let case = |names: &[(&str, &str)]| {
        bench.case(&names.iter().map(|(id, text)| (id.to_string(), text.to_string())).collect())
    };
    let expected = values(&uno(&LED, &LED_WIRES, json!({"r":{"ohms":1000}})), &[]);
    let changed = case(&[("r", " 1000 ")]).unwrap();
    assert_eq!(changed.amps, expected.amps);
    assert!(changed.findings.is_empty() && changed.amps["l"] < 0.004);
    assert_eq!(case(&[("r", "1000"), ("uno.D3", "low")]).unwrap().amps["l"], 0.);
    assert!(case(&[]).unwrap().amps["l"] > 0.03, "the circuit itself keeps its value");
    // Labels of older circuits hold a value. A number for a slider stays its position.
    let older = uno(&[("r", "330 Ω"), ("l", "Red LED")], &LED_WIRES, json!({}));
    let older = Bench::new(older.to_string().as_bytes()).unwrap();
    assert_eq!(older.case(&BTreeMap::from([("r".into(), "1000".into())])).unwrap().amps, expected.amps);
    for (id, text, message) in [
        ("r", "1k", "r cannot have the value \"1k\". Use a whole number"),
        ("r", "0", "r"),
        ("l", "on", "l has no state to choose. It follows from the circuit"),
        ("x", "5", "x has no state to choose. Use wired pins"),
    ] {
        let error = case(&[(id, text)]).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
#[ignore = "benchmark: large circuits"]
fn large_circuits_benchmark() {
    // 60 LEDs with a button each on one side, and the worst matrix a Mega can hold.
    let (mut parts, mut wires) = (vec![], vec![]);
    for pin in 2..62 {
        parts.extend([(format!("r{pin}"), "Resistor"), (format!("l{pin}"), "LED"), (format!("s{pin}"), "Switch")]);
        wires.extend([
            format!("uno.D{pin} - s{pin}.A"),
            format!("s{pin}.B - r{pin}.1"),
            format!("r{pin}.2 - l{pin}.A"),
            format!("l{pin}.K - uno.GND"),
        ]);
    }
    let parts: Vec<_> = parts.iter().map(|(id, kind)| (id.as_str(), *kind)).collect();
    let wires: Vec<_> = wires.iter().map(String::as_str).collect();
    let wide = on("AVR mega2560", &parts, &wires, json!({}));
    for (name, graph) in [("180 parts", wide), ("matrix 8x8", matrix(8)), ("matrix 20x20", matrix(20))] {
        let bytes = graph.to_string();
        let clock = Instant::now();
        let bench = Bench::new(bytes.as_bytes()).unwrap();
        let read = clock.elapsed();
        let clock = Instant::now();
        bench.values(&Settings::new()).unwrap();
        let shown = clock.elapsed();
        let clock = Instant::now();
        let check = bench.check(&Settings::new()).unwrap();
        eprintln!(
            "{name}: read {read:?}, values {shown:?}, check {:?} of {} states, complete {}, {} findings",
            clock.elapsed(),
            check.states,
            check.complete,
            check.findings.len()
        );
    }
}
