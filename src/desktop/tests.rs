#[cfg(target_os = "linux")]
mod esp_wiring;
mod inputs;
mod wiring;

use super::*;

#[test]
fn serial_messages_require_a_ready_running_receiver() {
    let op = Operation::default();
    assert_eq!(op.uart_status(), UartStatus::Unavailable);
    assert!(!op.send_uart(b"offline"));
    *op.0.uart_input.lock().unwrap() = UartInput::Ready;
    op.panel(2);
    assert!(!op.send_uart(b"paused"));
    op.panel(0);
    assert!(!op.send_uart(b""));
    assert!(!op.send_uart(&[1; 256]));
    assert_eq!(op.uart_status(), UartStatus::Ready);
    assert!(op.send_uart(&[2; 255]));
    assert_eq!(op.uart_status(), UartStatus::Sending);
    assert!(!op.send_uart(b"second"));
    *op.0.uart_input.lock().unwrap() = UartInput::Ready;
    op.cancel();
    assert!(!op.send_uart(b"cancelled"));
}

#[test]
fn a_slider_moves_even_while_the_simulator_reads_it() {
    let operation = Operation::default();
    let values = BTreeMap::from([("RV1".into(), 700)]);
    std::thread::scope(|scope| {
        let reading = operation.0.adc.lock().unwrap();
        let (moves, moving) = std::sync::mpsc::channel();
        let (operation, values) = (&operation, &values);
        scope.spawn(move || {
            moves.send(()).unwrap();
            operation.adc_controls(values);
        });
        moving.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(reading);
    });
    assert_eq!(*operation.0.adc.lock().unwrap(), values);
}

#[test]
#[ignore = "simulator avr: live ADC"]
fn live_adc_fixture() {
    use std::time::{Duration, Instant};
    let graph: Value = serde_json::from_slice(include_bytes!("../../fixtures/analog.json")).unwrap();
    let args =
        json!({"source":include_str!("../../fixtures/analog.ino"),"tabs":{},"simulate":true,"circuit":graph});
    let operation = Operation::default();
    std::thread::scope(|scope| {
        let task = scope.spawn(|| operation.run(args.to_string().as_bytes()));
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut previous = 0;
        let mut passed = 0;
        for (wiper, expected, high) in [(500, "512", false), (1000, "1023", true), (0, "0", false)] {
            operation.adc_controls(&BTreeMap::from([("RV1".into(), wiper)]));
            while Instant::now() < deadline && !task.is_finished() {
                let state = operation.panel(0);
                if let Some((count, tail)) = operation.uart(previous) {
                    previous = count;
                    if String::from_utf8_lossy(&tail).lines().rev().take(2).any(|v| v == expected)
                        && state.outputs & (1 << 7) != 0
                        && (state.levels & (1 << 7) != 0) == high
                    {
                        eprintln!("wiper {wiper} ADC {expected} GPIO D7 high {high}");
                        passed += 1;
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        operation.panel(1);
        let result = task.join().unwrap();
        assert!(result["error"].is_null(), "{result}");
        assert_eq!(
            passed,
            3,
            "{:?}",
            operation.uart(0).map(|(_, s)| String::from_utf8_lossy(&s).chars().rev().take(80).collect::<String>())
        );
    });
}

#[test]
#[ignore = "simulator avr: ADC conflicts"]
fn live_adc_fixture_rejects_conflicts() {
    let graph: Value = serde_json::from_slice(include_bytes!("../../fixtures/analog.json")).unwrap();
    for (code, expected) in [
        ("pinMode(A0,OUTPUT);", "high-impedance"),
        ("pinMode(A0,INPUT_PULLUP);", "high-impedance"),
        ("analogRead(A5);", "connected ADC"),
    ] {
        let source = format!("void setup() {{ {code} }} void loop() {{}}");
        let args = json!({"source":source,"tabs":{},"simulate":true,"circuit":graph});
        let op = Operation::default();
        let result = std::thread::scope(|scope| {
            let task = scope.spawn(|| op.run(args.to_string().as_bytes()));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !task.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if !task.is_finished() {
                op.cancel();
            }
            task.join().unwrap()
        });
        assert!(result["error"].as_str().is_some_and(|error| error.contains(expected)), "{result}");
        assert_eq!(result["stopped"], true);
    }
}

#[test]
#[ignore = "simulator avr: ADC channels and GPIO"]
fn live_adc_fixture_channels_and_gpio() {
    let mut graph = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[]});
    for i in 0..6 {
        let id = format!("b{i}");
        graph["parts"][&id] = json!("Battery");
        graph["properties"][&id] = json!({"millivolts":500+i*800});
        graph["layout"][&id] = json!([0, 0]);
        graph["wires"]
            .as_array_mut()
            .unwrap()
            .extend([json!([format!("{id}.+"), format!("uno.A{i}")]), json!([format!("{id}.-"), "uno.GND"])]);
    }
    let source = "void setup(){Serial.begin(9600);for(int i=0;i<6;i++)Serial.println(analogRead(A0+i));analogReference(INTERNAL);Serial.println(analogRead(A0));} void loop(){}";
    let args = json!({"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph});
    let result = Operation::default().run(args.to_string().as_bytes());
    let supply = (0..6).map(|i| (500 + i * 800) * 1024 / 5000);
    // The last conversion compares with the internal 1.1 V instead.
    let expected: String = supply.chain([500 * 1024 / 1100]).map(|n| format!("{n}\r\n")).collect();
    assert_eq!(result["probe"]["uart"], json!(expected.as_bytes()), "{result}");
    let digital: Value = serde_json::from_slice(include_bytes!("../../fixtures/multi.json")).unwrap();
    let args = json!({"source":include_str!("../../fixtures/multi.ino"),"tabs":{},"simulate":true,"probe":3,"circuit":digital});
    let result = Operation::default().run(args.to_string().as_bytes());
    assert_eq!(result["probe"]["uart"], json!(b"RGB 000\r\nRGB 010\r\nRGB 000\r\n"), "{result}");
}

/// The debugger tests of the engine use a small program without the Arduino core. This one checks
/// what a real build adds: tabs, libraries, delay() and the pins of a board.
#[test]
#[ignore = "simulator avr: debugger"]
fn a_real_sketch_stops_at_lines_of_every_file() {
    use debug::{Command, Position, Reason, Stop};
    let source = "#include <Chime.h>
#include \"step.hpp\"
int counter = 6;
void setup() {
  pinMode(13, OUTPUT);
}
void loop() {
  int half = counter / 2;
  digitalWrite(13, HIGH);
  counter = next(counter);
  delay(half);
  digitalWrite(13, LOW);
  counter += tune(half) + second(half);
}
";
    let step = "#include \"../../step.hpp\"\r\n// µ\r\nint next(int n) {\r\n  return n + two();\r\n}\r\n";
    let header = "#pragma once\nint next(int n);\ninline int two() {\n  volatile int n = 2;\n  return n;\n}\n";
    let second = "int second(int n) {\n  return n / 4;\n}\n";
    let library = json!({"dir":"Chime","files":{
        "Chime.h":"#pragma once\nint tune(int n);\n","Chime.cpp":"#include \"Chime.h\"\nint tune(int n) {\n  return n % 2;\n}\n"}});
    for board in ["uno", "mega2560", "leonardo"] {
        let args = json!({"board":board,"source":source,"tabs":{"step.hpp":header,"src/deep/step.cpp":step,"second part.ino":second},
            "libraries":[library],"simulate":true,"live":true,"debug":true});
        let op = Operation::default();
        let file = |name: &str, line: u32| -> Position { (name.into(), line) };
        op.debug(Command::Into);
        std::thread::scope(|scope| {
            let run = scope.spawn(|| op.run(args.to_string().as_bytes()));
            struct End<'a>(&'a Operation);
            impl Drop for End<'_> {
                fn drop(&mut self) {
                    self.0.cancel();
                }
            }
            let _end = End(&op);
            let mut seen = None;
            let mut stop = || -> Stop {
                let end = std::time::Instant::now() + std::time::Duration::from_secs(120);
                loop {
                    let state = op.debug_state().stop.clone();
                    if state != seen
                        && let Some(stop) = &state
                    {
                        seen.clone_from(&state);
                        return stop.clone();
                    }
                    assert!(
                        !run.is_finished() && std::time::Instant::now() < end,
                        "{board}: no stop after {seen:?}"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            };
            let at = |stop: &Stop| stop.frames.iter().find_map(|f| f.position.clone());
            assert_eq!(at(&stop()), Some(file("blink.ino", 5)));
            let next = [
                file("blink.ino", 8),
                file("src/deep/step.cpp", 4),
                file("step.hpp", 5),
                file("libraries/Chime/Chime.cpp", 3),
                file("second part.ino", 2),
            ];
            op.set_breakpoints(next.iter().cloned().collect());
            for position in &next {
                op.debug(Command::Continue);
                let stop = stop();
                assert_eq!((&stop.reason, at(&stop).as_ref()), (&Reason::Breakpoint, Some(position)), "{board}");
            }
            op.debug(Command::Continue);
            stop();
            for (line, high) in [(9, false), (10, true)] {
                op.debug(Command::Over);
                assert_eq!(at(&stop()), Some(file("blink.ino", line)), "{board}");
                let sample = op.panel(0);
                assert_eq!((sample.outputs >> 13 & 1, sample.levels >> 13 & 1), (1, high.into()), "{board}");
            }
            // delay() is code of Arduino, so a pause there shows the line that calls it.
            op.set_breakpoints(BTreeSet::from([file("blink.ino", 11)]));
            op.debug(Command::Continue);
            let waiting = stop();
            let half = waiting.frames[0].variables.iter().find(|v| v.name == "half").unwrap();
            assert_eq!(half.value.as_deref(), Some("4"), "{board}");
            let counter = op.debug_state().globals.iter().find(|v| v.name == "counter").unwrap().value.clone();
            assert_eq!(counter.as_deref(), Some("11"), "{board}");
            op.set_breakpoints(BTreeSet::new());
            op.debug(Command::Continue);
            std::thread::sleep(std::time::Duration::from_millis(300));
            op.debug(Command::Pause);
            let paused = stop();
            assert_eq!((&paused.reason, at(&paused).is_some()), (&Reason::Pause, true), "{board}");
            op.panel(1);
            let result = run.join().unwrap();
            assert!(result["error"].is_null(), "{board}: {result}");
            assert_eq!(result["debugger"], true);
            assert!(result["firmware"].is_null(), "a board never gets the build for the debugger");
        });
    }
}

/// Such a delay only compiles when the function is merged into its caller.
#[test]
#[ignore = "simulator avr: debugger build with an inline delay"]
fn a_debugger_build_can_delay_in_inline_functions() {
    let source = "#include <util/delay.h>
inline void pulse(int us) { digitalWrite(13, HIGH); _delay_us(us); }
void setup() { pinMode(13, OUTPUT); pulse(5); }
void loop() {}";
    let args = json!({"source":source,"tabs":{},"simulate":true,"live":true,"debug":true});
    let op = Operation::default();
    op.set_breakpoints([("blink.ino".to_owned(), 3)].into());
    let result = std::thread::scope(|scope| {
        let run = scope.spawn(|| op.run(args.to_string().as_bytes()));
        while !run.is_finished() && op.debug_state().stop.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(op.debug_state().stop.is_some());
        op.panel(1);
        run.join().unwrap()
    });
    assert!(result["error"].is_null() && result["log"].is_null(), "{result}");
    assert!(result["build_args"].to_string().contains("-finline"), "{result}");
}

#[test]
#[ignore = "simulator avr: debugger build that does not fit"]
fn a_debugger_build_that_does_not_fit_says_so() {
    let source = "const char data[32000] PROGMEM = {1};
void setup() { Serial.begin(9600); for (long i = 0; i < 32000; i++) Serial.print(pgm_read_byte(data + i)); }
void loop() {}";
    let args = json!({"source":source,"tabs":{},"simulate":true,"live":true,"debug":true});
    let result = Operation::default().run(args.to_string().as_bytes());
    let error = result["error"].as_str().unwrap();
    assert!(error.contains("does not fit this board. Remove the breakpoints"), "{result}");
}

#[test]
fn the_debugger_needs_a_live_simulation_of_an_avr_board() {
    let check = |board: &str, live: bool| {
        let args = json!({"board":board,"source":"","tabs":{},"simulate":true,"live":live,"debug":true});
        validate(args.to_string().as_bytes()).err().map(|e| e.to_string()).unwrap_or_default()
    };
    assert_eq!(check("uno", true), "");
    assert_eq!(check("mega2560", true), "");
    assert!(check("uno", false).contains("needs a live simulation"));
    assert!(check("esp32", true).contains("AVR boards"));
    let mut kit = json!({"source":"","tabs":{},"simulate":true,"live":true,"debug":true});
    kit["circuit"] = serde_json::from_slice(include_bytes!("../../fixtures/button.json")).unwrap();
    assert!(validate(kit.to_string().as_bytes()).unwrap_err().to_string().contains("button kit"));
}

#[test]
fn desktop_targets_enforce_simulation_capabilities() {
    for profile in &crate::boards::BOARDS[1..] {
        let board = profile.id;
        let mut data = json!({"board":board,"source":"","tabs":{},"simulate":false});
        assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_ok());
        data["circuit"] = json!({});
        assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
        data["circuit"] = Value::Null;
        data["simulate"] = json!(true);
        assert!(validate(&serde_json::to_vec(&data).unwrap()).is_ok(), "{board}");
        data["probe"] = json!(0);
        assert_eq!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_ok(), wiring_kind(board).is_some());
    }
    for board in ["nano:cpu=atmega168", "--help", "arduino:avr:uno", ""] {
        let data = json!({"board":board,"source":"","tabs":{},"simulate":false});
        assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
    }
}

#[test]
#[ignore = "simulator avr: ATmega328P at 16 MHz"]
fn check_atmega328p_sketches() {
    check_profiles("328P", &["nano", "nano-old", "pro", "mini", "diecimila"], 16_000_000);
}

#[test]
#[ignore = "simulator avr: ATmega328P at 8 MHz"]
fn check_atmega328p_8mhz() {
    check_profiles("328P", &["pro328-8", "lilypad", "fio"], 8_000_000);
}

#[test]
#[ignore = "simulator avr: ATmega168"]
fn check_atmega168() {
    check_profiles("168", &["nano168", "pro168", "mini168", "diecimila168"], 16_000_000);
    check_profiles("168", &["pro168-8", "lilypad168"], 8_000_000);
}

#[test]
#[ignore = "simulator avr: Mega"]
fn check_mega_sketches() {
    check_profiles("2560", &["mega2560"], 16_000_000);
    check_profiles("1280", &["mega1280"], 16_000_000);
}

#[test]
#[ignore = "simulator avr: ATmega32U4"]
fn check_atmega32u4() {
    check_profiles("32U4", &["leonardo", "micro"], 16_000_000);
}

fn check_profiles(cpu: &str, ids: &[&str], hz: u64) {
    let (pin, uart) = match cpu {
        "1280" | "2560" => ("B7", 0),
        "32U4" => ("C7", 1),
        _ => ("B5", 0),
    };
    let mut fixture = include_str!("../../fixtures/2hz.ino").replace("B5", pin);
    if cpu == "32U4" {
        fixture = fixture
            .replace("DDRB", "DDRC")
            .replace("PORTB", "PORTC")
            .replace("int main() {", "int main() {\n  Serial1.begin(9600);\n  Serial1.write('U');");
    }
    let source = format!(
        "#include <Arduino.h>\n#if !defined(__AVR_ATmega{cpu}__) || F_CPU != {hz}L || LED_BUILTIN != 13\n#error Wrong target\n#endif\n{}",
        fixture
    );
    for id in ids {
        let profile = crate::boards::BOARDS.iter().find(|b| b.id == *id).unwrap();
        let data = json!({"board":profile.id,"source":source,"tabs":{},"simulate":true});
        let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
        assert_eq!(result["board"], profile.fqbn);
        assert_eq!(result["measurement"]["verdict"], "pass", "{result}");
        let path = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap())
            .join("runs")
            .join(result["run"].as_str().unwrap())
            .join("manifest.json");
        let manifest: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mcu = format!("atmega{}", cpu.to_ascii_lowercase());
        assert_eq!(manifest["observation"]["direction"], format!("driver of {pin}"));
        assert_eq!(manifest["observation"]["level"], format!("level of {pin}"));
        assert_eq!(result["measurement"]["pin"], format!("D13/P{pin}"));
        assert_eq!(manifest["observation"]["uart"], format!("UART{uart}, bytes when sent"));
        if cpu == "32U4" {
            assert_eq!(result["measurement"]["uart_port"], "Serial1");
            assert_eq!(result["measurement"]["uart"], json!(b"U"));
        }
        assert!(result["measurement"]["not_simulated"].is_null(), "{result}");
        assert_eq!(manifest["mcu"], mcu);
        assert_eq!(manifest["flags"]["mcu"], mcu);
        assert_eq!(result["measurement"]["backend"], format!("SiFlux AVR {} ({mcu})", siflux_avr::VERSION));
        assert_eq!(result["measurement"]["clock_hz"], hz);
        assert_eq!(result["measurement"]["end_exclusive"], 4 * hz);
        assert_eq!(manifest["flags"]["F_CPU"], format!("{hz}L"));
        assert_eq!(manifest["observation"]["score_from_cycle"], hz / 2);
        assert_eq!(manifest["summary"]["measured"], result["measurement"]["measured"]);
        assert_eq!(manifest["board"], profile.fqbn);
        assert_eq!(manifest["build_args"], result["build_args"]);
    }
}

#[test]
#[ignore = "simulator avr: builds"]
fn compile_avr_targets() {
    for (board, macro_name, cpu, analog) in
        [("nano", "NANO", "328P", 8), ("mega2560", "MEGA2560", "2560", 16), ("leonardo", "LEONARDO", "32U4", 12)]
    {
        let source = format!(
            "#if !defined(ARDUINO_AVR_{macro_name}) || !defined(__AVR_ATmega{cpu}__) || NUM_ANALOG_INPUTS != {analog}\n#error Wrong target\n#endif\nvoid setup() {{ pinMode(LED_BUILTIN, OUTPUT); }}\nvoid loop() {{}}\n"
        );
        let data = json!({"board":board,"source":source,"tabs":{},"simulate":false});
        let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
        assert_eq!(result["board"], result["build_args"][6]);
        assert!(result["flash_bytes"].as_u64().unwrap() > 0);
        assert!(result.get("measurement").is_none());
    }
}

#[test]
#[ignore = "simulator avr: builds with a library"]
fn compile_with_project_library() {
    let source = "#include <Blinker.h>\nvoid setup() { blinker_begin(); }\nvoid loop() {}\n";
    let library = |body: &str| {
        json!([{"dir":"Blinker","files":{
            "library.properties":"name=Blinker\nversion=0.1.0\narchitectures=*\n",
            "src/Blinker.h":"#pragma once\nvoid blinker_begin();\n",
            "src/Blinker.cpp":format!("#include <Arduino.h>\n#include \"Blinker.h\"\nvoid blinker_begin() {{ {body} }}\n"),
            "examples/Basic/Basic.ino":"#error examples are never compiled\n"
        }}])
    };
    let build = |libraries: Value| {
        let data = json!({"board":"uno","source":source,"tabs":{},"libraries":libraries,"simulate":false});
        request(&Control::default(), &serde_json::to_vec(&data).unwrap())
    };
    let plain = build(library("pinMode(LED_BUILTIN, OUTPUT);")).unwrap();
    assert!(plain["flash_bytes"].as_u64().unwrap() > 0);
    assert!(plain["source_sha256"]["libraries/Blinker"].is_string());
    let edited = build(library("pinMode(LED_BUILTIN, OUTPUT); digitalWrite(LED_BUILTIN, HIGH);")).unwrap();
    assert_ne!(plain["flash_sha256"], edited["flash_sha256"], "library edits reach the firmware");
    assert_ne!(plain["source_sha256"]["libraries/Blinker"], edited["source_sha256"]["libraries/Blinker"]);
    assert!(build(json!([])).is_err(), "without the project library the header is not found");
}

#[test]
fn library_snapshots_are_validated_before_tool_access() {
    for libraries in [
        json!([{"dir":"../x","files":{"x.h":""}}]),
        json!([{"dir":"L","files":{"src/a:b.h":""}}]),
        json!([{"dir":"L","files":{"library.properties":"precompiled=true\n","src/a.h":""}}]),
        json!([{"dir":"L","files":{"src/a.png":""}}]),
        json!([{"dir":"L","files":{"x.h":""},"extra":1}]),
    ] {
        let data = json!({"board":"uno","source":"","tabs":{},"libraries":libraries,"simulate":false});
        assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err(), "{libraries}");
    }
    let ok = json!([{"dir":"L","files":{"src/a.h":"#pragma once\n"}}]);
    let data = json!({"board":"uno","source":"","tabs":{},"libraries":ok,"simulate":false});
    assert_eq!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).unwrap().libraries.len(), 1);
}

#[test]
#[ignore = "simulator avr: builds variants 1, 4, 7 and so on"]
fn compile_avr_variants_1() {
    compile_avr_variants(0);
}

#[test]
#[ignore = "simulator avr: builds variants 2, 5, 8 and so on"]
fn compile_avr_variants_2() {
    compile_avr_variants(1);
}

#[test]
#[ignore = "simulator avr: builds variants 3, 6, 9 and so on"]
fn compile_avr_variants_3() {
    compile_avr_variants(2);
}

/// Builds for every third variant. Together the tests build all of them, and they can run at once.
fn compile_avr_variants(first: usize) {
    let mut failures = Vec::new();
    let variants = [
        ("nano-old", "NANO", "328P", 16, 8),
        ("nano168", "NANO", "168", 16, 8),
        ("mega1280", "MEGA", "1280", 16, 16),
        ("micro", "MICRO", "32U4", 16, 12),
        ("pro", "PRO", "328P", 16, 8),
        ("pro328-8", "PRO", "328P", 8, 8),
        ("pro168", "PRO", "168", 16, 8),
        ("pro168-8", "PRO", "168", 8, 8),
        ("mini", "MINI", "328P", 16, 8),
        ("mini168", "MINI", "168", 16, 8),
        ("diecimila", "DUEMILANOVE", "328P", 16, 6),
        ("diecimila168", "DUEMILANOVE", "168", 16, 6),
        ("lilypad", "LILYPAD", "328P", 8, 6),
        ("lilypad168", "LILYPAD", "168", 8, 6),
        ("fio", "FIO", "328P", 8, 8),
    ];
    for (board, family, cpu, mhz, analog) in variants.into_iter().skip(first).step_by(3) {
        let source = format!(
            "#include <Arduino.h>\n#if !defined(ARDUINO_AVR_{family}) || !defined(__AVR_ATmega{cpu}__) || F_CPU != {mhz}000000L || NUM_ANALOG_INPUTS != {analog}\n#error Wrong target\n#endif\nvoid setup() {{ pinMode(LED_BUILTIN, OUTPUT); }}\nvoid loop() {{}}\n"
        );
        let data = json!({"board":board,"source":source,"tabs":{},"simulate":false});
        match request(&Control::default(), &serde_json::to_vec(&data).unwrap()) {
            Ok(result) => {
                assert_eq!(result["board"], result["build_args"][6]);
                assert!(result["flash_bytes"].as_u64().unwrap() > 0);
                assert!(result.get("measurement").is_none());
                eprintln!("{board} {} {}", result["run"], result["flash_bytes"]);
            }
            Err(error) => failures.push(format!("{board}: {error}")),
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "simulator esp32: build"]
fn compile_esp32() {
    let board = std::env::var("SIFLUX_TEST_ESP32").unwrap_or_else(|_| "esp32".into());
    let (family, chip) = match board.as_str() {
        "esp32" | "esp32cam" | "esp32doit-devkit-v1" => ("ESP32_DEV", "ESP32"),
        "esp32s2" => ("ESP32S2_DEV", "ESP32S2"),
        "esp32s3" => ("ESP32S3_DEV", "ESP32S3"),
        "esp32c3" => ("ESP32C3_DEV", "ESP32C3"),
        "esp32c6" => ("ESP32C6_DEV", "ESP32C6"),
        "nodemcu-32s" => ("NODEMCU_32S", "ESP32"),
        "lolin32" => ("LOLIN32", "ESP32"),
        _ => panic!("choose an ESP32 profile ID"),
    };
    let source = format!(
        "#include <Arduino.h>\n#include \"src/deep/twice.h\"\n#if !defined(ARDUINO_{family}) || !defined(CONFIG_IDF_TARGET_{chip}) || !defined(ARDUINO_ARCH_ESP32)\n#error Wrong target\n#endif\nvoid setup() {{}}\nvoid loop() {{ delay(twice(pause())); }}\n"
    );
    let tabs = json!({
        "src/deep/twice.h":"#pragma once\n#ifdef __cplusplus\nextern \"C\"\n#endif\nint twice(int n);\n",
        "src/deep/twice.c":"#include \"twice.h\"\nint twice(int n) { return 2 * n; }\n",
        "second part.ino":"int pause() { return 50; }\n",
    });
    let data = json!({"board":board,"source":source,"tabs":tabs,"simulate":false});
    let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(result["board"], format!("esp32:esp32:{board}"));
    assert_eq!(result["board"], result["build_args"][6]);
    assert!(result.get("measurement").is_none() && result.get("hex_sha256").is_none());
    eprintln!("{board} {} {}", result["run"], result["flash_bytes"]);
}

#[test]
fn esp32_rejects_recipe_inputs_before_tool_access() {
    for name in ["build_opt.h", "BUILD_OPT.h", "partitions.csv", "bootloader.bin"] {
        let input = json!({"board":"esp32s3","source":"","tabs":{name:""},"simulate":false});
        assert!(Sketch::parse(&serde_json::to_vec(&input).unwrap()).is_err());
    }
}

#[test]
fn reject_non_source_inputs_before_tool_access() {
    for (pin, simulate) in [(20, true), (70, true), (0, false)] {
        let data = json!({"source":"","tabs":{},"simulate":simulate,"probe":pin});
        assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
    }
    let unwired = br#"{"source":"","tabs":{},"simulate":true,"probe":2}"#;
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        assert!(request(&Control::default(), unwired).unwrap_err().to_string().contains("wired"));
    }
    let bad = [
        "../x.h",
        "bad\\path.cpp",
        "/etc/.h",
        "sketch.yaml",
        "platform.txt",
        ".cpp",
        "x.cc",
        "folder/x.h",
        "source/x.h",
        "src/../../x.h",
        "src/.git/x.h",
        "src/other.ino",
        "blink.ino",
        "Blink.INO",
        "x.h ",
    ];
    for name in bad {
        let data = json!({"source":"","tabs":{name:""},"simulate":true});
        assert!(Sketch::parse(data.to_string().as_bytes()).is_err(), "{name}");
    }
    let good = ["a.ino", "x.a.h", "x.hpp", "x.hh", "x.tpp", "x.ipp", "x.c", "x.S", "größe 2.h", "src/a/b.cpp"];
    let data = json!({"source":"","tabs":good.map(|name| (name, "")).into_iter().collect::<BTreeMap<_, _>>(),"simulate":true});
    assert_eq!(Sketch::parse(data.to_string().as_bytes()).unwrap().tabs.len(), good.len());
    let data = json!({"source":"","tabs":{"src/a.h":"", "src/A.h":""},"simulate":true});
    assert!(Sketch::parse(data.to_string().as_bytes()).is_err(), "one file on some systems");
    assert!(Sketch::parse(br#"{"source":"","tabs":{},"simulate":true,"args":[]}"#).is_err());
    let data = json!({"source":"a".repeat(300_000),"tabs":{},"simulate":false});
    assert!(Sketch::parse(data.to_string().as_bytes()).is_ok(), "large sketches are accepted");
    let tabs: BTreeMap<_, _> = (0..20).map(|n| (format!("tab{n}.h"), String::new())).collect();
    let data = json!({"source":"","tabs":tabs,"simulate":false});
    assert!(Sketch::parse(data.to_string().as_bytes()).is_ok(), "any number of tabs");
    let data = json!({"source":"a\0","tabs":{},"simulate":false});
    assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
}

#[test]
fn desktop_replay_preserves_first_failure() {
    let pulse = replay(true).unwrap();
    assert_eq!(pulse["verdict"], "fail");
    assert_eq!(pulse["first_violation_cycle"], 32_149_940);
    assert_eq!(pulse["measured"]["period_cycles"], 16_000_006);
    assert_eq!(pulse["uart"], json!(b"PASS 2 Hz\r\n"));
    assert_eq!(replay(false).unwrap()["verdict"], "pass");
}
