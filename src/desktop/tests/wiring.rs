use super::*;
use crate::desktop::display::Picture;
use std::time::{Duration, Instant};

pub(super) fn check_wiring(board: Board) -> Result<()> {
    let tools = live::wiring_test_tools()?;
    let count = crate::design::gpio_count(board.id).unwrap();
    let input = count - 1;
    let output = count - 2;
    let graph = json!({"version":2,"parts":{"uno":crate::design::wiring_kind(board.id),"sw":"Pushbutton","led":"LED","r":"Resistor"},
        "layout":{"uno":[0,0],"sw":[200,0],"led":[200,100],"r":[200,200]},
        "wires":[["sw.A",format!("uno.D{input}")],["sw.B","uno.GND"],["r.1",format!("uno.D{output}")],["r.2","led.A"],["led.K","uno.GND"]]});
    let serial = if matches!(board.id, "leonardo" | "micro") { "Serial1" } else { "Serial" };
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
            let deadline = Instant::now() + Duration::from_secs(60);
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

/// Two displays on the same clock and data, with a different picture on each module.
const PICTURES: &str = "#include <SPI.h>
const byte SELECT[] = {10, 9};
void put(byte value) {
#if HARDWARE
  SPI.transfer(value);
#else
  shiftOut(DATA, CLOCK, MSBFIRST, value);
#endif
}
void send(byte display, byte target, const byte *values) {
  digitalWrite(SELECT[display], LOW);
  for (byte n = 0; n < 2; n++) { put(target); put(values[n]); }
  digitalWrite(SELECT[display], HIGH);
}
void setup() {
  for (byte n = 0; n < 2; n++) { digitalWrite(SELECT[n], HIGH); pinMode(SELECT[n], OUTPUT); }
#if HARDWARE
  SPI.begin();
#else
  pinMode(CLOCK, OUTPUT); pinMode(DATA, OUTPUT);
#endif
  for (byte display = 0; display < 2; display++) {
    const byte setup[][3] = {{15, 0, 0}, {9, 0, 0}, {11, 7, 7}, {10, 0, 15}, {12, 1, 1}};
    for (auto &command : setup) send(display, command[0], command + 1);
    for (byte row = 0; row < 8; row++) {
      byte left = 0x80 >> row, right = display * 16 + row;
      byte values[] = {left, right};
      send(display, row + 1, values);
    }
  }
}
void loop() {}";

#[test]
#[ignore = "simulator avr: LED matrices on an Uno"]
fn avr_led_matrix() -> Result<()> {
    check_matrices("uno", [11, 13], true)?;
    check_matrices("uno", [6, 7], false)
}

#[test]
#[ignore = "simulator avr: LED matrices on a Mega"]
fn avr_led_matrix_mega() -> Result<()> {
    check_matrices("mega2560", [51, 52], true)?;
    check_matrices("mega2560", [30, 45], false)
}

/// Runs a sketch until its displays look right.
fn wait_for_pictures(request: &Value, mut right: impl FnMut(&BTreeMap<String, Picture>) -> bool) -> Result<()> {
    watch_pictures(request, |shown, _| Ok(right(shown)))
}

/// Runs a sketch and looks at its displays until `done`. It also gets the simulated seconds of the look before
/// and of this one. What is new came between them, however long this computer was busy with something else.
fn watch_pictures(
    request: &Value,
    mut done: impl FnMut(&BTreeMap<String, Picture>, [f64; 2]) -> std::result::Result<bool, String>,
) -> Result<()> {
    let op = Operation::default();
    let mut seconds = 0.;
    // The recording of the pins has a point for every hundredth of a simulated second.
    let mut clock = || {
        if let Some((capture, tick)) =
            op.take_capture().and_then(|c| c.points.last().map(|p| p.tick).map(|t| (c, t)))
        {
            seconds = tick as f64 / capture.hz as f64;
        }
        seconds
    };
    std::thread::scope(|scope| {
        let run = scope.spawn(|| op.run(request.to_string().as_bytes()));
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut before = 0.;
        loop {
            let start = clock();
            let shown = op.pictures();
            let looked = shown.as_ref().map_or(Ok(false), |shown| done(shown, [before, clock()]));
            let late = Instant::now() > deadline || run.is_finished();
            if looked != Ok(false) || late {
                op.cancel();
                let result = run.join().unwrap();
                return match looked {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(format!("{} shows {shown:?}, {result}", request["board"]).into()),
                    Err(error) => Err(format!("{} {error} and shows {shown:?}", request["board"]).into()),
                };
            }
            if shown.is_some() {
                before = start;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    })
}

fn check_matrices(board: &str, [data, clock]: [u8; 2], hardware: bool) -> Result<()> {
    let mut wires = vec![];
    for (id, select) in [("a", 10), ("b", 9)] {
        for (terminal, pin) in [("CLK", clock), ("CS", select), ("DIN", data)] {
            wires.push(json!([format!("{id}.{terminal}"), format!("uno.D{pin}")]));
        }
        wires.extend([json!([format!("{id}.VCC"), "uno.5V"]), json!([format!("{id}.GND"), "uno.GND"])]);
    }
    let graph = json!({"version":2,"layout":{"uno":[0,0],"a":[0,0],"b":[0,0]},
        "parts":{"uno":crate::design::wiring_kind(board),"a":"LED matrix","b":"LED matrix"},
        "properties":{"a":{"grid":"1x2"},"b":{"grid":"2x1 snake"}},"wires":wires});
    let source =
        format!("#define HARDWARE {}\n#define DATA {data}\n#define CLOCK {clock}\n{PICTURES}", u8::from(hardware));
    let request = json!({"board":board,"source":source,"tabs":{},"simulate":true,"live":true,"circuit":graph});
    wait_for_pictures(&request, |shown| {
        ["a", "b"].into_iter().enumerate().all(|(display, id)| {
            let Some(Picture::Matrix(picture)) = shown.get(id) else { return false };
            let [right, left] = &picture.modules[..] else { return false };
            left.rows == std::array::from_fn(|row| 0x80 >> row)
                && right.rows == std::array::from_fn(|row| (display * 16 + row) as u8)
                && (left.brightness, right.brightness) == (1. / 32., 31. / 32.)
                && matches!(picture.state, display::matrix::State::On(_))
        })
    })
}

/// What the example shows from each column of its text on, by row with the first module in the lowest bits.
/// The text comes in from the right and leaves on the left.
fn scrolled_text() -> Vec<[u32; 8]> {
    const H: [u8; 5] = [0x7f, 0x08, 0x08, 0x08, 0x7f];
    const E: [u8; 5] = [0x7f, 0x49, 0x49, 0x49, 0x41];
    const L: [u8; 5] = [0x7f, 0x40, 0x40, 0x40, 0x40];
    const O: [u8; 5] = [0x3e, 0x41, 0x41, 0x41, 0x3e];
    const W: [u8; 5] = [0x3f, 0x40, 0x38, 0x40, 0x3f];
    const R: [u8; 5] = [0x7f, 0x09, 0x19, 0x29, 0x46];
    const D: [u8; 5] = [0x7f, 0x41, 0x41, 0x22, 0x1c];
    let letters = [H, E, L, L, O, [0; 5], W, O, R, L, D];
    let mut columns = vec![0; 32];
    columns.extend(letters.iter().flat_map(|letter| letter.iter().copied().chain([0])));
    columns.extend([0; 32]);
    let row = |shown: &[u8], row: usize| shown.iter().fold(0, |dots, c| dots << 1 | u32::from(c >> row & 1));
    columns.windows(32).map(|shown| std::array::from_fn(|y| row(shown, y))).collect()
}

#[test]
#[ignore = "simulator avr: the LED matrix example"]
fn avr_led_matrix_example() -> Result<()> {
    let circuit: Value = serde_json::from_str(include_str!("../../../fixtures/matrix.json"))?;
    let source = include_str!("../../../fixtures/matrix.ino");
    let text = scrolled_text();
    for board in ["uno", "mega2560"] {
        let mut graph = circuit.clone();
        graph["parts"]["uno"] = json!(crate::design::wiring_kind(board));
        let request = json!({"board":board,"source":source,"tabs":{},"simulate":true,"live":true,"circuit":graph});
        // The first and the last picture of this pass, as the column and when it was there.
        let mut pass: Option<[(usize, [f64; 2]); 2]> = None;
        watch_pictures(&request, |shown, time| {
            let Some(Picture::Matrix(picture)) = shown.get("MATRIX1") else { return Ok(false) };
            let rows: [u32; 8] = std::array::from_fn(|y| {
                picture.modules.iter().rev().fold(0, |dots, module| dots << 8 | u32::from(module.rows[y]))
            });
            // Between two passes there is no text.
            if rows == [0; 8] {
                return Ok(false);
            }
            let Some(column) = text.iter().position(|dots| *dots == rows) else {
                // The rows change one after the other, from the top.
                let half = |two: &[[u32; 8]]| (1..8).any(|n| rows[..n] == two[1][..n] && rows[n..] == two[0][n..]);
                return if text.windows(2).any(half) { Ok(false) } else { Err("is not the text".into()) };
            };
            let [first, last] = *pass.insert(match pass {
                Some([first, last]) if last.0 <= column => [first, (column, time)],
                _ => [(column, time); 2],
            });
            let columns = (last.0 - first.0) as f64;
            // Until the last letter is there, at the right edge.
            if columns < 24. || last.0 < 66 {
                return Ok(false);
            }
            // Each picture stays for one column. It takes 40 ms and the time to draw.
            let least = (last.1[0] - first.1[1]) / (columns + 1.);
            let most = (last.1[1] - first.1[0]) / (columns - 1.);
            eprintln!("{board}: {least:.4} to {most:.4} s for each of {columns} columns");
            if least < 0.06 && most > 0.04 {
                Ok(true)
            } else {
                Err(format!("takes {least} to {most} s for a column"))
            }
        })?;
    }
    Ok(())
}

/// Adds an LED, because pins that only have I2C displays are not recorded and give no time.
fn add_clock(graph: &mut Value) {
    for (id, kind) in [("r9", "Resistor"), ("led9", "LED")] {
        (graph["parts"][id], graph["layout"][id]) = (json!(kind), json!([0, 0]));
    }
    let wires = graph["wires"].as_array_mut().unwrap();
    wires.extend([json!(["r9.1", "uno.D7"]), json!(["r9.2", "led9.A"]), json!(["led9.K", "uno.GND"])]);
}

/// Whether an example that counts seconds took two from its 0 to its 2.
fn two_seconds(start: Option<[f64; 2]>, end: [f64; 2]) -> std::result::Result<bool, String> {
    let start = start.ok_or("never showed 0")?;
    let (least, most) = (end[0] - start[1], end[1] - start[0]);
    eprintln!("{least:.3} to {most:.3} s from 0 to 2");
    if least < 2.1 && most > 1.9 { Ok(true) } else { Err(format!("takes {least} to {most} s from 0 to 2")) }
}

/// The I2C pins of a board, and displays of these kinds and addresses on them.
fn on_i2c(board: &str, displays: &[(&str, &str, &str)]) -> Value {
    let [data, clock] = if board == "uno" { ["uno.A4", "uno.A5"] } else { ["uno.D20", "uno.D21"] };
    let mut graph = json!({"version":2,"layout":{"uno":[0,0]},"properties":{},"wires":[],
        "parts":{"uno":crate::design::wiring_kind(board)}});
    for (id, kind, address) in displays {
        graph["layout"][id] = json!([0, 0]);
        graph["parts"][id] = json!(kind);
        graph["properties"][id] = json!({"address":address});
        for (terminal, pin) in [("SDA", data), ("SCL", clock), ("VCC", "uno.5V"), ("GND", "uno.GND")] {
            graph["wires"].as_array_mut().unwrap().push(json!([format!("{id}.{terminal}"), pin]));
        }
    }
    graph
}

/// Two displays with other pictures: a diagonal, and a frame around everything.
const SCREENS: &str = "#include <Wire.h>
void send(byte address, byte kind, const byte *values, byte count) {
  Wire.beginTransmission(address); Wire.write(kind); Wire.write(values, count);
  if (Wire.endTransmission() != 0) for (;;);
}
void setup() {
  Wire.begin(); Wire.setClock(400000);
  for (byte n = 0; n < 2; n++) {
    byte address = 0x3C + n;
    const byte setup[] = {0x8D, 0x14, 0x20, 0, 0xA1, 0xC8, 0xDA, 0x12, 0x81, n ? 0xFF : 0x3F, 0xAF};
    send(address, 0x00, setup, sizeof(setup));
    for (byte page = 0; page < 8; page++) {
      for (byte column = 0; column < 128; column += 16) {
        byte dots[16];
        for (byte x = 0; x < 16; x++) {
          byte at = column + x;
          dots[x] = n == 0 ? (at / 8 == page ? 1 << at % 8 : 0)
            : at == 0 || at == 127 ? 0xFF : page == 0 ? 0x01 : page == 7 ? 0x80 : 0;
        }
        send(address, 0x40, dots, 16);
      }
    }
  }
  Wire.requestFrom(0x3D, 1);
  Serial.begin(9600); Serial.println(Wire.read());
}
void loop() {}";

#[test]
#[ignore = "simulator avr: two OLED displays on one bus"]
fn avr_oled() -> Result<()> {
    for board in ["uno", "mega2560"] {
        let graph = on_i2c(board, &[("a", "OLED display", "0x3C"), ("b", "OLED display", "0x3D")]);
        let request =
            json!({"board":board,"source":SCREENS,"tabs":{},"simulate":true,"live":true,"circuit":graph});
        wait_for_pictures(&request, |shown| {
            let [Some(Picture::Oled(a)), Some(Picture::Oled(b))] = ["a", "b"].map(|id| shown.get(id)) else {
                return false;
            };
            let edge = |line| if line == 0 || line == 63 { u128::MAX } else { 1 << 127 | 1 };
            *a.rows == std::array::from_fn(|line| 1 << (127 - line))
                && *b.rows == std::array::from_fn(edge)
                && (a.brightness, b.brightness) == (0.25, 1.)
                && [a.state, b.state] == [display::oled::State::On; 2]
        })?;
    }
    Ok(())
}

#[test]
#[ignore = "simulator avr: a sketch with the wrong OLED address"]
fn avr_oled_address() -> Result<()> {
    let graph = on_i2c("uno", &[("a", "OLED display", "0x3D")]);
    let request = json!({"board":"uno","source":SCREENS,"tabs":{},"simulate":true,"live":true,"circuit":graph});
    let right = "The sketch calls 0x3C, this display is 0x3D";
    wait_for_pictures(&request, |shown| shown.get("a").is_some_and(|picture| picture.text() == right))
}

#[test]
#[ignore = "simulator avr: the OLED example"]
fn avr_oled_example() -> Result<()> {
    let circuit: Value = serde_json::from_str(include_str!("../../../fixtures/oled.json"))?;
    let source = include_str!("../../../fixtures/oled.ino");
    // Letters are twice as large as in the font, and 12 dots apart.
    let written = |rows: &[u128; 64], [left, top]: [usize; 2], letters: &[[u8; 5]]| {
        letters.iter().enumerate().all(|(n, columns)| {
            (0..14).all(|y| {
                (0..10).all(|x| {
                    let dot = columns[x / 2] >> (y / 2) & 1;
                    (rows[top + y] >> (127 - left - 12 * n - x) & 1) as u8 == dot
                })
            })
        })
    };
    let hello = [
        [0x7f, 0x08, 0x08, 0x08, 0x7f],
        [0x7f, 0x49, 0x49, 0x49, 0x41],
        [0x7f, 0x40, 0x40, 0x40, 0x40],
        [0x7f, 0x40, 0x40, 0x40, 0x40],
        [0x3e, 0x41, 0x41, 0x41, 0x3e],
    ];
    for board in ["uno", "mega2560"] {
        let mut graph = circuit.clone();
        graph["parts"]["uno"] = json!(crate::design::wiring_kind(board));
        if board != "uno" {
            graph["wires"][2][1] = json!("uno.D21");
            graph["wires"][3][1] = json!("uno.D20");
        }
        add_clock(&mut graph);
        let request = json!({"board":board,"source":source,"tabs":{},"simulate":true,"live":true,"circuit":graph});
        let mut started = None;
        watch_pictures(&request, |shown, time| {
            let Some(Picture::Oled(picture)) = shown.get("OLED1") else { return Ok(false) };
            if picture.state != display::oled::State::On || !written(&picture.rows, [34, 8], &hello) {
                return Ok(false);
            }
            let digit = |columns| written(&picture.rows, [28, 40], &[columns]);
            if digit([0x3e, 0x51, 0x49, 0x45, 0x3e]) {
                started.get_or_insert(time);
            }
            if digit([0x42, 0x61, 0x51, 0x49, 0x46]) { two_seconds(started, time) } else { Ok(false) }
        })?;
    }
    Ok(())
}

/// An OLED display and an LCD display on the same wires. The first is filled, and the second gets text,
/// a custom character and a cursor.
const TWO_KINDS: &str = "#include <Wire.h>
byte light = 0x08;
void adapter(byte pins) {
  Wire.beginTransmission(0x3F); Wire.write(pins | light);
  if (Wire.endTransmission() != 0) for (;;);
}
void half(byte bits, byte kind) { adapter(bits | kind); adapter(bits | kind | 4); adapter(bits | kind); }
void send(byte value, byte kind) { half(value & 0xF0, kind); half(value << 4, kind); }
void command(byte value) { send(value, 0); delay(2); }
void write(const char *text) { while (*text) send(*text++, 1); }
void setup() {
  Wire.begin(); Wire.setClock(400000);
  const byte start[] = {0x30, 0x30, 0x30, 0x20};
  for (byte bits : start) { half(bits, 0); delay(5); }
  const byte setup[] = {0x28, 0x0E, 0x01, 0x40 | 7 << 3};
  for (byte value : setup) command(value);
  for (byte n = 0; n < 8; n++) send(1 << (n % 5), 1);
  command(0x80); write(\"Hello, LCD\");
  Wire.beginTransmission(0x3C);
  const byte on[] = {0, 0x8D, 0x14, 0x20, 0, 0xAF};
  Wire.write(on, sizeof(on)); Wire.endTransmission();
  for (int n = 0; n < 64; n++) {
    Wire.beginTransmission(0x3C); Wire.write(0x40);
    for (byte x = 0; x < 16; x++) Wire.write(0xFF);
    Wire.endTransmission();
  }
  command(0xC0 + 12); send(7, 1); write(\"ok\");
}
void loop() {}";

/// A line of an LCD display as text, with a `?` for letters that these tests do not use.
fn letters(line: &[[u8; 8]; 16]) -> String {
    const KNOWN: &[(char, [u8; 7])] = &[
        (' ', [0; 7]),
        ('H', [0x11, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11]),
        ('E', [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f]),
        ('L', [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f]),
        ('O', [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e]),
        ('C', [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e]),
        ('D', [0x1c, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1c]),
        ('S', [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e]),
        ('e', [0, 0, 0x0e, 0x11, 0x1f, 0x10, 0x0e]),
        ('l', [0x0c, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e]),
        ('o', [0, 0, 0x0e, 0x11, 0x11, 0x11, 0x0e]),
        ('k', [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12]),
        (',', [0, 0, 0, 0, 0x0c, 0x04, 0x08]),
        ('0', [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e]),
        ('2', [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f]),
        ('♥', [0, 0x0a, 0x1f, 0x1f, 0x0e, 0x04, 0]),
        ('#', [1, 2, 4, 8, 16, 1, 2]),
    ];
    let letter = |dots: &[u8; 8]| KNOWN.iter().find(|(_, rows)| dots[..7] == *rows).map_or('?', |(c, _)| *c);
    line.iter().map(letter).collect::<String>().trim_end().into()
}

#[test]
#[ignore = "simulator avr: an LCD and an OLED display on one bus"]
fn avr_lcd() -> Result<()> {
    for board in ["uno", "mega2560"] {
        let graph = on_i2c(board, &[("a", "OLED display", "0x3C"), ("b", "LCD display", "0x3F")]);
        let request =
            json!({"board":board,"source":TWO_KINDS,"tabs":{},"simulate":true,"live":true,"circuit":graph});
        wait_for_pictures(&request, |shown| {
            let (Some(Picture::Oled(a)), Some(Picture::Lcd(b))) = (shown.get("a"), shown.get("b")) else {
                return false;
            };
            let [first, second] = &*b.characters;
            // The cursor is after the last letter.
            *a.rows == [u128::MAX; 64]
                && [letters(first), letters(second)] == ["Hello, LCD".into(), format!("{:12}#ok", "")]
                && second[15] == [0, 0, 0, 0, 0, 0, 0, 0x1f]
                && b.light
                && (a.state, b.state) == (display::oled::State::On, display::lcd::State::On)
        })?;
    }
    Ok(())
}

#[test]
#[ignore = "simulator avr: the LCD example"]
fn avr_lcd_example() -> Result<()> {
    let circuit: Value = serde_json::from_str(include_str!("../../../fixtures/lcd.json"))?;
    let source = include_str!("../../../fixtures/lcd.ino");
    for board in ["uno", "mega2560"] {
        let mut graph = circuit.clone();
        graph["parts"]["uno"] = json!(crate::design::wiring_kind(board));
        if board != "uno" {
            graph["wires"][2][1] = json!("uno.D20");
            graph["wires"][3][1] = json!("uno.D21");
        }
        add_clock(&mut graph);
        let request = json!({"board":board,"source":source,"tabs":{},"simulate":true,"live":true,"circuit":graph});
        let mut started = None;
        watch_pictures(&request, |shown, time| {
            let Some(Picture::Lcd(picture)) = shown.get("LCD1") else { return Ok(false) };
            let [first, second] = &*picture.characters;
            if picture.state != display::lcd::State::On || letters(first) != "    HELLO ♥" {
                return Ok(false);
            }
            if letters(second) == "    0 SEC" {
                started.get_or_insert(time);
            }
            if letters(second) == "    2 SEC" { two_seconds(started, time) } else { Ok(false) }
        })?;
    }
    Ok(())
}
