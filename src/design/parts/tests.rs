use super::analog::{Analysis, Setting, Trace, analyze};
use super::*;

/// An Uno circuit from `(id, kind)` pairs and `"a - b"` wires.
fn circuit(parts: &[(&str, &str)], wires: &[&str]) -> Value {
    let mut graph = json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[0,0]},"wires":[]});
    for (id, kind) in parts {
        graph["parts"][id] = json!(kind);
        graph["layout"][id] = json!([0, 0]);
    }
    graph["wires"] = wires.iter().map(|wire| json!(wire.split_once(" - ").unwrap())).collect();
    graph
}

fn check(graph: &Value) -> Value {
    describe(graph.to_string().as_bytes()).unwrap()
}

fn plan(graph: &Value) -> Value {
    let report = check(graph);
    assert_eq!(report["ready"], true, "{}", summarize_issues(&issues(&report)));
    report["interactive"].clone()
}

fn issue(graph: &Value) -> String {
    let report = check(graph);
    assert_eq!(report["ready"], false, "{}", report["interactive"]);
    summarize_issues(&issues(&report))
}

fn level(start: i16) -> Value {
    json!({"level":{"start":start,"min":0,"max":100}})
}

fn solve(graph: &Value, settings: &[(&str, Setting)]) -> Result<Trace, String> {
    let settings = settings.iter().map(|(id, setting)| (id.to_string(), *setting)).collect();
    analyze(graph.to_string().as_bytes(), &settings, Analysis::Dc)
}

fn volts(trace: &Trace, pin: &str) -> f64 {
    let net = trace.nets.iter().position(|net| net.iter().any(|p| p == pin)).unwrap();
    trace.samples[0].volts[net]
}

fn amps(trace: &Trace, branch: &str) -> f64 {
    trace.samples[0].amps[trace.branches.iter().position(|name| name == branch).unwrap()]
}

#[test]
fn start_states_are_checked_and_defaults_leave_no_trace() {
    let mut graph = circuit(&[("s", "Switch"), ("t", "Thermistor"), ("r", "Resistor")], &[]);
    let before = check(&graph);
    graph["controls"] = json!({"s":{"on":false},"t":{"level":{"start":25,"min":-40,"max":125}}});
    let same = check(&graph);
    assert!(same["graph"].get("controls").is_none());
    assert_eq!(same["connectivity_sha256"], before["connectivity_sha256"]);
    graph["controls"] = json!({"s":{"on":true},"t":{"level":{"start":-5,"min":-20,"max":40}}});
    let changed = check(&graph);
    assert_eq!(changed["graph"]["controls"], graph["controls"]);
    assert_eq!(changed["components"]["t"]["control"], graph["controls"]["t"]);
    assert_eq!(changed["nets"], before["nets"]);
    assert_ne!(changed["connectivity_sha256"], before["connectivity_sha256"]);
    for bad in [
        json!({"s":level(10)}),
        json!({"t":{"on":true}}),
        json!({"r":{"on":true}}),
        json!({"uno":{"on":true}}),
        json!({"gone":{"on":true}}),
        json!({"t":{"level":{"start":25,"min":25,"max":25}}}),
        json!({"t":{"level":{"start":25,"min":30,"max":60}}}),
        json!({"t":{"level":{"start":25,"min":-41,"max":60}}}),
        json!({"t":{"level":{"start":25,"min":0,"max":126}}}),
        json!({"t":{"level":{"start":25.5,"min":0,"max":60}}}),
        json!({"t":{"level":{"start":25,"min":0}}}),
        json!({"t":{"level":{"start":25,"min":0,"max":60,"step":1}}}),
    ] {
        graph["controls"] = bad.clone();
        assert!(describe(graph.to_string().as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn contacts_start_closed_when_they_start_on() {
    for (kind, toggle) in [
        ("Pushbutton", false),
        ("Limit switch", false),
        ("Switch", true),
        ("Reed switch", true),
        ("Tilt switch", true),
    ] {
        let mut graph = circuit(&[("s", kind)], &["uno.D2 - s.A", "s.B - uno.GND"]);
        assert_eq!(plan(&graph)["inputs"]["s"], json!({"pin":2,"pull":false,"toggle":toggle}));
        graph["controls"] = json!({"s":{"on":true}});
        assert_eq!(plan(&graph)["inputs"]["s"], json!({"pin":2,"pull":false,"toggle":toggle,"closed":true}));
    }
}

#[test]
fn slide_switch_works_across_the_supply_or_from_one_side() {
    // Starting off connects C to 1. A closed contact pulls the pin to its common side.
    for (wires, off, on) in [
        (
            &["uno.D2 - s.C", "s.1 - uno.5V", "s.2 - uno.GND"][..],
            json!({"pin":2,"pull":true,"toggle":true,"driven":true}),
            json!({"pin":2,"pull":true,"toggle":true,"driven":true,"closed":true}),
        ),
        (
            &["uno.D2 - s.C", "s.1 - uno.GND", "s.2 - uno.5V"],
            json!({"pin":2,"pull":true,"toggle":true,"driven":true,"closed":true,"reversed":true}),
            json!({"pin":2,"pull":true,"toggle":true,"driven":true,"reversed":true}),
        ),
        (
            &["uno.D2 - s.C", "s.2 - uno.GND"],
            json!({"pin":2,"pull":false,"toggle":true}),
            json!({"pin":2,"pull":false,"toggle":true,"closed":true}),
        ),
        (
            &["uno.D2 - s.C", "s.1 - uno.GND"],
            json!({"pin":2,"pull":false,"toggle":true,"closed":true,"reversed":true}),
            json!({"pin":2,"pull":false,"toggle":true,"reversed":true}),
        ),
        (
            &["uno.D2 - s.1", "s.C - uno.GND"],
            json!({"pin":2,"pull":false,"toggle":true,"closed":true,"reversed":true}),
            json!({"pin":2,"pull":false,"toggle":true,"reversed":true}),
        ),
    ] {
        let mut graph = circuit(&[("s", "Slide switch")], wires);
        assert_eq!(plan(&graph)["inputs"]["s"], off, "{wires:?}");
        graph["controls"] = json!({"s":{"on":true}});
        assert_eq!(plan(&graph)["inputs"]["s"], on, "{wires:?}");
    }
    let open = circuit(&[("s", "Slide switch")], &["uno.D2 - s.C"]);
    assert!(issue(&open).contains("s.1 or s.2"));
    // Moving between supply and ground never joins them, but a short on either side is reported.
    let short = circuit(&[("s", "Slide switch")], &["uno.5V - s.C", "s.1 - uno.D2", "s.2 - uno.GND"]);
    assert!(issue(&short).contains("when switches close"));
}

#[test]
fn level_parts_start_on_past_their_middle() {
    let pulled = |kind| {
        circuit(&[("s", kind), ("r", "Resistor")], &["uno.D2 - s.1", "s.2 - uno.GND", "r.1 - s.1", "r.2 - uno.5V"])
    };
    for (kind, low, high) in [("Photoresistor", 50, 51), ("Thermistor", 25, 26)] {
        let mut graph = pulled(kind);
        for (start, closed) in [(low, Value::Null), (high, json!(true))] {
            graph["controls"] = json!({"s":level(start)});
            assert_eq!(plan(&graph)["inputs"]["s"]["closed"], closed, "{kind} {start}");
        }
    }
    // A wiper near the grounded end reads low, whichever end that is.
    for (one, two, start, closed) in [
        ("5V", "GND", 80, json!(true)),
        ("5V", "GND", 20, Value::Null),
        ("GND", "5V", 80, Value::Null),
        ("GND", "5V", 20, json!(true)),
        ("GND", "5V", 50, Value::Null),
    ] {
        let mut graph = circuit(
            &[("p", "Potentiometer")],
            &["uno.D2 - p.W", &format!("uno.{one} - p.1"), &format!("uno.{two} - p.2")],
        );
        graph["controls"] = json!({"p":level(start)});
        assert_eq!(plan(&graph)["inputs"]["p"]["closed"], closed, "{one} {two} {start}");
    }
}

#[test]
fn sensors_drive_digital_pins_themselves() {
    let sensor = |kind| circuit(&[("s", kind)], &["uno.5V - s.VCC", "s.OUT - uno.D2", "s.GND - uno.GND"]);
    for (kind, momentary, high_when_on) in [
        ("Moisture sensor", false, false),
        ("Water sensor", false, true),
        ("Motion sensor", false, true),
        ("Obstacle sensor", false, false),
        ("Touch sensor", true, true),
    ] {
        let mut graph = sensor(kind);
        let contact = plan(&graph)["inputs"]["s"].clone();
        assert_eq!(contact["driven"], true);
        assert_eq!(contact["pull"], true);
        assert_eq!(contact["toggle"], !momentary, "{kind}");
        assert_eq!(contact["active_high"] == true, high_when_on, "{kind}");
        assert!(contact.get("closed").is_none());
        graph["controls"] = match handle(kind) {
            Some(Handle::Level { .. }) => json!({"s":level(90)}),
            _ => json!({"s":{"on":true}}),
        };
        assert_eq!(plan(&graph)["inputs"]["s"]["closed"], true, "{kind}");

        graph = sensor(kind);
        graph["wires"][0] = json!(["uno.GND", "s.VCC"]);
        graph["wires"][2] = json!(["uno.5V", "s.GND"]);
        assert_eq!(check(&graph)["ready"], false, "{kind} with reversed supply");
        graph = sensor(kind);
        graph["wires"].as_array_mut().unwrap().pop();
        assert!(issue(&graph).contains("s.GND"));
        graph = sensor(kind);
        graph["parts"]["r"] = json!("Resistor");
        graph["layout"]["r"] = json!([0, 0]);
        graph["wires"].as_array_mut().unwrap().extend([json!(["r.1", "s.OUT"]), json!(["r.2", "uno.5V"])]);
        assert!(issue(&graph).contains("should not use a pull resistor"), "{kind}");
    }
}

#[test]
fn rgb_led_uses_one_pin_and_resistor_per_color() {
    let mut graph = circuit(
        &[("led", "RGB LED"), ("r", "Resistor"), ("b", "Resistor")],
        &["uno.D9 - r.1", "r.2 - led.R", "uno.D11 - b.1", "b.2 - led.B", "led.K - uno.GND"],
    );
    assert_eq!(plan(&graph)["outputs"], json!({"led.R":9,"led.B":11}));
    graph["wires"][2] = json!(["uno.D9", "b.1"]);
    assert_eq!(check(&graph)["ready"], false, "two colors need two pins");
    let bare = circuit(&[("led", "RGB LED")], &["uno.D9 - led.R", "led.K - uno.GND"]);
    assert!(issue(&bare).contains("series resistor"));
    let dark = circuit(&[("led", "RGB LED")], &["led.K - uno.GND"]);
    assert!(issue(&dark).contains("led.R, led.G, or led.B"));
}

const SERVO: [&str; 3] = ["uno.5V - arm.VCC", "uno.D9 - arm.SIG", "arm.GND - uno.GND"];
const EYE: [&str; 4] = ["uno.5V - eye.VCC", "uno.D7 - eye.TRIG", "uno.D8 - eye.ECHO", "eye.GND - uno.GND"];

#[test]
fn servos_and_distance_sensors_get_their_own_pins() {
    let parts = [("arm", "Servo"), ("eye", "Distance sensor")];
    let mut graph = circuit(&parts, &[&SERVO[..], &EYE].concat());
    let devices = |graph: &Value| plan(graph)["devices"].clone();
    assert_eq!(devices(&graph), json!({"arm":{"SIG":9},"eye":{"TRIG":7,"ECHO":8,"start":50}}));
    assert_eq!((&plan(&graph)["inputs"], &plan(&graph)["outputs"]), (&json!({}), &json!({})));
    graph["controls"] = json!({"eye":{"level":{"start":30,"min":5,"max":200}}});
    assert_eq!(devices(&graph)["eye"]["start"], 30);
    graph["controls"]["eye"]["level"]["max"] = json!(401);
    let error = describe(graph.to_string().as_bytes()).unwrap_err().to_string();
    assert!(error.contains("within 2 to 400"), "{error}");
    graph["controls"] = json!({"arm":{"on":true}});
    assert!(describe(graph.to_string().as_bytes()).is_err(), "a servo follows its pulses");

    // A 5 V battery and a resistor in the signal are common.
    let mut own = circuit(
        &[("arm", "Servo"), ("bat", "Battery"), ("r", "Resistor")],
        &["bat.+ - arm.VCC", "bat.- - uno.GND", "uno.D9 - r.1", "r.2 - arm.SIG", "arm.GND - uno.GND"],
    );
    assert_eq!(devices(&own), json!({"arm":{"SIG":9}}));
    own["wires"][0] = json!(["uno.3V3", "arm.VCC"]);
    own["wires"].as_array_mut().unwrap().push(json!(["bat.+", "r.2"]));
    assert_eq!(check(&own)["ready"], false);
}

#[test]
fn wrong_wires_of_servos_and_distance_sensors_are_explained() {
    let servo = |wires: [&str; 3]| issue(&circuit(&[("arm", "Servo")], &wires));
    let weak = servo(["uno.3V3 - arm.VCC", SERVO[1], SERVO[2]]);
    assert!(weak.contains("Connect arm.VCC to 5V"), "{weak}");
    let analog = servo([SERVO[0], "uno.A0 - arm.SIG", SERVO[2]]);
    assert!(analog.contains("Servo arm needs digital pins"), "{analog}");
    let high = servo([SERVO[0], SERVO[1], "arm.GND - uno.D4"]);
    assert!(high.contains("arm.GND is not connected to GND"), "{high}");

    let eye = |wires: [&str; 4]| issue(&circuit(&[("eye", "Distance sensor")], &wires));
    let shared = eye([EYE[0], EYE[1], "uno.D7 - eye.ECHO", EYE[3]]);
    assert!(shared.contains("shared by eye.TRIG and eye.ECHO"), "{shared}");
    let swapped = eye(["uno.GND - eye.VCC", EYE[1], EYE[2], "eye.GND - uno.5V"]);
    assert!(swapped.contains("eye.GND"), "{swapped}");
    let missing = issue(&circuit(&[("eye", "Distance sensor")], &EYE[..3]));
    assert!(missing.contains("eye.GND"), "{missing}");
    let behind = relay(&[("arm", "Servo")], &["uno.5V - k.COM", "k.NO - arm.VCC", SERVO[1], SERVO[2]]);
    assert!(issue(&behind).contains("switched side of a relay"));

    let mut esp = circuit(&[("arm", "Servo")], &["uno.3V3 - arm.VCC", "uno.GPIO4 - arm.SIG", "arm.GND - uno.GND"]);
    esp["parts"]["uno"] = json!(wiring_kind("esp32"));
    assert!(issue(&esp).contains("ESP32 simulator cannot time a servo"));
}

#[test]
fn a_distance_sensor_rests_low_in_the_analog_window() {
    let parts = [("arm", "Servo"), ("eye", "Distance sensor")];
    let trace = solve(&circuit(&parts, &[&SERVO[..], &EYE].concat()), &[]).unwrap();
    assert!(volts(&trace, "eye.ECHO").abs() < 1e-6 && (volts(&trace, "arm.VCC") - 5.).abs() < 1e-6);
}

const MATRIX: [&str; 5] =
    ["uno.D13 - a.CLK", "uno.D10 - a.CS", "uno.D11 - a.DIN", "a.GND - uno.GND", "uno.5V - a.VCC"];

#[test]
fn led_matrices_share_clock_and_data_but_not_cs() {
    let mut graph = circuit(&[("a", "LED matrix")], &MATRIX);
    assert_eq!(plan(&graph)["devices"], json!({"a":{"CLK":13,"CS":10,"DIN":11,"grid":"1x4"}}));
    for (written, grid) in [
        ("1x1", "1x1"),
        ("2×4 top snake", "2x4 snake top"),
        ("1x8 snake", "1x8"),
        (". 2> . / . 1 0", "2> . / 1 0"),
        ("130,0 0,8v", "130,0 0,8v"),
    ] {
        graph["properties"] = json!({"a":{"grid":written}});
        assert_eq!(plan(&graph)["devices"]["a"]["grid"], grid);
        assert_eq!(check(&graph)["graph"]["properties"]["a"]["grid"], grid);
    }
    for bad in [json!({"grid":"0x4"}), json!({"grid":"8x8"}), json!({"grid":4}), json!({"ohms":4})] {
        graph["properties"] = json!({"a":bad});
        assert!(describe(graph.to_string().as_bytes()).is_err(), "{bad}");
    }

    let both = |wires: [&str; 3]| {
        let supply = ["b.GND - uno.GND", "uno.5V - b.VCC"];
        circuit(&[("a", "LED matrix"), ("b", "LED matrix")], &[&MATRIX[..], &wires, &supply].concat())
    };
    // Wires can go from pin to pin or from part to part.
    for clock in ["uno.D13 - b.CLK", "a.CLK - b.CLK"] {
        let devices = plan(&both([clock, "uno.D9 - b.CS", "a.DIN - b.DIN"]))["devices"].clone();
        assert_eq!(devices["b"], json!({"CLK":13,"CS":9,"DIN":11,"grid":"1x4"}));
        assert_eq!(devices["a"]["CLK"], 13);
    }
    for (wires, shared) in [
        (["a.CLK - b.CLK", "a.CS - b.CS", "a.DIN - b.DIN"], "shared by a.CS and b.CS"),
        (["uno.D11 - b.CLK", "uno.D9 - b.CS", "uno.D13 - b.DIN"], "shared by a."),
        (["a.CLK - b.CLK", "a.CLK - b.CS", "a.DIN - b.DIN"], "shared by"),
    ] {
        let issue = issue(&both(wires));
        assert!(issue.contains(shared), "{issue}");
    }
    // One resistor in a shared line, and one that keeps a display quiet until the sketch drives CS.
    let apart = ["uno.D9 - b.CS", "a.DIN - b.DIN", "b.GND - uno.GND", "uno.5V - b.VCC"];
    let pull = ["r.1 - uno.D13", "r.2 - a.CLK", "a.CLK - b.CLK", "s.1 - a.CS", "s.2 - uno.5V"];
    let parts = [("a", "LED matrix"), ("b", "LED matrix"), ("r", "Resistor"), ("s", "Resistor")];
    let graph = circuit(&parts, &[&MATRIX[1..], &apart, &pull].concat());
    let devices = plan(&graph)["devices"].clone();
    assert_eq!([&devices["a"]["CLK"], &devices["b"]["CLK"], &devices["a"]["CS"]], [13, 13, 10]);
    // Both at once in one line.
    let parts = [("a", "LED matrix"), ("r", "Resistor"), ("s", "Resistor")];
    for pull in [["r.1 - uno.D10", "r.2 - a.CS"], ["s.1 - uno.D10", "s.2 - a.CS"]] {
        let other =
            if pull[0].starts_with('r') { ["s.1 - a.CS", "s.2 - uno.5V"] } else { ["r.1 - a.CS", "r.2 - uno.5V"] };
        let graph = circuit(&parts, &[&[MATRIX[0]], &MATRIX[2..], &pull, &other].concat());
        assert_eq!(plan(&graph)["devices"]["a"]["CS"], 10);
    }
    // The resistor of an LED on the same pin is not one in the signal.
    let led = [("a", "LED matrix"), ("r", "Resistor"), ("l", "LED")];
    let led = issue(&circuit(&led, &[&MATRIX[..], &["uno.D13 - r.1", "r.2 - l.A", "l.K - uno.GND"]].concat()));
    assert!(led.contains("D13 is shared by a.CLK and l"), "{led}");
}

#[test]
fn led_matrices_need_five_volts_and_an_avr_board() {
    let with = |change: &str, wire: &str| {
        let wires: Vec<_> = MATRIX.iter().map(|w| if w.contains(change) { wire } else { *w }).collect();
        issue(&circuit(&[("a", "LED matrix")], &wires))
    };
    let weak = with("VCC", "uno.3V3 - a.VCC");
    assert!(weak.contains("Connect a.VCC to 5V"), "{weak}");
    let analog = with("CS", "uno.A0 - a.CS");
    assert!(analog.contains("LED matrix a needs digital pins"), "{analog}");
    let missing = issue(&circuit(&[("a", "LED matrix")], &MATRIX[..4]));
    assert!(missing.contains("a.VCC"), "{missing}");

    let mut low = circuit(&[("a", "LED matrix")], &MATRIX);
    low["parts"]["uno"] = json!(wiring_kind("pro328-8"));
    low["wires"][4] = json!(["uno.3V3", "a.VCC"]);
    let low = issue(&low);
    assert!(low.contains("needs 5 V"), "{low}");
    let pins = ["uno.GPIO18 - a.CLK", "uno.GPIO5 - a.CS", "uno.GPIO23 - a.DIN", MATRIX[3]];
    let supply = ["b.+ - a.VCC", "b.- - uno.GND"];
    let mut esp = circuit(&[("a", "LED matrix"), ("b", "Battery")], &[&pins[..], &supply].concat());
    esp["parts"]["uno"] = json!(wiring_kind("esp32"));
    let esp = issue(&esp);
    assert!(esp.contains("ESP32 simulator cannot time an LED matrix"), "{esp}");
}

const OLED_WIRES: [&str; 4] = ["uno.A4 - a.SDA", "uno.A5 - a.SCL", "a.GND - uno.GND", "uno.5V - a.VCC"];

/// The display on an Uno with one wire changed.
fn oled(change: &str, wire: &str) -> Value {
    let wires: Vec<_> = OLED_WIRES.iter().map(|w| if w.contains(change) { wire } else { *w }).collect();
    circuit(&[("a", OLED)], &wires)
}

#[test]
fn oled_displays_work_on_the_i2c_pins() {
    let devices = |graph: &Value| plan(graph)["devices"].clone();
    let mut graph = oled("none", "");
    assert_eq!(devices(&graph), json!({"a":{"SCL":19,"SDA":18,"oled":"0x3C"}}));
    assert!(plan(&graph)["adc"].is_null());
    graph["properties"] = json!({"a":{"address":"0x3d"}});
    assert_eq!(devices(&graph)["a"]["oled"], "0x3D");
    assert_eq!(check(&graph)["graph"]["properties"]["a"]["address"], "0x3D");
    for bad in [json!({"address":"0x78"}), json!({"address":60}), json!({"address":"60"}), json!({"grid":"1x1"})] {
        graph["properties"] = json!({"a":bad});
        assert!(describe(graph.to_string().as_bytes()).is_err(), "{bad}");
    }
    // The same pins by their other names, and the lower supply.
    assert_eq!(devices(&oled("SDA", "uno.D18 - a.SDA"))["a"]["SDA"], 18);
    assert_eq!(devices(&oled("VCC", "uno.3V3 - a.VCC"))["a"]["SDA"], 18);
    for (board, [data, clock], numbers) in [
        ("mega2560", ["D20", "D21"], [20, 21]),
        ("leonardo", ["D2", "D3"], [2, 3]),
        ("nano", ["A4", "A5"], [18, 19]),
        ("pro328-8", ["A4", "A5"], [18, 19]),
    ] {
        let rail = if board == "pro328-8" { "3V3" } else { "5V" };
        let wires = [format!("uno.{data} - a.SDA"), format!("uno.{clock} - a.SCL"), format!("uno.{rail} - a.VCC")];
        let mut graph = circuit(&[("a", OLED)], &[&wires[0], &wires[1], &wires[2], OLED_WIRES[2]]);
        graph["parts"]["uno"] = json!(wiring_kind(board));
        let found = devices(&graph);
        assert_eq!([&found["a"]["SDA"], &found["a"]["SCL"]], numbers, "{board}");
    }
}

#[test]
fn oled_displays_say_where_they_belong() {
    let place = "Connect a.SDA directly to A4 (I2C uses A4 for SDA and A5 for SCL).";
    for wrong in ["uno.D2 - a.SDA", "uno.A0 - a.SDA"] {
        let text = issue(&oled("SDA", wrong));
        assert!(text.contains(place), "{text}");
    }
    let swapped = circuit(&[("a", OLED)], &["uno.A5 - a.SDA", "uno.A4 - a.SCL", OLED_WIRES[2], OLED_WIRES[3]]);
    assert!(issue(&swapped).contains(place));
    for (pin, board) in [("A4", "uno"), ("D20", "mega2560"), ("A0", "mega2560"), ("A7", "nano")] {
        let wires = [&format!("uno.{pin} - r.1"), "r.2 - a.SDA", OLED_WIRES[1], OLED_WIRES[2], OLED_WIRES[3]];
        let mut graph = circuit(&[("a", OLED), ("r", "Resistor")], &wires);
        graph["parts"]["uno"] = json!(wiring_kind(board));
        let text = issue(&graph);
        let place = if board == "mega2560" { "Connect a.SDA directly to D20" } else { place };
        assert!(text.contains(place), "{board} {pin}: {text}");
    }
    let supply = issue(&oled("VCC", "uno.D7 - a.VCC"));
    assert!(supply.contains("a.VCC is not connected to a supply"), "{supply}");
    let mut esp =
        circuit(&[("a", OLED)], &["uno.GPIO21 - a.SDA", "uno.GPIO22 - a.SCL", "uno.3V3 - a.VCC", OLED_WIRES[2]]);
    esp["parts"]["uno"] = json!(wiring_kind("esp32"));
    let esp = issue(&esp);
    assert!(esp.contains("ESP32 simulator does not support I2C"), "{esp}");
}

#[test]
fn an_i2c_bus_has_room_for_more() {
    let with = |parts: &[(&str, &str)], wires: &[&str]| {
        circuit(&[&[("a", OLED)], parts].concat(), &[&OLED_WIRES, wires].concat())
    };
    let second = ["a.SDA - b.SDA", "a.SCL - b.SCL", "uno.GND - b.GND", "a.VCC - b.VCC"];
    let devices = plan(&with(&[("b", OLED)], &second))["devices"].clone();
    assert_eq!(devices["a"], devices["b"]);
    // Pull-ups as in many tutorials, to either supply.
    let pulls = [("r", "Resistor"), ("s", "Resistor")];
    let graph = with(&pulls, &["r.1 - a.SDA", "r.2 - uno.5V", "s.2 - a.SCL", "s.1 - uno.3V3"]);
    assert_eq!(plan(&graph)["devices"]["a"]["SCL"], 19);
    assert!(issue(&with(&pulls[..1], &["r.1 - a.SDA", "r.2 - uno.GND"])).contains("Unused resistor r"));
    // Another analog input works beside it, but not on the same pin.
    let knob = |pin: &str| with(&[("p", "Potentiometer")], &["p.1 - uno.5V", "p.2 - uno.GND", pin]);
    assert_eq!(plan(&knob("p.W - uno.A0"))["adc"]["mask"], 1);
    let shared = issue(&knob("p.W - uno.A4"));
    let apart = "A4 is shared by a.SDA and p · Connect p to another pin.";
    assert!(shared.contains(apart), "{shared}");
    let light = with(
        &[("p", "Photoresistor"), ("r", "Resistor")],
        &["p.1 - uno.5V", "p.2 - uno.A4", "r.1 - uno.A4", "r.2 - uno.GND"],
    );
    assert!(issue(&light).contains(apart), "{}", issue(&light));
    // Sharing A4 between an I2C display and an LED targets uno.A4 rather than its uno.D18 alias.
    let shared_led = with(&[("l", "LED"), ("r", "Resistor")], &["uno.A4 - r.1", "r.2 - l.A", "l.K - uno.GND"]);
    let shared_issues = issues(&check(&shared_led));
    assert_eq!(shared_issues[0].targets[0], "uno.A4", "{shared_issues:?}");
}

#[test]
fn lcd_displays_need_five_volts_and_their_own_address() {
    let wires = OLED_WIRES;
    let lcd = |change: &str, wire: &str| {
        let wires: Vec<_> = wires.iter().map(|w| if w.contains(change) { wire } else { *w }).collect();
        circuit(&[("a", LCD)], &wires)
    };
    let mut graph = lcd("none", "");
    assert_eq!(plan(&graph)["devices"], json!({"a":{"SCL":19,"SDA":18,"lcd":"0x27"}}));
    for (address, fine) in [("0x20", true), ("0x3f", true), ("0x28", false), ("0x37", false), ("0x4E", false)] {
        graph["properties"] = json!({"a":{"address":address}});
        assert_eq!(describe(graph.to_string().as_bytes()).is_ok(), fine, "{address}");
    }
    let place = issue(&lcd("SDA", "uno.D2 - a.SDA"));
    assert!(place.contains("Connect a.SDA directly to A4"), "{place}");
    let supply = issue(&lcd("VCC", "uno.3V3 - a.VCC"));
    assert!(supply.contains("Connect a.VCC to 5V"), "{supply}");
    let mut low = lcd("VCC", "uno.3V3 - a.VCC");
    low["parts"]["uno"] = json!(wiring_kind("pro328-8"));
    assert!(issue(&low).contains("LCD display a needs 5 V"));
    let mut esp =
        circuit(&[("a", LCD)], &["uno.GPIO21 - a.SDA", "uno.GPIO22 - a.SCL", "uno.3V3 - a.VCC", OLED_WIRES[2]]);
    esp["parts"]["uno"] = json!(wiring_kind("esp32"));
    let esp = issue(&esp);
    assert!(esp.contains("Choose an AVR board to simulate it"), "{esp}");

    let second = ["a.SDA - b.SDA", "a.SCL - b.SCL", "uno.GND - b.GND", "a.VCC - b.VCC"];
    let mut both = circuit(&[("a", OLED), ("b", LCD)], &[&OLED_WIRES, &second[..]].concat());
    assert_eq!(plan(&both)["devices"]["b"], json!({"SCL":19,"SDA":18,"lcd":"0x27"}));
    both["properties"] = json!({"b":{"address":"0x3C"}});
    let same = issue(&both);
    assert!(same.contains("a and b share I2C address 0x3C"), "{same}");
}

const RELAY: [&str; 3] = ["uno.5V - k.VCC", "uno.D7 - k.IN", "k.GND - uno.GND"];

fn relay(parts: &[(&str, &str)], wires: &[&str]) -> Value {
    circuit(&[&[("k", "Relay")], parts].concat(), &[&RELAY, wires].concat())
}

fn lit(graph: &Value, on: &[&str]) -> Vec<String> {
    let mut loads = load::Loads::new(&check(graph)).unwrap();
    loads.switch(&on.iter().map(|id| id.to_string()).collect()).unwrap().into_iter().collect()
}

#[test]
fn relay_switches_loads_with_their_own_supply() {
    let alone = plan(&relay(&[], &[]));
    assert_eq!(alone, json!({"inputs":{},"outputs":{"k":7}}));
    let unpowered = circuit(&[("k", "Relay")], &["uno.D7 - k.IN", "k.GND - uno.GND", "k.VCC - uno.D8"]);
    assert_eq!(check(&unpowered)["ready"], false);

    let motor = relay(
        &[("m", "DC motor"), ("bat", "Battery"), ("d", "Diode")],
        &["bat.+ - k.COM", "k.NO - m.+", "m.- - bat.-", "d.K - m.+", "d.A - m.-"],
    );
    assert_eq!(plan(&motor)["outputs"], json!({"k":7}), "loads are not pins");
    assert!(lit(&motor, &[]).is_empty());
    assert_eq!(lit(&motor, &["k"]), ["m"]);

    let lamps = relay(
        &[("on", "LED"), ("off", "LED"), ("r", "Resistor")],
        &["uno.5V - r.1", "r.2 - k.COM", "k.NO - on.A", "k.NC - off.A", "on.K - uno.GND", "off.K - uno.GND"],
    );
    assert_eq!(lit(&lamps, &[]), ["off"]);
    assert_eq!(lit(&lamps, &["k"]), ["on"]);
}

#[test]
fn relay_loads_are_checked_in_every_state() {
    let short = relay(&[], &["uno.5V - k.COM", "k.NO - uno.GND"]);
    let text = issue(&short);
    assert!(text.contains("Short circuit when k switches on"), "{text}");
    let short_z = circuit(
        &[("z1", "Relay")],
        &["uno.5V - z1.VCC", "uno.D7 - z1.IN", "z1.GND - uno.GND", "uno.5V - z1.COM", "z1.NO - uno.GND"],
    );
    let z_issues = issues(&check(&short_z));
    assert_eq!(z_issues[0].targets, ["uno.5V"]);
    assert!(!z_issues[0].title.contains("uno.5V"), "{z_issues:?}");
    let short = relay(&[], &["uno.5V - k.COM", "k.NC - uno.GND"]);
    assert!(issue(&short).contains("Short circuit with the relays off"));
    let bare = relay(&[("l", "LED")], &["uno.5V - k.COM", "k.NO - l.A", "l.K - uno.GND"]);
    assert!(issue(&bare).contains("Add a series resistor"));
    let pin = relay(&[("r", "Resistor")], &["uno.D3 - k.COM", "k.NO - r.1", "r.2 - uno.GND"]);
    assert!(issue(&pin).contains("D3 cannot share the switched side"));
    let button = relay(&[("s", "Switch")], &["uno.5V - k.COM", "k.NO - s.A", "s.B - uno.GND"]);
    assert!(issue(&button).contains("switched side of a relay"));
    let direct = circuit(&[("m", "DC motor")], &["uno.D3 - m.+", "m.- - uno.GND"]);
    assert!(issue(&direct).contains("cannot be powered by a digital pin"));
    let mut zener = circuit(&[("z", "Zener diode"), ("r", "Resistor")], &["uno.D3 - r.1", "r.2 - z.K"]);
    zener["wires"].as_array_mut().unwrap().push(json!(["z.A", "uno.GND"]));
    assert!(issue(&zener).contains("Zener"));
}

#[test]
fn a_fuse_behind_a_relay_stays_open() {
    let mut graph = relay(
        &[("f", "Fuse"), ("m", "DC motor")],
        &["uno.5V - k.COM", "k.NO - f.1", "f.2 - m.+", "m.- - uno.GND"],
    );
    graph["properties"] = json!({"f":{"milliamps":100},"m":{"ohms":10}});
    let mut loads = load::Loads::new(&check(&graph)).unwrap();
    let on = BTreeSet::from(["k".to_owned()]);
    let blown = BTreeSet::from(["f".to_owned()]);
    assert!(loads.switch(&BTreeSet::new()).unwrap().is_empty());
    assert_eq!(loads.switch(&on).unwrap(), blown);
    assert_eq!(loads.switch(&BTreeSet::new()).unwrap(), blown);
    assert_eq!(loads.switch(&on).unwrap(), blown);
    // Nothing is switched without a wired contact.
    assert!(load::Loads::new(&check(&relay(&[], &[]))).is_none());
}

#[test]
fn analog_levels_follow_their_units_and_limits() {
    let mut graph = circuit(
        &[("t", "Thermistor"), ("r", "Resistor")],
        &["uno.5V - r.1", "r.2 - t.1", "t.2 - uno.GND", "t.1 - uno.A0"],
    );
    graph["properties"] = json!({"r":{"ohms":10000}});
    // A 10 kΩ B3950 thermistor is about 33.6 kΩ at 0 °C and 3.6 kΩ at 50 °C.
    for (celsius, expected) in [(0., 33_621.), (25., 10_000.), (50., 3_588.)] {
        let v = volts(&solve(&graph, &[("t", Setting::Level(celsius))]).unwrap(), "uno.A0");
        let ohms = v / ((5. - v) / 10_000.);
        assert!((ohms - expected).abs() < expected * 0.005, "{celsius} °C: {ohms}");
    }
    graph["controls"] = json!({"t":{"level":{"start":50,"min":10,"max":60}}});
    let saved = volts(&solve(&graph, &[]).unwrap(), "uno.A0");
    assert_eq!(saved, volts(&solve(&graph, &[("t", Setting::Level(50.))]).unwrap(), "uno.A0"));
    for outside in [9.9, 60.1, f64::NAN, f64::INFINITY] {
        let error = solve(&graph, &[("t", Setting::Level(outside))]).err().unwrap();
        assert!(error.contains("between 10 and 60"), "{error}");
    }
    assert!(solve(&graph, &[("t", Setting::Closed(true))]).is_err());
}

#[test]
fn analog_sensors_and_switches_reach_both_rails() {
    let sensor = |kind| circuit(&[("s", kind)], &["uno.5V - s.VCC", "s.OUT - uno.A0", "s.GND - uno.GND"]);
    for (kind, setting, expected) in [
        ("Moisture sensor", Setting::Level(0.), 5.),
        ("Moisture sensor", Setting::Level(30.), 3.5),
        ("Moisture sensor", Setting::Level(100.), 0.),
        ("Water sensor", Setting::Level(0.), 0.),
        ("Water sensor", Setting::Level(30.), 1.5),
        ("Motion sensor", Setting::Closed(false), 0.),
        ("Motion sensor", Setting::Closed(true), 5.),
        ("Touch sensor", Setting::Closed(true), 5.),
        ("Obstacle sensor", Setting::Closed(false), 5.),
        ("Obstacle sensor", Setting::Closed(true), 0.),
    ] {
        let v = volts(&solve(&sensor(kind), &[("s", setting)]).unwrap(), "uno.A0");
        assert!((v - expected).abs() < 1e-3, "{kind} {setting:?}: {v}");
    }
    let slide = circuit(&[("s", "Slide switch")], &["uno.5V - s.1", "s.C - uno.A0", "s.2 - uno.GND"]);
    for (on, expected) in [(false, 5.), (true, 0.)] {
        let v = volts(&solve(&slide, &[("s", Setting::Closed(on))]).unwrap(), "uno.A0");
        assert!((v - expected).abs() < 1e-6, "{on}: {v}");
    }
}

#[test]
fn analog_diodes_have_their_own_knees() {
    let mut graph = circuit(
        &[("z", "Zener diode"), ("r", "Resistor"), ("bat", "Battery")],
        &["bat.+ - r.1", "r.2 - z.K", "z.A - uno.GND", "bat.- - uno.GND"],
    );
    graph["properties"] = json!({"bat":{"millivolts":9000},"z":{"millivolts":3300},"r":{"ohms":1000}});
    let trace = solve(&graph, &[]).unwrap();
    assert!((volts(&trace, "z.K") - 3.35).abs() < 0.05, "{}", volts(&trace, "z.K"));
    graph["wires"][1] = json!(["r.2", "z.A"]);
    graph["wires"][2] = json!(["z.K", "uno.GND"]);
    assert!((volts(&solve(&graph, &[]).unwrap(), "z.A") - 0.78).abs() < 0.05);
    graph["parts"]["z"] = json!("Schottky diode");
    graph["properties"].as_object_mut().unwrap().remove("z");
    assert!((volts(&solve(&graph, &[]).unwrap(), "z.A") - 0.39).abs() < 0.05);

    let rgb =
        circuit(&[("led", "RGB LED"), ("r", "Resistor")], &["uno.5V - r.1", "r.2 - led.G", "led.K - uno.GND"]);
    let trace = solve(&rgb, &[]).unwrap();
    assert_eq!(trace.branches.iter().filter(|name| name.starts_with("led")).count(), 1);
    assert!(amps(&trace, "led.G") > 1e-4);
}

#[test]
fn analog_relay_follows_its_coil() {
    let graph = relay(&[("m", "DC motor"), ("bat", "Battery")], &["bat.+ - k.COM", "k.NO - m.+", "m.- - bat.-"]);
    use super::analog::Drive;
    for (drive, running) in [(Drive::Low, false), (Drive::Floating, false), (Drive::High, true)] {
        let trace = solve(&graph, &[("uno.D7", Setting::Drive(drive))]).unwrap();
        assert_eq!(amps(&trace, "m") > 0.1, running, "{drive:?}");
        assert_eq!(amps(&trace, "k") > 0.01, running, "{drive:?}");
        assert!(volts(&trace, "bat.-").abs() < 1e-6 && (volts(&trace, "bat.+") - 5.).abs() < 1e-6, "{drive:?}");
    }
    // A relay that cuts its own supply never settles.
    let buzz = circuit(&[("k", "Relay")], &["uno.5V - k.COM", "k.NC - k.IN", "uno.5V - k.VCC", "k.GND - uno.GND"]);
    assert!(solve(&buzz, &[]).err().unwrap().contains("did not settle"));
}

#[test]
fn analog_inputs_accept_the_new_sensors() {
    let mut graph = circuit(
        &[("s", "Moisture sensor"), ("t", "Thermistor"), ("r", "Resistor"), ("sw", "Slide switch")],
        &[
            "uno.5V - s.VCC",
            "s.OUT - uno.A0",
            "s.GND - uno.GND",
            "uno.5V - r.1",
            "r.2 - t.1",
            "t.2 - uno.GND",
            "t.1 - uno.A1",
            "uno.5V - sw.1",
            "sw.C - uno.A2",
            "sw.2 - uno.GND",
        ],
    );
    graph["properties"] = json!({"r":{"ohms":10000}});
    graph["controls"] = json!({"s":{"level":{"start":20,"min":10,"max":90}},"sw":{"on":true}});
    let adc = plan(&graph)["adc"].clone();
    assert_eq!(adc["controls"], json!({"s":"Moisture sensor","t":"Thermistor","sw":"Slide switch"}));
    let adc: analog::adc::Plan = serde_json::from_value(adc).unwrap();
    let mut feed = analog::adc::Feed::new(&graph, &adc).unwrap();
    let mut read = |positions: &[(&str, u16)]| {
        let positions = positions.iter().map(|(id, n)| (id.to_string(), *n)).collect();
        feed.block(&adc, &positions)
            .map(|bytes| [0, 2, 4].map(|at| u16::from_le_bytes([bytes[at], bytes[at + 1]])))
    };
    // The saved start applies until somebody moves the part.
    assert_eq!(read(&[]).unwrap(), [4000, 2500, 0]);
    // Tenths above the lowest level: 50 % and 25 °C.
    assert_eq!(read(&[("s", 500), ("t", 650), ("sw", 0)]).unwrap(), [2500, 2500, 5000]);
    assert!(read(&[("s", 950)]).unwrap_err().contains("between 10 and 90"));
    assert!(read(&[("sw", 500)]).is_err());
    let relay = circuit(&[("k", "Relay")], &["uno.A0 - k.IN", "uno.5V - k.VCC", "k.GND - uno.GND"]);
    assert!(issue(&relay).contains("Relay k is not supported in an ADC network"));
}
