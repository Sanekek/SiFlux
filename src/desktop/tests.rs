mod boards;
mod esp8266;
#[cfg(target_os = "linux")]
mod esp_wiring;
mod inputs;
mod wiring;

use super::*;
use std::time::{Duration, Instant};

/// A mask with these pins.
fn bits(pins: impl IntoIterator<Item = u8>) -> u128 {
    pins.into_iter().fold(0, |mask, pin| mask | 1 << pin)
}

/// Runs a sketch and works its contacts like a person. Each step holds the closed contacts and the
/// levels of the `watched` pins that must follow. The sketch drives those in `driven` and only reads
/// the others. Returns the result, and the serial text once it has all of `text`. The run lasts long
/// enough for mistakes that only count after a while, such as a floating input.
fn play(request: &Value, watched: u128, driven: u128, steps: &[(u128, u128)], text: &str) -> (Value, String) {
    let op = Operation::default();
    op.panel(steps.first().map_or(0, |step| step.0) << 2);
    std::thread::scope(|scope| {
        let run = scope.spawn(|| op.run(request.to_string().as_bytes()));
        let end = Instant::now() + Duration::from_secs(180);
        let wait = |what: &str, done: &mut dyn FnMut() -> bool| {
            while !done() && !run.is_finished() {
                if Instant::now() > end {
                    op.cancel();
                    panic!("{what} never came");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        for &(closed, high) in steps {
            wait(&format!("{high:x} for contacts {closed:x}"), &mut || {
                let sample = op.panel(closed << 2);
                sample.ready && sample.outputs & watched == driven && sample.levels & watched == high
            });
        }
        let mut serial = String::new();
        wait(text, &mut || {
            serial = op.uart(0).map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
            serial.contains(text)
        });
        wait("a fifth of a simulated second", &mut || {
            let capture = op.0.capture.lock().unwrap();
            let exact = !capture.host && !capture.channels.is_empty();
            !exact || capture.points.last().is_some_and(|point| point.tick >= capture.hz / 5)
        });
        assert!(!run.is_finished(), "the run ended early: {}", run.join().unwrap());
        op.panel(1);
        let result = run.join().unwrap();
        assert!(result["error"].is_null(), "{result}");
        (result, serial)
    })
}

/// Why a run stops by itself.
fn failure(request: &Value) -> String {
    let result = Operation::default().run(request.to_string().as_bytes());
    assert!(result["error"].is_string() && result["stopped"] == true, "{result}");
    result.to_string()
}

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

/// A message of the compiler quotes the line with the mistake, also from a file that is no source.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "simulator avr: file limit"]
fn a_build_cannot_read_other_files() {
    let private = std::env::temp_dir().join(crate::live::new_id("private").unwrap());
    std::fs::write(&private, "hunter2-private\n").unwrap();
    let source = format!("#include \"{}\"\nvoid setup() {{}}\nvoid loop() {{}}\n", private.display());
    let sketch = json!({"source":source,"tabs":{},"simulate":false});
    let result = Operation::default().run(sketch.to_string().as_bytes());
    std::fs::remove_file(&private).unwrap();
    let log = result["log"].as_str().unwrap();
    assert_eq!(!log.contains("hunter2"), crate::platform::limits_files(), "{log}");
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
        let result = Operation::default().run(args.to_string().as_bytes());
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
    let supply = (0..6).map(|i| (500 + i * 800) * 1024 / 5000);
    // The last conversion compares with the internal 1.1 V instead.
    let expected: String = supply.chain([500 * 1024 / 1100]).map(|n| format!("{n}\r\n")).collect();
    let args = json!({"source":source,"tabs":{},"simulate":true,"circuit":graph});
    assert_eq!(play(&args, 0, 0, &[], &expected).1, expected);
    let digital: Value = serde_json::from_slice(include_bytes!("../../fixtures/multi.json")).unwrap();
    let args =
        json!({"source":include_str!("../../fixtures/multi.ino"),"tabs":{},"simulate":true,"circuit":digital});
    let (rgb, open) = (bits([13, 12, 5]), bits([2, 3, 8]));
    let steps = [(0, open), (bits([3]), bits([2, 8, 12])), (0, open)];
    let text = "RGB 000\r\nRGB 010\r\nRGB 000\r\n";
    assert_eq!(play(&args, rgb | open, rgb, &steps, text).1, text);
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
        let built = op.take_built().expect("the build is known while the sketch runs");
        assert!(built["compiler_output"].as_str().is_some_and(|log| log.contains("Global variables use ")));
        assert!(op.take_built().is_none());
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
    for profile in crate::boards::fixed().skip(1) {
        let board = profile.id;
        let mut data = json!({"board":board,"source":"","tabs":{},"simulate":false});
        assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_ok());
        data["circuit"] = json!({});
        assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
        data["circuit"] = Value::Null;
        data["simulate"] = json!(true);
        let checked = validate(&serde_json::to_vec(&data).unwrap());
        if profile.family() == Family::Esp8266 {
            assert_eq!(checked.unwrap_err().to_string(), "SiFlux has no simulator for this board. Use Build.");
            continue;
        }
        if check_pin(board).is_some() {
            assert!(checked.is_ok(), "{board}");
        } else {
            assert!(
                checked.unwrap_err().to_string().contains("GPIO13, which is not pin 13 of this board"),
                "{board}"
            );
            data["live"] = json!(true);
            assert!(validate(&serde_json::to_vec(&data).unwrap()).is_ok(), "{board}");
            data["live"] = json!(false);
        }
    }
    for board in ["nano:cpu=atmega168", "--help", "arduino:avr", "arduino:avr:uno --help", "a:../b:uno", ""] {
        let data = json!({"board":board,"source":"","tabs":{},"simulate":false});
        assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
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

/// The settings must reach the compiler, the layout and the bootloader. The build checks the last two.
#[test]
#[ignore = "simulator esp32: board settings"]
fn compile_esp32_settings() {
    for (board, layout, wanted) in [
        (
            "esp32s3:PSRAM=opi,FlashSize=16M,PartitionScheme=app3M_fat9M_16MB,CDCOnBoot=cdc",
            "app3M_fat9M_16MB",
            "defined(BOARD_HAS_PSRAM) && ARDUINO_USB_CDC_ON_BOOT",
        ),
        (
            "esp32s3:PSRAM=opi,FlashSize=32M,FlashMode=opi,PartitionScheme=app13M_data7M_32MB",
            "default_32MB",
            "defined(BOARD_HAS_PSRAM) && !ARDUINO_USB_CDC_ON_BOOT",
        ),
        (
            "esp32s3:PSRAM=enabled,FlashSize=8M,PartitionScheme=default_8MB",
            "default_8MB",
            "defined(BOARD_HAS_PSRAM)",
        ),
        ("esp32:PSRAM=enabled,PartitionScheme=no_ota", "no_ota", "defined(BOARD_HAS_PSRAM)"),
        ("esp32s2:PSRAM=enabled,FlashMode=dio,CDCOnBoot=cdc", "default", "ARDUINO_USB_CDC_ON_BOOT"),
        ("esp32c3:FlashSize=16M,FlashMode=dio,PartitionScheme=fatflash", "ffat", "!defined(BOARD_HAS_PSRAM)"),
        ("esp32c6:PartitionScheme=min_spiffs,CDCOnBoot=cdc", "min_spiffs", "ARDUINO_USB_CDC_ON_BOOT"),
        ("esp32cam:PartitionScheme=noota_3g", "noota_3g", "defined(BOARD_HAS_PSRAM)"),
        ("lolin32:PartitionScheme=no_ota", "no_ota", "!defined(BOARD_HAS_PSRAM)"),
    ] {
        let source = format!(
            "#include <Arduino.h>\n#if !defined(ARDUINO_PARTITION_{layout}) || !({wanted})\n#error Wrong settings\n#endif\nvoid setup() {{ Serial.begin(115200); }}\nvoid loop() {{ Serial.println(ESP.getPsramSize()); delay(500); }}\n"
        );
        let data = json!({"board":board,"source":source,"tabs":{},"simulate":false});
        let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
        assert_eq!(result["board"], format!("esp32:esp32:{board}"));
        assert_eq!(result["firmware"]["board"], result["board"], "{board}: {}", result["firmware_error"]);
        eprintln!("{board} {} {}", result["run"], result["flash_bytes"]);
    }
}

/// Serial, the USB of the chip and the pins have to be those of the board.
#[test]
#[ignore = "simulator esp32: small boards"]
fn compile_small_esp32_boards() {
    const USB: &str = "ARDUINO_USB_MODE && ARDUINO_USB_CDC_ON_BOOT";
    for (board, arduino, layout, more) in [
        ("c3-supermini", "MAKERGO_C3_SUPERMINI", "default", "LED_BUILTIN == 8"),
        ("c6-supermini:FlashMode=dio", "MAKERGO_C6_SUPERMINI", "default", "D13 == 15"),
        ("xiao-c3:PartitionScheme=huge_app", "XIAO_ESP32C3", "huge_app", "D10 == 10"),
        ("xiao-c6", "XIAO_ESP32C6", "default", "D10 == 18"),
        ("xiao-s3:PSRAM=opi", "XIAO_ESP32S3", "default_8MB", "D10 == 9"),
        ("nano-esp32", "NANO_ESP32", "app3M_fat9M_fact512k_16MB", "LED_BUILTIN == 13"),
    ] {
        let psram = if matches!(board, "xiao-s3:PSRAM=opi" | "nano-esp32") { "defined" } else { "!defined" };
        let source = format!(
            "#include <Arduino.h>\n#if !defined(ARDUINO_{arduino}) || !defined(ARDUINO_PARTITION_{layout}) || !({USB}) || !{psram}(BOARD_HAS_PSRAM)\n#error Wrong board\n#endif\nstatic_assert({more}, \"pins\");\nvoid setup() {{ Serial.begin(115200); }}\nvoid loop() {{ Serial.println(ESP.getPsramSize()); delay(500); }}\n"
        );
        let data = json!({"board":board,"source":source,"tabs":{},"simulate":false});
        let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
        let expected = board.parse::<Board>().unwrap().fqbn();
        assert_eq!(result["board"], expected);
        assert_eq!(result["firmware"]["board"], expected, "{board}: {}", result["firmware_error"]);
        eprintln!("{board} {} {}", result["run"], result["flash_bytes"]);
    }
}

#[test]
fn a_simulation_has_standard_settings() {
    const BIG: &str = "esp32s3:PSRAM=opi,FlashSize=16M,PartitionScheme=app3M_fat9M_16MB";
    for (simulate, expected) in [(true, "esp32s3:PartitionScheme=huge_app"), (false, BIG)] {
        let data = json!({"board":BIG,"source":"","tabs":{},"simulate":simulate});
        assert_eq!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).unwrap().board.to_string(), expected);
    }
    let data = json!({"board":"esp32s3:PSRAM=lots","source":"","tabs":{},"simulate":false});
    let error = Sketch::parse(&serde_json::to_vec(&data).unwrap()).err().unwrap().to_string();
    assert!(error.contains("does not know this board"), "{error}");
}

#[test]
fn recipe_inputs_are_rejected_before_tool_access() {
    let parse = |board: &str, name: &str| {
        let input = json!({"board":board,"source":"","tabs":{name:""},"simulate":false});
        Sketch::parse(&serde_json::to_vec(&input).unwrap())
    };
    for name in ["build_opt.h", "BUILD_OPT.h", "partitions.csv", "bootloader.bin"] {
        assert!(parse("esp32s3", name).is_err());
    }
    // Also with the Kelvin sign and a long s, which macOS takes for the usual letters.
    for name in ["blink.ino.globals.h", "Weather.ino.Globals.h", "blin\u{212a}.ino.global\u{17f}.h"] {
        let error = parse("nodemcu", name).err().unwrap().to_string();
        assert!(error.contains(name) && error.contains("Rename or remove it"), "{error}");
        assert!(parse("uno", name).is_ok() && parse("esp32", name).is_ok(), "{name}");
    }
    assert!(parse("nodemcu", "build_opt.h").is_err() && parse("uno", "build_opt.h").is_ok());
    assert!(parse("nodemcu", "src/a.ino.globals.h").is_ok() && parse("nodemcu", "globals.h").is_ok());
}

#[test]
fn reject_non_source_inputs_before_tool_access() {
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
