use super::*;
use Analysis::*;

fn graph(parts: Value, wires: Value, values: Value) -> Value {
    let mut g = json!({"version":2,"parts":parts,"wires":wires,"properties":values,"layout":{}});
    g["parts"]["uno"] = json!(UNO);
    for id in g["parts"].clone().as_object().unwrap().keys() {
        g["layout"][id] = json!([0, 0]);
    }
    g
}
fn run(g: &Value, controls: &[(&str, Setting)], mode: Analysis) -> Result<Trace, String> {
    let settings = controls.iter().map(|(id, v)| (id.to_string(), *v)).collect();
    analyze(g.to_string().as_bytes(), &settings, mode)
}
fn volts(t: &Trace, pin: &str) -> f64 {
    let n = t.nets.iter().position(|net| net.iter().any(|p| p == pin)).unwrap();
    t.samples.last().unwrap().volts[n]
}
fn amps(t: &Trace, id: &str) -> f64 {
    t.samples.last().unwrap().amps[t.branches.iter().position(|p| p == id).unwrap()]
}
fn close(v: f64, expected: f64, tolerance: f64) {
    assert!((v - expected).abs() < tolerance, "{v} vs {expected}");
}

#[test]
fn divider_and_sensor_controls() {
    let mut g = graph(
        json!({"r":"Resistor","s":"Photoresistor","g":"Ground","j":"Junction"}),
        json!([["uno.5V", "r.1"], ["r.2", "j.J"], ["j.J", "uno.A0"], ["j.J", "s.1"], ["s.2", "g.GND"]]),
        json!({"r":{"ohms":10000}}),
    );
    let t = run(&g, &[], Dc).unwrap();
    close(volts(&t, "uno.A0"), 2.5, 1e-9);
    close(amps(&t, "r"), 0.00025, 1e-12);
    for (light, v) in [(0., 500. / 101.), (1., 5. / 101.)] {
        close(volts(&run(&g, &[("s", Setting::Level(light * 100.))], Dc).unwrap(), "uno.A0"), v, 1e-8);
    }
    g["wires"].as_array_mut().unwrap().reverse();
    assert_eq!(run(&g, &[], Dc).unwrap().identity, t.identity);
    let pot = graph(
        json!({"w":"Potentiometer"}),
        json!([["w.1", "uno.GND"], ["w.W", "uno.A3"], ["w.2", "uno.3V3"]]),
        json!({}),
    );
    close(volts(&run(&pot, &[("w", Setting::Level(25.))], Dc).unwrap(), "uno.A3"), 0.825, 1e-9);
    for v in [-0.1, 1.1, f64::NAN] {
        assert!(run(&pot, &[("w", Setting::Level(v * 100.))], Dc).is_err());
    }
}

#[test]
fn esp_standalone_dividers_use_3v3_adc_gpio_and_digital_drives() {
    // Full potentiometer, photoresistor, and overvoltage sweeps on a representative ESP32 board.
    let pin = crate::design::esp_adc_pin("esp32", crate::design::EspAdc { unit: 1, channel: 0 }).unwrap();
    let signal = format!("uno.GPIO{pin}");
    let mut pot = graph(
        json!({"RV1":"Potentiometer"}),
        json!([["uno.3V3", "RV1.2"], ["RV1.1", "uno.GND"], ["RV1.W", signal]]),
        json!({"RV1":{"ohms":10000}}),
    );
    pot["parts"]["uno"] = json!("ESP esp32");
    for (wiper, expected) in [(0., 0.), (0.5, 1.65), (1., 3.3)] {
        let t = run(&pot, &[("RV1", Setting::Level(wiper * 100.))], Dc).unwrap();
        assert_eq!(t.supply_v, 3.3);
        close(volts(&t, &signal), expected, 1e-4);
    }
    let mut photo = graph(
        json!({"LDR1":"Photoresistor","R1":"Resistor"}),
        json!([["uno.3V3", "R1.1"], ["R1.2", "LDR1.1"], ["LDR1.1", signal], ["LDR1.2", "uno.GND"]]),
        json!({"LDR1":{"ohms":10000},"R1":{"ohms":10000}}),
    );
    photo["parts"]["uno"] = json!("ESP esp32");
    let mut previous = f64::INFINITY;
    for (light, ldr) in [(0., 1_000_000.), (0.5, 10_000.), (1., 100.)] {
        let t = run(&photo, &[("LDR1", Setting::Level(light * 100.))], Dc).unwrap();
        let voltage = volts(&t, &signal);
        close(voltage, 3.3 * ldr / (10000. + ldr), 1e-8);
        assert!(voltage < previous);
        previous = voltage;
    }
    let mut over = graph(
        json!({"b":"Battery"}),
        json!([[signal, "b.+"], ["b.-", "uno.GND"]]),
        json!({"b":{"millivolts":6000}}),
    );
    over["parts"]["uno"] = json!("ESP esp32");
    close(volts(&run(&over, &[], Dc).unwrap(), &signal), 6., 1e-9);
    // Verify every ESP profile maps ADC1_CH0 and solves at 3.3 V.
    for board in crate::boards::all() {
        let Some(pin) = crate::design::esp_adc_pin(board.id, crate::design::EspAdc { unit: 1, channel: 0 }) else {
            continue;
        };
        let kind = crate::design::wiring_kind(board.id).unwrap();
        let signal = format!("uno.GPIO{pin}");
        let mut g = graph(
            json!({"RV1":"Potentiometer"}),
            json!([["uno.3V3", "RV1.2"], ["RV1.1", "uno.GND"], ["RV1.W", signal]]),
            json!({"RV1":{"ohms":10000}}),
        );
        g["parts"]["uno"] = json!(kind);
        let t = run(&g, &[("RV1", Setting::Level(50.))], Dc).unwrap();
        assert_eq!(t.supply_v, 3.3, "{}", board.id);
        close(volts(&t, &signal), 1.65, 1e-4);
    }
    let mut driven = graph(
        json!({"r":"Resistor"}),
        json!([["uno.GPIO4", "r.1"], ["r.2", "uno.GND"]]),
        json!({"r":{"ohms":1000}}),
    );
    driven["parts"]["uno"] = json!("ESP esp32");
    for (setting, expected) in [
        (Drive::Floating, 0.),
        (Drive::Low, 0.),
        (Drive::High, 3.3 * 1000. / 1025.),
        (Drive::PullUp, 3.3 * 1000. / 46000.),
        (Drive::PullDown, 0.),
    ] {
        close(
            volts(&run(&driven, &[("uno.GPIO4", Setting::Drive(setting))], Dc).unwrap(), "uno.GPIO4"),
            expected,
            1e-9,
        );
    }
}

#[test]
fn rc_and_rl_at_one_time_constant_converge_with_halved_step() {
    for (kind, property, seconds) in [
        ("Capacitor", json!({"picofarads":1000000}), 0.001),
        ("Inductor", json!({"nanohenries":10000000}), 0.01 / 1000.01),
    ] {
        let g = graph(
            json!({"r":"Resistor","x":kind}),
            json!([["uno.5V", "r.1"], ["r.2", "x.1"], ["x.2", "uno.GND"]]),
            json!({"r":{"ohms":1000},"x":property}),
        );
        let mut error = 0.01;
        for steps in [128, 256] {
            let t = run(&g, &[], Transient { seconds, steps }).unwrap();
            assert_eq!(t.samples.len(), steps);
            let ratio = if kind == "Capacitor" { volts(&t, "x.1") / 5. } else { amps(&t, "x") * 1000.01 / 5. };
            let next = (ratio / (1. - (-1_f64).exp()) - 1.).abs();
            assert!(next < error, "{kind} error {next}");
            error = next;
        }
        let dc = run(&g, &[], Dc).unwrap();
        close(amps(&dc, "x"), if kind == "Capacitor" { 0. } else { 5. / 1000.01 }, 1e-9);
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "host: ngspice 47-1"]
fn ngspice_reference() {
    let output = std::process::Command::new("/usr/bin/unshare")
        .args(["-Urnpf", "--kill-child=KILL", "/usr/bin/python3", "-I", "tests/spice.py"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let reference: Value = serde_json::from_slice(&output.stdout).unwrap();
    eprintln!("{reference}");
    let check = |key: &str, v: f64, target: f64, limit: f64| {
        let spice = reference[key].as_f64().unwrap();
        eprintln!("{key} SiFlux {v:.10} ngspice {spice:.10}");
        for (a, b) in [(spice, target), (v, target), (v, spice)] {
            assert!((a / b - 1.).abs() < limit);
        }
    };
    for (kind, property, tau, key) in [
        ("Resistor", json!({"ohms":1000}), 0., "divider"),
        ("Capacitor", json!({"picofarads":1000000}), 0.001, "rc"),
        ("Inductor", json!({"nanohenries":10000000}), 0.01 / 1000.01, "rl"),
    ] {
        let g = graph(
            json!({"r":"Resistor","x":kind}),
            json!([["uno.5V", "r.1"], ["r.2", "x.1"], ["x.2", "uno.GND"]]),
            json!({"r":{"ohms":1000},"x":property}),
        );
        if key == "divider" {
            check(key, volts(&run(&g, &[], Dc).unwrap(), "x.1"), 2.5, 0.001);
            continue;
        }
        for steps in [128, 256] {
            let t = run(&g, &[], Transient { seconds: tau, steps }).unwrap();
            let (value, scale) = if key == "rc" { (volts(&t, "x.1"), 5.) } else { (amps(&t, "x"), 5. / 1000.01) };
            check(&format!("{key}{steps}"), value, scale * (1. - (-1_f64).exp()), 0.01);
        }
    }
}

#[test]
fn diode_polarity_led_color_and_fuse_latching() {
    let mut g = graph(
        json!({"b":"Battery","d":"Diode","r":"Resistor","f":"Fuse"}),
        json!([["b.-", "uno.GND"], ["b.+", "f.1"], ["f.2", "r.1"], ["r.2", "d.A"], ["d.K", "uno.GND"]]),
        json!({"b":{"millivolts":9000},"r":{"ohms":1000}}),
    );
    let t = run(&g, &[], Dc).unwrap();
    close(amps(&t, "d"), 8.3 / 1010.01, 1e-10);
    close(amps(&t, "b"), -amps(&t, "d"), 1e-10);
    g["parts"]["d"] = json!("LED");
    g["properties"]["d"] = json!({"color":"blue"});
    close(amps(&run(&g, &[], Dc).unwrap(), "d"), 6. / 1010.01, 1e-10);
    g["properties"]["f"] = json!({"milliamps":5});
    let t = run(&g, &[], Transient { seconds: 0.1, steps: 100 }).unwrap();
    assert_eq!(t.tripped["f"], 0.001);
    assert!(t.samples.iter().all(|s| s.amps.iter().all(|i| i.abs() < 1e-9)));
    g["wires"][3] = json!(["r.2", "d.K"]);
    g["wires"][4] = json!(["d.A", "uno.GND"]);
    let t = run(&g, &[], Dc).unwrap();
    assert!(t.tripped.is_empty() && amps(&t, "d") < 0.);
}

#[test]
fn manual_pin_drive_pulse_and_contacts() {
    for kind in ["Switch", "Pushbutton"] {
        let g = graph(
            json!({"s":kind,"b":"Buzzer"}),
            json!([["uno.D7", "s.A"], ["s.B", "b.+"], ["b.-", "uno.GND"]]),
            json!({}),
        );
        let mut controls = [("uno.D7", Setting::Drive(Drive::High)), ("s", Setting::Closed(false))];
        close(amps(&run(&g, &controls, Dc).unwrap(), "b"), 0., 1e-12);
        controls[1].1 = Setting::Closed(true);
        close(amps(&run(&g, &controls, Dc).unwrap(), "b"), 5. / 275.01, 1e-10);
        controls[0].1 = Setting::Drive(Drive::Pulse);
        assert!(run(&g, &controls, Dc).is_err());
        let t = run(&g, &controls, Transient { seconds: 0.01, steps: 8 }).unwrap();
        let i = t.branches.iter().position(|p| p == "b").unwrap();
        assert_eq!(
            t.samples.iter().map(|s| s.amps[i] > 0.01).collect::<Vec<_>>(),
            [false, false, true, true, true, true, false, false]
        );
    }
}

#[test]
fn battery_reference_is_local_to_an_isolated_loop() {
    let mut g = graph(
        json!({"b":"Battery","r":"Resistor","led":"LED"}),
        json!([["b.-", "led.K"], ["b.+", "r.1"], ["r.2", "led.A"]]),
        json!({}),
    );
    let t = run(&g, &[], Dc).unwrap();
    close(volts(&t, "b.-"), 0., 1e-10);
    close(amps(&t, "led"), (5. - 1.8) / 340., 1e-10);
    g["wires"].as_array_mut().unwrap().push(json!(["uno.A0", "r.2"]));
    assert!(run(&g, &[], Dc).is_err());
}

#[test]
fn invalid_and_floating_networks_return_no_trace() {
    let mut g = graph(
        json!({"r":"Resistor"}),
        json!([["r.1", "uno.A1"], ["r.2", "uno.D3"], ["uno.GND", "uno.D4"]]),
        json!({}),
    );
    let error = run(&g, &[], Dc).err().unwrap();
    assert!(error.contains("Nothing sets the voltage of r.2, D3. Fix:"), "{error}");
    let down = [("uno.D3", Setting::Drive(Drive::PullDown))];
    assert!(run(&g, &down, Dc).err().unwrap().contains("D3 has no internal pull-down"));
    g["wires"] = json!([["r.1", "uno.5V"], ["r.2", "uno.GND"], ["uno.5V", "uno.3V3"]]);
    let error = run(&g, &[], Dc).err().unwrap();
    assert!(error.contains("uno.5V and uno.3V3 hold the same points"), "{error}");
    g["wires"] = json!([["r.1", "uno.GND"]]);
    assert!(run(&g, &[], Dc).is_err());
    g["wires"] = json!([["r.1", "uno.GND"], ["r.2", "uno.5V"]]);
    for (seconds, steps) in [(1., 0), (1., 2049), (f64::NAN, 1), (100., 1)] {
        assert!(run(&g, &[], Transient { seconds, steps }).is_err());
    }
    assert!(run(&g, &[("bogus", Setting::Closed(true))], Dc).is_err());
    assert!(analyze(&vec![0; 65537], &BTreeMap::new(), Dc).is_err());
}
