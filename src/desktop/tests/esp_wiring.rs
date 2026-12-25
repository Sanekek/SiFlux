use super::*;
use crate::design::tests::{usable, written};
use std::time::{Duration, Instant};
fn esp_circuit(board: &str, input: u8, output: u8) -> Value {
    json!({"version":2,"parts":{"uno":wiring_kind(board),"sw":"Pushbutton","led":"LED","r":"Resistor","pull":"Resistor"},
    "layout":{"uno":[0,0],"sw":[300,0],"led":[300,100],"r":[300,200],"pull":[300,300]},
    "properties":{"pull":{"ohms":10000}},
    "wires":[["sw.A",format!("uno.GPIO{input}")],["sw.B","uno.GND"],["pull.1","sw.A"],["pull.2","uno.3V3"],
             ["r.1",format!("uno.GPIO{output}")],["r.2","led.A"],["led.K","uno.GND"]]})
}

#[test]
fn esp_snapshots_validate_banks_rails_contacts_and_board_identity() {
    for board in crate::boards::fixed().filter(|b| b.family() == Family::Esp32) {
        let (valid, outputs) = crate::design::esp_gpio(board.id).unwrap();
        let input = 63 - valid.leading_zeros() as u8;
        // Two more pins. GPIO0 has another number in a request, because 0 stands for no pin.
        let [low, other] = usable(board.id, [0, 4]);
        let numbered = |pin| if pin == 0 { PULSE_D0 } else { pin };
        let graph = esp_circuit(board.id, input, low);
        let mut request =
            json!({"board":board.id,"source":"","tabs":{},"simulate":true,"probe":input,"circuit":graph});
        let check = |v: &Value| simulator_requirement(v.to_string().as_bytes());
        assert_eq!(check(&request).unwrap(), Requirement::Esp);
        request["probe"] = json!(numbered(low));
        assert!(check(&request).is_err());
        request["probe"] = json!(0);
        request["circuit"] = esp_circuit(board.id, low, input);
        assert_eq!(check(&request).is_ok(), outputs & (1 << input) != 0);
        request["circuit"] = esp_circuit(board.id, low, other);
        request["probe"] = json!(numbered(low));
        assert_eq!(check(&request).unwrap(), Requirement::Esp);
        request["circuit"]["wires"][3][1] = json!("uno.5V");
        assert!(check(&request).is_err());
        request["circuit"] = esp_circuit(board.id, low, other);
        request["circuit"]["wires"].as_array_mut().unwrap().drain(2..4);
        for key in ["layout", "parts", "properties"] {
            request["circuit"][key].as_object_mut().unwrap().remove("pull");
        }
        assert_eq!(check(&request).unwrap(), Requirement::Esp);
        request["circuit"] = graph;
        request["board"] = json!("uno");
        assert!(check(&request).is_err());
    }
    for (id, bad) in
        [("esp32", 24), ("esp32", 31), ("esp32s2", 22), ("esp32s3", 25), ("esp32c3", 22), ("esp32c6", 31)]
    {
        assert!(validated_panel(&esp_circuit(id, bad, 4)).is_err());
    }
}

#[test]
#[ignore = "simulator esp32: contacts and conflicts on classic ESP32 boards"]
fn esp_wiring_esp32() -> Result<()> {
    esp_wiring(0)
}

#[test]
#[ignore = "simulator esp32: contacts and conflicts on ESP32-S2"]
fn esp_wiring_s2() -> Result<()> {
    esp_wiring(2)
}

#[test]
#[ignore = "simulator esp32: contacts and conflicts on ESP32-S3"]
fn esp_wiring_s3() -> Result<()> {
    esp_wiring(9)
}

#[test]
#[ignore = "simulator esp32: contacts and conflicts on ESP32-C3"]
fn esp_wiring_c3() -> Result<()> {
    esp_wiring(5)
}

#[test]
#[ignore = "simulator esp32: contacts and conflicts on ESP32-C6"]
fn esp_wiring_c6() -> Result<()> {
    esp_wiring(13)
}

fn esp_wiring(chip: u16) -> Result<()> {
    let tools = live::esp_wiring_tools()?;
    for board in crate::boards::fixed().filter(|b| matches!(b.pins, crate::boards::Pins::Esp32(n, _) if n == chip))
    {
        // The last one can be an output, for the direction conflict.
        let pins = match chip {
            0 => [34, 33, 4],
            2 => [39, 40, 4],
            9 => [41, 42, 4],
            5 => [4, 5, 4],
            13 => [18, 19, 4],
            _ => return Err("Unexpected ESP chip".into()),
        };
        let [input, output, both] = usable(board.id, pins);
        let graph = esp_circuit(board.id, input, output);
        for mode in ["INPUT", "OUTPUT"] {
            let contact = if mode == "OUTPUT" { both } else { input };
            let circuit = if mode == "OUTPUT" { esp_circuit(board.id, contact, output) } else { graph.clone() };
            let (read, write) = (written(board.id, contact), written(board.id, output));
            let source = format!(
                "void setup() {{ pinMode({read},{mode}); pinMode({write},OUTPUT); Serial.begin(115200); Serial.println(\"ESP contact\"); }}\nvoid loop() {{ digitalWrite({write},!digitalRead({read})); delay(1); }}"
            );
            // 0 only observes.
            let probe = if contact == 0 { crate::desktop::PULSE_D0 } else { contact };
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":probe,"circuit":circuit}),
            )?)?;
            let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
            let result = tools.desktop(&control, &sketch);
            let log = control.diagnostics.unwrap().into_inner().unwrap();
            eprintln!("{} {mode} {log}", board.id);
            if mode == "OUTPUT" {
                assert!(result.is_err() && log.contains(&format!("Driver conflict on GPIO{both}")), "{result:?}");
                continue;
            }
            let value = result?;
            let probe = &value["probe"];
            let uart: Vec<u8> = serde_json::from_value(probe["uart"].clone())?;
            eprintln!("{} {}", value["run"], String::from_utf8_lossy(&uart));
            assert!(String::from_utf8_lossy(&uart).contains("ESP contact"));
            assert_eq!(
                probe["pins"].as_object().unwrap().len(),
                crate::design::chip_gpio(board.id).unwrap().0.count_ones() as usize
            );
            for (pin, driven) in [(input, false), (output, true)] {
                let states = probe["pins"][format!("GPIO{pin}")]["samples"].as_array().unwrap();
                eprintln!("GPIO{pin} {states:?}");
                let levels = states.iter().filter(|v| v[1] == driven).map(|v| v[2] == true).collect::<Vec<_>>();
                assert!(levels.ends_with(&[!driven, driven, !driven]), "{states:?}");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "simulator esp32: start states and sensors"]
fn esp_start_states() -> Result<()> {
    for (board, pins, lamp) in [("esp32", [34, 35, 32, 33, 25], 18), ("esp32c3", [4, 5, 6, 7, 10], 0)] {
        // QEMU closes the switch only after a second. Parts that drive their pin are right at once.
        super::wiring::check_start_states(("GPIO", "uno.3V3", 115200), board, pins, lamp, "11100")?;
    }
    Ok(())
}

#[test]
#[ignore = "simulator esp32: live panel, pause and GPIO0"]
fn esp_live_panel() -> Result<()> {
    let tools = live::esp_wiring_tools()?;
    let source = "void setup(){pinMode(0,INPUT);pinMode(42,OUTPUT);}
void loop(){digitalWrite(42,!digitalRead(0));delay(1);}";
    let (sketch, _) = prepared(&serde_json::to_vec(
        &json!({"board":"esp32s3","source":source,"tabs":{},"simulate":true,"circuit":esp_circuit("esp32s3",0,42)}),
    )?)?;
    let op = Operation::default();
    std::thread::scope(|scope| {
        let job = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
        let deadline = Instant::now() + Duration::from_secs(150);
        let mut passed = 0;
        for (command, lit) in [(0, false), (4, true), (6, true), (2, true), (0, false)] {
            if command & 2 != 0 {
                op.panel(command);
                std::thread::sleep(Duration::from_millis(180));
            }
            while Instant::now() < deadline && !job.is_finished() {
                let state = op.panel(command);
                if state.ready
                    && state.outputs & (1 << 42) != 0
                    && (state.levels & (1 << 42) != 0) == lit
                    && (state.levels & 1 == 0) == lit
                {
                    passed += 1;
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        let built = op.take_built();
        op.panel(1);
        let result = job.join().unwrap();
        assert!(result.is_ok(), "{result:?} {:?}", op.0.diagnostics);
        assert_eq!(passed, 5);
        let log = built.as_ref().and_then(|built| built["compiler_output"].as_str());
        assert!(log.is_some_and(|log| log.contains("Global variables use ")), "{built:?}");
    });
    Ok(())
}

#[test]
fn live_plain_sketch_validation_and_requirements() {
    for board in crate::boards::fixed().filter(|b| can_simulate(b.id)) {
        let live_req = json!({"board":board.id,"source":"void setup(){} void loop(){}","tabs":{},"simulate":true,"live":true});
        let req = simulator_requirement(&serde_json::to_vec(&live_req).unwrap()).unwrap();
        if board.family() == Family::Esp32 {
            assert_eq!(req, Requirement::Esp, "{}", board.id);
        } else {
            assert_eq!(req, Requirement::Avr, "{}", board.id);
        }
    }
    // Reject live without simulate or combined with probe.
    for bad in [
        json!({"board":"esp32","source":"","tabs":{},"simulate":false,"live":true}),
        json!({"board":"esp32","source":"","tabs":{},"simulate":true,"live":true,"probe":0}),
    ] {
        assert!(Sketch::parse(&serde_json::to_vec(&bad).unwrap()).is_err(), "{bad}");
    }
}

#[test]
#[ignore = "simulator esp32: UART in both directions"]
fn esp_live_bidirectional_uart() -> Result<()> {
    let tools = live::esp_wiring_tools()?;
    let selected = std::env::var("SIFLUX_TEST_BOARD").ok();
    let cases: &[(&str, bool)] = &[
        ("esp32", false),
        ("esp32s3", true),
        ("esp32c3", false),
        ("esp32c6", false),
        ("esp32s2", false),
        // Their Serial goes to USB, except in the simulator.
        ("c6-supermini", false),
        ("xiao-c3", false),
        ("nano-esp32", false),
    ];
    for &(board_id, with_circuit) in cases {
        if selected.as_ref().is_some_and(|id| id != board_id) {
            continue;
        }
        let mode = esp_uart_mode(board_id).unwrap();
        let c6_init = if mode == EspUartMode::BidirectionalFifoFull { "Serial.setRxFIFOFull(1);" } else { "" };
        let (source, circuit) = if with_circuit {
            let src = format!(
                "void setup(){{pinMode(42,OUTPUT);digitalWrite(42,LOW);Serial.begin(115200);{c6_init}Serial.println(\"READY\");}}
void loop(){{if(Serial.available()){{String line=Serial.readStringUntil('\\n');line.trim();if(line==\"LED1\")digitalWrite(42,HIGH);else if(line==\"LED0\")digitalWrite(42,LOW);Serial.print(\"ECHO:\");Serial.println(line);}}delay(10);}}"
            );
            (src, Some(esp_circuit(board_id, 0, 42)))
        } else {
            let src = format!(
                "void setup(){{Serial.begin(115200);{c6_init}Serial.println(\"READY\");}}
void loop(){{if(Serial.available()){{String line=Serial.readStringUntil('\\n');line.trim();Serial.print(\"ECHO:\");Serial.println(line);}}delay(10);}}"
            );
            (src, None)
        };
        let request = json!({
            "board": board_id,
            "source": source,
            "tabs": {},
            "simulate": true,
            "live": circuit.is_none(),
            "circuit": circuit,
        });
        let (sketch, _) = prepared(&serde_json::to_vec(&request)?)?;
        let op = Operation::default();
        std::thread::scope(|scope| -> Result<()> {
            let job = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut seen_total = 0u64;
            let mut stream = String::new();
            let wait_for = |op: &Operation,
                            seen_total: &mut u64,
                            stream: &mut String,
                            needle: &str,
                            expect_gpio42: Option<bool>|
             -> Result<()> {
                while Instant::now() < deadline && !job.is_finished() {
                    let sample = op.panel(0);
                    if let Some((total, tail)) = op.uart(*seen_total) {
                        *seen_total = total;
                        *stream = String::from_utf8_lossy(&tail).into_owned();
                    }
                    let gpio_ok = expect_gpio42.is_none_or(|high| {
                        sample.ready && sample.outputs & (1 << 42) != 0 && (sample.levels & (1 << 42) != 0) == high
                    });
                    if sample.ready && stream.contains(needle) && gpio_ok {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(format!("{board_id} timed out waiting for {needle:?}, stream={stream:?}").into())
            };
            wait_for(&op, &mut seen_total, &mut stream, "READY", None)?;
            if mode == EspUartMode::TxOnly {
                assert_eq!(op.uart_status(), UartStatus::Unavailable);
                assert!(!op.send_uart(b"blocked\n"));
            } else {
                while Instant::now() < deadline && op.uart_status() != UartStatus::Ready {
                    let _ = op.panel(0);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert_eq!(op.uart_status(), UartStatus::Ready, "{board_id} receiver not ready");
                if with_circuit {
                    assert!(op.send_uart(b"LED1\n"));
                    wait_for(&op, &mut seen_total, &mut stream, "ECHO:LED1", Some(true))?;
                    assert!(op.send_uart(b"LED0\n"));
                    wait_for(&op, &mut seen_total, &mut stream, "ECHO:LED0", Some(false))?;
                } else {
                    assert!(op.send_uart(b"hello\n"));
                    wait_for(&op, &mut seen_total, &mut stream, "ECHO:hello", None)?;
                    // Pause blocks sending, resume restores bidirectional I/O.
                    let _ = op.panel(2);
                    assert_eq!(op.uart_status(), UartStatus::Unavailable);
                    assert!(!op.send_uart(b"paused\n"));
                    let _ = op.panel(0);
                    while Instant::now() < deadline && op.uart_status() != UartStatus::Ready {
                        let _ = op.panel(0);
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    assert!(op.send_uart("µ42\n".as_bytes()));
                    wait_for(&op, &mut seen_total, &mut stream, "ECHO:µ42", None)?;
                }
            }
            op.panel(1);
            let result = job.join().unwrap().map_err(std::io::Error::other)?;
            assert_eq!(result["interactive"]["icount_sleep"], json!(true));
            assert_eq!(result["interactive"]["uart_rx"], json!(mode != EspUartMode::TxOnly));
            eprintln!("{board_id} PASS run={} total_uart={seen_total}", result["run"]);
            Ok(())
        })?;
    }
    Ok(())
}
