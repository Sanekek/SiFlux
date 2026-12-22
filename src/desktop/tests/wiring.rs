use super::*;
use std::time::{Duration, Instant};
#[test]
#[ignore = "simulator avr: wiring and conflicts"]
fn check_wiring() -> Result<()> {
    let tools = live::wiring_test_tools()?;
    for board in crate::boards::BOARDS {
        let Some(count) = crate::design::gpio_count(board.id) else { continue };
        let input = count - 1;
        let output = count - 2;
        let graph = json!({"version":2,"parts":{"uno":crate::design::wiring_kind(board.id),"sw":"Pushbutton","led":"LED","r":"Resistor"},
        "layout":{"uno":[0,0],"sw":[200,0],"led":[200,100],"r":[200,200]},
        "wires":[["sw.A",format!("uno.D{input}")],["sw.B","uno.GND"],["r.1",format!("uno.D{output}")],["r.2","led.A"],["led.K","uno.GND"]]});
        let serial = if matches!(board.pins, crate::boards::Pins::Micro | crate::boards::Pins::Leonardo) {
            "Serial1"
        } else {
            "Serial"
        };
        for mode in ["INPUT_PULLUP", "OUTPUT"] {
            let source = format!(
                "void setup() {{ pinMode({input},{mode}); pinMode({output},OUTPUT); {serial}.begin(9600); {serial}.write('W'); }}\nvoid loop() {{ digitalWrite({output},!digitalRead({input})); }}"
            );
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":input,"circuit":graph}),
            )?)?;
            let result = tools.desktop(&Control::default(), &sketch);
            if mode == "OUTPUT" {
                assert!(result.is_err_and(|e| e.to_string().contains("Driver conflict")), "{}", board.id);
                continue;
            }
            let value = result?;
            // Arduino's code for the 32U4 always starts USB.
            let missing =
                if serial == "Serial1" { json!(["USB, which Serial uses on this chip"]) } else { Value::Null };
            assert_eq!(value["not_simulated"], missing, "{}", board.id);
            let probe = &value["probe"];
            eprintln!(
                "{} {} {}",
                value["run"],
                probe["pins"][format!("D{input}")],
                probe["pins"][format!("D{output}")]
            );
            assert_eq!(probe["uart"], json!([87]));
            assert_eq!(probe["pins"].as_object().unwrap().len(), count as usize);
            for (pin, driven) in [(input, false), (output, true)] {
                let states = probe["pins"][format!("D{pin}")]["samples"].as_array().unwrap();
                let levels = states.iter().filter(|v| v[1] == driven).map(|v| v[2] == true).collect::<Vec<_>>();
                assert!(levels.ends_with(&[!driven, driven, !driven]), "{states:?}");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "simulator avr: Mega GPIO and UART conflicts"]
fn live_mega_panel() -> Result<()> {
    let tools = live::wiring_test_tools()?;
    let graph = json!({"version":2,"parts":{"uno":"AVR mega2560","a":"Switch","b":"Pushbutton","buzz":"Buzzer"},
    "layout":{"uno":[0,0],"a":[200,0],"b":[200,200],"buzz":[200,400]},
    "wires":[["a.A","uno.D0"],["a.B","uno.GND"],["b.A","uno.D69"],["b.B","uno.GND"],["buzz.+","uno.D1"],["buzz.-","uno.GND"]]});
    for (setup, error) in [
        ("pinMode(0,INPUT_PULLUP);", None),
        ("", Some("Floating input")),
        ("Serial.begin(9600);", Some("UART enabled")),
    ] {
        let source = format!(
            "void setup() {{ {setup} pinMode(69,INPUT_PULLUP); pinMode(1,OUTPUT); }}\nvoid loop() {{ digitalWrite(1,!digitalRead(0) && !digitalRead(69)); }}"
        );
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":"mega2560","source":source,"tabs":{},"simulate":true,"circuit":graph}),
        )?)?;
        let op = Operation::default();
        if let Some(reason) = error {
            assert!(tools.desktop(&op.0, &sketch).unwrap_err().to_string().contains(reason));
            continue;
        }
        std::thread::scope(|scope| {
            let job = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
            let deadline = Instant::now() + Duration::from_secs(45);
            let mut passed = 0;
            for closed in [0, 1, 1 | (1u128 << 69), 1 << 69, 0] {
                while Instant::now() < deadline && !job.is_finished() {
                    let state = op.panel(closed << 2);
                    let mask = 1 | (1 << 69);
                    if state.ready
                        && state.outputs & 2 == 2
                        && state.levels & mask == mask ^ closed
                        && (state.levels & 2 != 0) == (closed == mask)
                    {
                        passed += 1;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
            op.panel(1);
            let result = job.join().unwrap();
            assert!(result.is_ok(), "{result:?} {:?}", op.0.diagnostics);
            assert_eq!(passed, 5);
        });
    }
    Ok(())
}
