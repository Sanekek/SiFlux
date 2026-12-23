use super::*;

#[test]
fn analog_aliases_cannot_be_wired_twice() {
    for (id, a, d) in [("mega1280", 15, 69), ("micro", 11, 12), ("leonardo", 6, 4), ("nano", 5, 19)] {
        let g = json!({"version":2,"parts":{"uno":wiring_kind(id)},"layout":{"uno":[0,0]},
            "wires":[[format!("uno.A{a}"),"uno.GND"],[format!("uno.D{d}"),"uno.5V"]]});
        let error = describe(g.to_string().as_bytes()).unwrap_err().to_string();
        assert!(error.contains(&format!("A{a} and D{d} share one pin")), "{error}");
    }
    let g = json!({"version":2,"parts":{"uno":"AVR nano"},"layout":{"uno":[0,0]},"wires":[["uno.A6","uno.GND"]]});
    let drives = BTreeMap::from([("uno.A6".into(), analog::Setting::Drive(analog::Drive::High))]);
    assert!(analog::analyze(g.to_string().as_bytes(), &drives, analog::Analysis::Dc).is_err());
}

fn esp_divider(board: &str) -> (Value, u8, u8) {
    let pin = |unit, channel| crate::design::esp_adc_pin(board, crate::design::EspAdc { unit, channel });
    let a = pin(1, 0).unwrap();
    let b = if matches!(board, "esp32c3" | "esp32c6") { pin(1, 3) } else { pin(2, 0) }.unwrap();
    (
        json!({"version":2,"parts":{"uno":wiring_kind(board).unwrap(),"w":"Potentiometer","b":"Battery"},
        "layout":{"uno":[0,0],"w":[200,0],"b":[200,100]},"properties":{"b":{"millivolts":825}},
        "esp_adc":[a,b],"wires":[["uno.3V3","w.2"],["w.1","uno.GND"],["w.W",format!("uno.GPIO{a}")],
        ["b.+",format!("uno.GPIO{b}")],["b.-","uno.GND"]]}),
        a,
        b,
    )
}

#[test]
#[ignore = "simulator esp32: ADC on every profile"]
fn firmware_esp_adc() -> Result<()> {
    let selected = std::env::var("SIFLUX_TEST_BOARD").ok();
    let tools = live::esp_wiring_tools()?;
    let mut tested = 0;
    for board in crate::boards::BOARDS.iter().filter(|b| crate::design::esp_gpio(b.id).is_some()) {
        if selected.as_ref().is_some_and(|id| id != board.id) {
            continue;
        }
        let (graph, a, b) = esp_divider(board.id);
        let source = format!(
            "void setup(){{Serial.begin(115200);int x=analogRead({a});int y=analogRead({b});Serial.printf(\"ADC=%d,%d!\\n\",x,y);}} void loop(){{delay(10);}}"
        );
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
        )?)?;
        let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
        let result = tools.desktop(&control, &sketch);
        eprintln!("{} {}", board.id, control.diagnostics.unwrap().into_inner().unwrap());
        let result = result?;
        let uart: Vec<u8> = serde_json::from_value(result["probe"]["uart"].clone())?;
        let uart = String::from_utf8_lossy(&uart);
        eprintln!("{} {} {uart}", board.id, result["run"]);
        assert!(uart.contains(if board.id == "esp32s2" { "ADC=4096,2048!" } else { "ADC=2048,1024!" }));
        tested += 1;
    }
    assert_eq!(tested, if selected.is_some() { 1 } else { 9 });
    Ok(())
}

#[test]
fn esp_adc_selection_and_bounds() -> Result<()> {
    let mut count = 0;
    for board in crate::boards::BOARDS.iter().filter(|b| crate::design::esp_gpio(b.id).is_some()) {
        let (mut graph, a, b) = esp_divider(board.id);
        let plan = validated_panel(&graph)?.adc.unwrap();
        assert_eq!(plan.gpios, [a.min(b), a.max(b)]);
        let mut feed = analog::adc::Feed::new(&graph, &plan)?;
        for (setting, expected) in [(0, 0), (500, 1650), (1000, 3300)] {
            let block = feed.block(&plan, &BTreeMap::from([("w".into(), setting)]))?;
            for row in block.as_chunks::<32>().0 {
                let mv = |i: usize| u16::from_le_bytes([row[i * 2], row[i * 2 + 1]]);
                assert_eq!(mv(usize::from(a > b)), expected);
                assert_eq!(mv(usize::from(b > a)), 825);
            }
        }
        graph["properties"]["b"]["millivolts"] = json!(3400);
        assert!(
            analog::adc::Feed::new(&graph, &plan)?.block(&plan, &BTreeMap::new()).unwrap_err().contains("outside")
        );
        graph["wires"].as_array_mut().unwrap().push(json!(["w.W", "uno.GPIO13"]));
        assert!(validated_panel(&graph).is_err());
        count += 1;
    }
    assert_eq!(count, 9);
    let (mut graph, _, _) = esp_divider("esp32c3");
    for bad in [json!([5]), json!([99]), json!([6]), json!([1]), json!([-1])] {
        graph["esp_adc"] = bad;
        assert!(validated_panel(&graph).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "simulator esp32: ADC wiring faults"]
fn esp_adc_failures() -> Result<()> {
    let tools = live::esp_wiring_tools()?;
    let (graph, _, _) = esp_divider("esp32s3");
    for (body, reason) in [
        ("pinMode(1,OUTPUT);", "ADC input configured as output"),
        ("analogRead(2);", "ADC1 channel 1 is not connected"),
    ] {
        let source = format!("void setup(){{{body}}} void loop(){{delay(1);}}");
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":"esp32s3","source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
        )?)?;
        let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
        let result = tools.desktop(&control, &sketch);
        let log = control.diagnostics.unwrap().into_inner().unwrap();
        eprintln!("{log}");
        assert!(result.is_err() && log.contains(reason), "{result:?}");
    }
    Ok(())
}

#[test]
#[ignore = "simulator esp32: live ADC sweep"]
fn esp_adc_live_sweep() -> Result<()> {
    let tools = live::esp_wiring_tools()?;
    let (graph, _, _) = esp_divider("esp32s3");
    let source = r#"void setup(){Serial.begin(115200);pinMode(13,OUTPUT);}
int previousReading = -1;
void loop() {
int v = analogRead(1);
if (v != previousReading) {
    Serial.printf("raw=%d!", v);
    previousReading = v;
}
digitalWrite(13, v > 3000);
delay(1);
}"#;
    let (sketch, _) = prepared(&serde_json::to_vec(
        &json!({"board":"esp32s3","source":source,"tabs":{},"simulate":true,"circuit":graph}),
    )?)?;
    let op = Operation::default();
    std::thread::scope(|scope| -> Result<()> {
        let task = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
        let start = std::time::Instant::now();
        let mut passed = 0;
        for (setting, mv) in [(500, 1650), (1000, 3300), (0, 0)] {
            op.adc_controls(&BTreeMap::from([("w".into(), setting)]));
            while !task.is_finished() && start.elapsed().as_secs() < 45 {
                let sample = op.panel(0);
                if sample.ready
                    && sample.adc_mv.is_some_and(|v| v[0] == mv)
                    && sample.outputs & (1 << 13) != 0
                    && (sample.levels & (1 << 13) != 0) == (setting == 1000)
                {
                    passed += 1;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        op.panel(1);
        let result = task.join().unwrap();
        assert!(result.is_ok(), "{result:?} {:?}", op.0.diagnostics);
        let result = result?;
        let (_, tail) = op.uart(0).ok_or("Missing firmware output")?;
        let uart = String::from_utf8_lossy(&tail);
        eprintln!("{} {uart}", result["run"]);
        assert_eq!(passed, 3);
        assert!(uart.contains("raw=2048!raw=4095!raw=0!"));
        Ok(())
    })
}

fn adc_graph(board: &crate::boards::Board) -> (Value, usize, u32) {
    use crate::boards::Pins;
    let count = match board.pins {
        Pins::Standard => 6,
        Pins::Eight => 8,
        Pins::Mega => 16,
        Pins::Leonardo | Pins::Micro => 12,
        Pins::Esp32(_) => unreachable!(),
    };
    let reference = if matches!(board.id, "pro328-8" | "pro168-8" | "fio") { 3300 } else { 5000 };
    let mut graph =
        json!({"version":2,"parts":{"uno":wiring_kind(board.id).unwrap()},"layout":{"uno":[0,0]},"wires":[]});
    for n in 0..count {
        let id = format!("b{n}");
        graph["parts"][&id] = json!("Battery");
        graph["properties"][&id] = json!({"millivolts":200*(n+1)});
        graph["layout"][&id] = json!([0, 0]);
        graph["wires"]
            .as_array_mut()
            .unwrap()
            .extend([json!([format!("{id}.+"), format!("uno.A{n}")]), json!([format!("{id}.-"), "uno.GND"])]);
    }
    (graph, count, reference)
}

#[test]
fn avr_adc_plans() {
    for board in crate::boards::BOARDS.iter().filter(|b| crate::design::gpio_count(b.id).is_some()) {
        let (mut g, count, reference) = adc_graph(board);
        let plan = validated_panel(&g).unwrap().adc.unwrap();
        assert_eq!(plan.reference_mv as u32, reference);
        assert_eq!(plan.mask as u32, (1 << count) - 1);
        let block = analog::adc::Feed::new(&g, &plan).unwrap().block(&plan, &BTreeMap::new()).unwrap();
        for n in 0..count {
            assert_eq!(u16::from_le_bytes([block[2 * n], block[2 * n + 1]]), 200 * (n as u16 + 1));
        }
        g["properties"]["b0"]["millivolts"] = json!(reference + 1);
        assert!(
            analog::adc::Feed::new(&g, &plan).unwrap().block(&plan, &BTreeMap::new()).unwrap_err().contains("A0")
        );
        g["wires"][0][1] = json!(format!("uno.A{count}"));
        assert!(validated_panel(&g).is_err());
    }
}

#[test]
#[ignore = "simulator avr: ADC on boards 1, 4, 7 and so on"]
fn firmware_avr_adc_1() -> Result<()> {
    firmware_avr_adc(0)
}

#[test]
#[ignore = "simulator avr: ADC on boards 2, 5, 8 and so on"]
fn firmware_avr_adc_2() -> Result<()> {
    firmware_avr_adc(1)
}

#[test]
#[ignore = "simulator avr: ADC on boards 3, 6, 9 and so on"]
fn firmware_avr_adc_3() -> Result<()> {
    firmware_avr_adc(2)
}

/// Checks every third board. Together the tests check all of them, and they can run at once.
fn firmware_avr_adc(first: usize) -> Result<()> {
    let tools = live::wiring_test_tools()?;
    assert_eq!(avr_boards().count(), 19);
    for board in avr_boards().skip(first).step_by(3) {
        let (graph, count, reference) = adc_graph(board);
        let serial = if matches!(board.id, "leonardo" | "micro") { "Serial1" } else { "Serial" };
        let source = format!(
            "void setup(){{{serial}.begin(9600);for(int i=0;i<{count};i++){serial}.println(analogRead(A0+i));}} void loop(){{}}"
        );
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
        )?)?;
        let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
        let result = tools.desktop(&control, &sketch);
        eprintln!("{} {}", board.id, control.diagnostics.unwrap().into_inner().unwrap());
        let result = result?;
        let expected: String =
            (1..=count as u32).map(|i| format!("{}\r\n", (200 * i * 1024 / reference).min(1023))).collect();
        assert_eq!(
            result["probe"]["uart"],
            json!(expected.as_bytes()),
            "{} {:?}",
            board.id,
            result["probe"]["uart"]
        );
        eprintln!("{} verified {count} inputs at {reference} mV {}", board.id, result["run"]);
    }
    Ok(())
}

#[test]
#[ignore = "simulator avr: ADC examples and faults"]
fn firmware_adc_examples() -> Result<()> {
    let tools = live::wiring_test_tools()?;
    for (board, code, reason) in [
        ("mega2560", "pinMode(69, OUTPUT);", "high-impedance"),
        ("micro", "pinMode(12, INPUT_PULLUP);", "high-impedance"),
        ("nano", "analogRead(A7);", "connected ADC"),
    ] {
        let pin = match board {
            "mega2560" => 15,
            "micro" => 11,
            _ => 0,
        };
        let graph = json!({"version":2,"parts":{"uno":wiring_kind(board)},"layout":{"uno":[0,0]},"wires":[[format!("uno.A{pin}"),"uno.GND"]]});
        let source = format!("void setup(){{{code}}} void loop(){{}}");
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":board,"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
        )?)?;
        let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
        let result = tools.desktop(&control, &sketch);
        assert!(result.as_ref().is_err_and(|e| e.to_string().contains(reason)), "{board} {result:?}");
    }
    for (board, id) in [("mega2560", "LDR1"), ("leonardo", "RV1"), ("fio", "RV1")] {
        let (source, bytes) = if id == "LDR1" {
            (include_str!("../../../fixtures/avr-light.ino"), include_str!("../../../fixtures/avr-light.json"))
        } else {
            (include_str!("../../../fixtures/analog.ino"), include_str!("../../../fixtures/analog.json"))
        };
        let mut graph: Value =
            serde_json::from_str(&bytes.replace("uno.5V", if board == "fio" { "uno.3V3" } else { "uno.5V" }))?;
        graph["parts"]["uno"] = json!(wiring_kind(board));
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":board,"source":source,"tabs":{},"simulate":true,"circuit":graph}),
        )?)?;
        let op = Operation::default();
        std::thread::scope(|scope| -> Result<()> {
            let task = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
            let start = std::time::Instant::now();
            let mut passed = 0;
            for position in [500, 1000, 0] {
                op.adc_controls(&BTreeMap::from([(id.into(), position)]));
                while !task.is_finished() && start.elapsed().as_secs() < 30 {
                    let sample = op.panel(0);
                    let expected = match (id, position) {
                        (_, 500) => 512,
                        ("LDR1", 1000) => 1013,
                        ("LDR1", 0) => 10,
                        (_, 1000) => 1023,
                        _ => 0,
                    };
                    if let Some((_, tail)) = op.uart(0)
                        && String::from_utf8_lossy(&tail).lines().last() == Some(expected.to_string().as_str())
                        && let Some(mv) = sample.adc_mv
                        && (u32::from(mv[if id == "LDR1" { 15 } else { 0 }]) * 1024
                            / if board == "fio" { 3300 } else { 5000 })
                        .min(1023)
                            == expected
                        && (id == "LDR1"
                            || (sample.outputs & 128 != 0 && (sample.levels & 128 != 0) == (position == 1000)))
                    {
                        eprintln!("{board} {position} {expected}");
                        passed += 1;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            op.panel(1);
            let result = task.join().unwrap()?;
            assert_eq!(passed, 3, "{board} {}", result["run"]);
            Ok(())
        })?;
    }
    Ok(())
}

fn mixed(board: &str, external: bool) -> Value {
    let esp = crate::design::esp_gpio(board).is_some();
    let prefix = if esp { "GPIO" } else { "D" };
    let rail = if esp || matches!(board, "pro328-8" | "pro168-8" | "fio") { "uno.3V3" } else { "uno.5V" };
    let mut graph = json!({"version":2,"parts":{"uno":wiring_kind(board),"up":"Switch","down":"Pushbutton","buzz":"Buzzer"},
        "layout":{"uno":[0,0],"up":[300,0],"down":[300,100],"buzz":[300,200]},
        "wires":[["up.A",format!("uno.{prefix}4")],["up.B","uno.GND"],
                 ["down.A",rail],["down.B",format!("uno.{prefix}5")],
                 ["buzz.+",format!("uno.{prefix}13")],["buzz.-","uno.GND"]]});
    if external {
        graph["parts"]["r"] = json!("Resistor");
        graph["layout"]["r"] = json!([300, 300]);
        graph["properties"]["r"] = json!({"ohms":10000});
        graph["wires"].as_array_mut().unwrap().extend([json!(["r.2", "down.B"]), json!(["r.1", "uno.GND"])]);
    }
    graph
}

#[test]
fn contact_polarity_and_required_resistors() {
    for board in crate::boards::BOARDS {
        let esp = crate::design::esp_gpio(board.id).is_some();
        let mut graph = mixed(board.id, true);
        let plan = validated_panel(&graph).unwrap();
        assert!(plan.inputs["down"].active_high && plan.inputs["down"].pull);
        assert!(!plan.inputs["up"].active_high && !plan.inputs["up"].pull);
        graph["wires"][7][1] = graph["wires"][2][1].clone();
        assert!(validated_panel(&graph).is_err());
        let mut graph = mixed(board.id, false);
        assert_eq!(validated_panel(&graph).is_ok(), esp);
        if matches!(board.pins, crate::boards::Pins::Esp32(0)) {
            graph["wires"][3][1] = json!("uno.GPIO34");
            assert!(validated_panel(&graph).err().unwrap().to_string().contains("external pull"));
        }
    }
}

#[test]
#[ignore = "simulator avr: input modes and pulls on boards 1, 4, 7 and so on"]
fn firmware_input_modes_avr_1() -> Result<()> {
    firmware_input_modes(avr_boards().step_by(3))
}

#[test]
#[ignore = "simulator avr: input modes and pulls on boards 2, 5, 8 and so on"]
fn firmware_input_modes_avr_2() -> Result<()> {
    firmware_input_modes(avr_boards().skip(1).step_by(3))
}

#[test]
#[ignore = "simulator avr: input modes and pulls on boards 3, 6, 9 and so on"]
fn firmware_input_modes_avr_3() -> Result<()> {
    firmware_input_modes(avr_boards().skip(2).step_by(3))
}

#[test]
#[ignore = "simulator esp32: input modes and pulls on classic ESP32 boards"]
fn firmware_input_modes_esp32() -> Result<()> {
    firmware_input_modes(esp_boards(0))
}

#[test]
#[ignore = "simulator esp32: input modes and pulls on ESP32-S2"]
fn firmware_input_modes_s2() -> Result<()> {
    firmware_input_modes(esp_boards(2))
}

#[test]
#[ignore = "simulator esp32: input modes and pulls on ESP32-S3"]
fn firmware_input_modes_s3() -> Result<()> {
    firmware_input_modes(esp_boards(9))
}

#[test]
#[ignore = "simulator esp32: input modes and pulls on ESP32-C3"]
fn firmware_input_modes_c3() -> Result<()> {
    firmware_input_modes(esp_boards(5))
}

#[test]
#[ignore = "simulator esp32: input modes and pulls on ESP32-C6"]
fn firmware_input_modes_c6() -> Result<()> {
    firmware_input_modes(esp_boards(13))
}

fn avr_boards() -> impl Iterator<Item = &'static crate::boards::Board> {
    crate::boards::BOARDS.iter().filter(|board| !matches!(board.pins, crate::boards::Pins::Esp32(_)))
}

fn esp_boards(chip: u16) -> impl Iterator<Item = &'static crate::boards::Board> {
    crate::boards::BOARDS.iter().filter(move |board| board.pins == crate::boards::Pins::Esp32(chip))
}

fn firmware_input_modes(boards: impl Iterator<Item = &'static crate::boards::Board>) -> Result<()> {
    for board in boards {
        let esp = crate::design::esp_gpio(board.id).is_some();
        let tools = if esp { live::esp_wiring_tools()? } else { live::wiring_test_tools()? };
        let prefix = if esp { "GPIO" } else { "D" };
        let mode = if esp { "INPUT_PULLDOWN" } else { "INPUT" };
        let mut cases = vec![("INPUT_PULLUP", mode, None)];
        if matches!(board.id, "uno" | "esp32") {
            cases.extend([
                ("INPUT", mode, Some("Floating input")),
                (
                    "INPUT_PULLUP",
                    "INPUT_PULLUP",
                    Some(if esp { "Incompatible pull direction" } else { "Opposing pulls" }),
                ),
            ]);
        }
        for (up, down, expected) in cases {
            let source = format!(
                "void setup() {{pinMode(4,{up});pinMode(5,{down});pinMode(13,OUTPUT);}}\nvoid loop() {{digitalWrite(13,digitalRead(4) && digitalRead(5));delay(1);}}"
            );
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":5,"circuit":mixed(board.id,!esp)}),
            )?)?;
            let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
            let result = tools.desktop(&control, &sketch);
            let log = control.diagnostics.unwrap().into_inner().unwrap();
            eprintln!("{} {up} {down} {log}", board.id);
            if let Some(reason) = expected {
                let error = result.err().map(|e| e.to_string()).unwrap_or_default();
                assert!(error.contains(reason) || log.contains(reason), "{error}");
                continue;
            }
            let value = result?;
            let pins = &value["probe"]["pins"];
            eprintln!(
                "{} {} {} {}",
                value["run"],
                pins[format!("{prefix}4")],
                pins[format!("{prefix}5")],
                pins[format!("{prefix}13")]
            );
            for pin in [4, 5, 13] {
                let states = pins[format!("{prefix}{pin}")]["samples"].as_array().unwrap();
                let levels =
                    states.iter().filter(|s| s[1] == (pin == 13)).map(|s| s[2] == true).collect::<Vec<_>>();
                if pin == 4 {
                    assert_eq!(levels.last(), Some(&true));
                } else {
                    assert!(levels.ends_with(&[false, true, false]), "{states:?}");
                }
            }
        }
    }
    Ok(())
}
