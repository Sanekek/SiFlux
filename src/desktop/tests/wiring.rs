use super::*;
use std::time::{Duration, Instant};
#[test]
#[ignore = "simulator avr: wiring and conflicts, boards 1, 5, 9 and so on"]
fn check_wiring_1() -> Result<()> {
    check_wiring(0)
}

#[test]
#[ignore = "simulator avr: wiring and conflicts, boards 2, 6, 10 and so on"]
fn check_wiring_2() -> Result<()> {
    check_wiring(1)
}

#[test]
#[ignore = "simulator avr: wiring and conflicts, boards 3, 7, 11 and so on"]
fn check_wiring_3() -> Result<()> {
    check_wiring(2)
}

#[test]
#[ignore = "simulator avr: wiring and conflicts, boards 4, 8, 12 and so on"]
fn check_wiring_4() -> Result<()> {
    check_wiring(3)
}

/// Checks every fourth board. Together the tests check all of them, and they can run at once.
fn check_wiring(first: usize) -> Result<()> {
    let tools = live::wiring_test_tools()?;
    let boards = crate::boards::BOARDS.iter();
    let boards = boards.filter_map(|board| Some((board, crate::design::gpio_count(board.id)?)));
    for (board, count) in boards.skip(first).step_by(4) {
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

/// Parts that start on, seen by a sketch that reads them once in setup().
fn start_states(prefix: &str, rail: &str, board: &str, pins: [u8; 5], lamp: u8) -> Value {
    let [switch, slide, motion, obstacle, soil] = pins.map(|pin| format!("uno.{prefix}{pin}"));
    let mut graph = json!({"version":2,"layout":{},"parts":{
        "uno":crate::design::wiring_kind(board),"sw":"Switch","up":"Resistor","sl":"Slide switch",
        "pir":"Motion sensor","ir":"Obstacle sensor","soil":"Moisture sensor","k":"Relay",
        "m":"DC motor","bat":"Battery","rgb":"RGB LED","r":"Resistor"},
    "controls":{"sw":{"on":true},"sl":{"on":true},"pir":{"on":true},"ir":{"on":true},
        "soil":{"level":{"start":80,"min":10,"max":90}}},
    "wires":[["sw.A",switch],["sw.B","uno.GND"],["up.1","sw.A"],["up.2",rail],
        ["sl.C",slide],["sl.1","uno.GND"],["sl.2",rail],
        ["pir.VCC",rail],["pir.OUT",motion],["pir.GND","uno.GND"],
        ["ir.VCC",rail],["ir.OUT",obstacle],["ir.GND","uno.GND"],
        ["soil.VCC",rail],["soil.OUT",soil],["soil.GND","uno.GND"],
        ["k.VCC",rail],["k.IN",format!("uno.{prefix}{lamp}")],["k.GND","uno.GND"],
        ["bat.+","k.COM"],["k.NO","m.+"],["m.-","bat.-"],
        ["rgb.G","r.1"],["r.2",format!("uno.{prefix}{}", lamp + 1)],["rgb.K","uno.GND"]]});
    for id in graph["parts"].clone().as_object().unwrap().keys() {
        graph["layout"][id] = json!([0, 0]);
    }
    graph
}

/// Both outputs follow the first switch. The text shows what the sketch saw first.
fn start_sketch(pins: [u8; 5], lamp: u8, baud: u32) -> String {
    let [switch, slide, motion, obstacle, soil] = pins;
    let green = lamp + 1;
    format!(
        "void setup() {{ Serial.begin({baud}); pinMode({lamp},OUTPUT); pinMode({green},OUTPUT);
  const int pins[] = {{{switch},{slide},{motion},{obstacle},{soil}}};
  for (int pin : pins) {{ pinMode(pin,INPUT); }}
  delay(5);
  for (int pin : pins) {{ Serial.print(digitalRead(pin)); }}
  Serial.println(\" start\");
}}
void loop() {{ digitalWrite({lamp},!digitalRead({switch})); digitalWrite({green},digitalRead({switch})); delay(1); }}"
    )
}

/// `first` is what the sketch reads in setup(), one digit per pin.
pub(super) fn check_start_states(
    (prefix, rail, baud): (&str, &str, u32),
    board: &str,
    pins: [u8; 5],
    lamp: u8,
    first: &str,
) -> Result<()> {
    let graph = start_states(prefix, rail, board, pins, lamp);
    let source = start_sketch(pins, lamp, baud);
    let request = json!({"board":board,"source":source,"tabs":{},"simulate":true,"probe":pins[0],"circuit":graph});
    let result = Operation::default().run(&serde_json::to_vec(&request)?);
    assert!(result["error"].is_null(), "{result}");
    let probe = &result["probe"];
    let uart: Vec<u8> = serde_json::from_value(probe["uart"].clone())?;
    let text = String::from_utf8_lossy(&uart);
    assert!(text.contains(&format!("{first} start")), "{board}: {text}");
    // The pin test turns the switch off and back on.
    for (pin, driven, levels) in [
        (pins[0], false, [false, true, false]),
        (lamp, true, [true, false, true]),
        (lamp + 1, true, [false, true, false]),
    ] {
        let samples = probe["pins"][format!("{prefix}{pin}")]["samples"].as_array().unwrap();
        let seen: Vec<_> = samples.iter().filter(|s| s[1] == driven).map(|s| s[2] == true).collect();
        assert!(seen.ends_with(&levels), "{board} {prefix}{pin}: {samples:?}");
    }
    Ok(())
}

#[test]
#[ignore = "simulator avr: start states and sensors"]
fn avr_start_states() -> Result<()> {
    for board in ["uno", "mega2560"] {
        // Closed to ground, slid to the supply, motion high, obstacle low and wet soil low.
        check_start_states(("D", "uno.5V", 9600), board, [2, 3, 4, 5, 6], 8, "01100")?;
    }
    Ok(())
}

/// The sketch measures a distance and turns the servo by one degree per centimeter.
const RADAR: &str = "void setup() { pinMode(7,OUTPUT); pinMode(8,INPUT); pinMode(9,OUTPUT); }
void loop() {
  digitalWrite(7,HIGH); delayMicroseconds(10); digitalWrite(7,LOW);
  // A division takes 80 µs at 8 MHz, so it must not happen within the pulse.
  unsigned int us = 544 + pulseIn(8,HIGH,30000) * 32 / 181;
  digitalWrite(9,HIGH); delayMicroseconds(us); digitalWrite(9,LOW);
  delay(20);
}";

#[test]
#[ignore = "simulator avr: servo and distance sensor on 16 MHz boards"]
fn avr_servo_and_distance_sensor() {
    check_radar("uno", "uno.5V");
}

#[test]
#[ignore = "simulator avr: servo and distance sensor at 8 MHz"]
fn avr_servo_and_distance_sensor_8mhz() {
    check_radar("pro328-8", "uno.3V3");
}

#[test]
#[ignore = "simulator avr: servo and distance sensor on a Mega"]
fn avr_servo_and_distance_sensor_mega() {
    check_radar("mega2560", "uno.5V");
}

fn check_radar(board: &str, rail: &str) {
    use std::time::{Duration, Instant};
    let graph = json!({"version":2,"layout":{"uno":[0,0],"arm":[0,0],"eye":[0,0]},
        "parts":{"uno":crate::design::wiring_kind(board),"arm":"Servo","eye":"Distance sensor"},
        "controls":{"eye":{"level":{"start":30,"min":2,"max":400}}},
        "wires":[["arm.VCC",rail],["arm.SIG","uno.D9"],["arm.GND","uno.GND"],
            ["eye.VCC",rail],["eye.TRIG","uno.D7"],["eye.ECHO","uno.D8"],["eye.GND","uno.GND"]]});
    let request = json!({"board":board,"source":RADAR,"tabs":{},"simulate":true,"live":true,"circuit":graph});
    let op = Operation::default();
    std::thread::scope(|scope| {
        let run = scope.spawn(|| op.run(request.to_string().as_bytes()));
        let mut arms = vec![];
        for centimeters in [30., 150., 5.] {
            op.adc_controls(&BTreeMap::from([("eye".into(), ((centimeters - 2.) * 10.) as u16)]));
            let deadline = Instant::now() + Duration::from_secs(60);
            let arm = loop {
                let arm = op.readings().and_then(|all| all.get("arm").copied()).unwrap_or_default();
                let there = (arm.degrees - centimeters).abs() < 1.5 && matches!(arm.signal, Signal::Good(_));
                if there || Instant::now() > deadline || run.is_finished() {
                    break arm;
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            arms.push((centimeters, arm));
        }
        op.cancel();
        let result = run.join().unwrap();
        eprintln!("{board} {arms:?} {}", result["error"]);
        for (centimeters, arm) in arms {
            assert!((arm.degrees - centimeters).abs() < 1.5, "{board} {centimeters} cm: {arm:?} {result}");
        }
    });
}
