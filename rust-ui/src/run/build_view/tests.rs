use super::*;

#[test]
fn parses_esp32_memory_deltas_and_diagnostics() {
    let log = "\
<sketch>/blink.ino:9:3: warning: unused variable 'x' [-Wunused-variable]
<sketch>/sensor.cpp:42:9: error: 'foo' was not declared in this scope
Sketch uses 269424 bytes (20%) of program storage space. Maximum is 1310720 bytes.
Global variables use 20288 bytes (6%) of dynamic memory, leaving 307392 bytes for local variables. Maximum is 327680 bytes.";
    let val = json!({
        "board": "esp32:esp32:esp32",
        "core": "esp32:esp32@3.3.12",
        "compile_ms": 1824,
        "flash_bytes": 269424,
        "compiler_output": log,
    });
    let report =
        BuildReport::parse(&val, "Untitled.ino", Some("esp32:esp32:esp32"), Some(269012), Some(20320), "");
    assert!(!report.failed);
    assert_eq!(report.flash.unwrap().used, 269424);
    assert_eq!(report.flash.unwrap().pct, 20);
    assert_eq!(report.flash.unwrap().delta, Some(412));
    assert_eq!(report.ram.unwrap().used, 20288);
    assert_eq!(report.ram.unwrap().free, Some(307392));
    assert_eq!(report.ram.unwrap().delta, Some(-32));
    assert_eq!(report.diagnostics.len(), 2);
    assert_eq!(report.diagnostics[0].location, "Untitled.ino:9:3");
    assert_eq!(report.diagnostics[0].severity, Severity::Warning);
    assert_eq!(report.diagnostics[1].location, "sensor.cpp:42:9");
    assert_eq!(report.diagnostics[1].severity, Severity::Error);
    assert!(!report.manifest_json.contains("compiler_output"));
    let ai = report.ai_report();
    assert!(ai.contains("Board: esp32:esp32:esp32 (esp32:esp32@3.3.12)"), "{ai}");
    assert!(ai.contains("Flash: 269,424 / 1,310,720 bytes (20%"), "{ai}");
    assert!(ai.contains("Untitled.ino:9:3: warning: unused variable 'x'"), "{ai}");
    assert!(!ai.contains("<sketch>"), "{ai}");
}

#[test]
fn places_are_tabs_of_the_project() {
    let log = "<work>/libraries/Servo/src/Servo.cpp:3:1: error: one\n\
            <work>\\libraries\\Servo\\src\\a.h:4:2: warning: two \\ three\n<sketch>\\blink.ino:5:6: error: four\n\
            <sketch>/src/deep/../../pins.hpp:7:8: error: five\n<tools>/core/Arduino.h:9:9: note: C:\\x\n";
    let clean = rewrite_sketch_paths(log, "Lamp.ino");
    let places: Vec<_> = parse_diagnostics(&clean, "Lamp.ino")
        .into_iter()
        .map(|d| (d.file.unwrap(), d.line.unwrap(), d.column.unwrap(), d.message))
        .collect();
    let expected = [
        ("libraries/Servo/src/Servo.cpp", 3, 1, "one"),
        ("libraries/Servo/src/a.h", 4, 2, "two \\ three"),
        ("Lamp.ino", 5, 6, "four"),
        ("pins.hpp", 7, 8, "five"),
    ];
    assert_eq!(places, expected.map(|(file, line, column, text)| (file.into(), line, column, text.into())));
    assert!(clean.ends_with("C:\\x\n"));
}

#[test]
fn a_debugger_build_is_not_compared_with_normal_ones() {
    let build = |debugger: bool, used: u64| {
        json!({"board":"arduino:avr:uno","debugger":debugger,"compiler_output":format!(
            "Sketch uses {used} bytes (3%) of program storage space. Maximum is 32256 bytes.")})
    };
    let mut view = BuildView::default();
    let mut change = |value: &Value| {
        view.update(value, "Untitled.ino", "");
        let report = view.report.as_ref().unwrap();
        assert_eq!(report.ai_report().contains(DEBUGGER_BUILD), value["debugger"] == true);
        report.flash.unwrap().delta
    };
    assert_eq!(change(&build(false, 1000)), None);
    assert_eq!(change(&build(true, 1600)), None);
    assert_eq!(change(&build(false, 1010)), Some(10));
}

#[test]
fn a_running_simulation_stands_above_the_memory_of_its_build() {
    let built = json!({"board":"arduino:avr:uno","compile_ms":1700,"compiler_output":
        "Sketch uses 7096 bytes (21%) of program storage space. Maximum is 32256 bytes.\n\
             Global variables use 314 bytes (15%) of dynamic memory, leaving 1734 bytes for local variables. \
             Maximum is 2048 bytes."});
    let mut view = BuildView { started: Some(Instant::now()), ..BuildView::default() };
    (view.prev_board, view.prev_flash) = (Some("arduino:avr:uno".into()), Some(7000));
    let ctx = Context::default();
    setup(&ctx);
    let texts = |view: &mut BuildView, percent, stage: &str| {
        // The room in the panel at its first height.
        let room = Rect::from_min_size(Pos2::ZERO, vec2(838., 132.));
        let out = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let ui = &mut pane(ui, room, "output-body");
                let progress = (percent, stage.to_owned());
                let (jump, cancel) = (&mut None, &mut false);
                view.show(
                    ui,
                    true,
                    progress,
                    false,
                    false,
                    false,
                    false,
                    "Lamp.ino",
                    "Simulator",
                    None,
                    None,
                    |_| {},
                    jump,
                    cancel,
                );
            });
        });
        let texts = crate::tests::text_shapes(out).filter(|(_, at, clip)| clip.contains_rect(*at));
        texts.map(|(text, ..)| text).collect::<Vec<_>>().join("\n")
    };
    let text = texts(&mut view, 60, "Compiling libraries…");
    assert!(text.contains("Compiling libraries…") && !text.contains("Flash"), "{text}");
    view.built(&built, "Lamp.ino");
    let text = texts(&mut view, 100, "Simulation running");
    let expected = ["Simulation running", "Stop", "✔ Built in 1.7s", "Flash", "21%", "RAM", "15%"];
    assert!(expected.iter().all(|part| text.contains(part)), "{text}");
    assert!(view.started.is_some(), "the time goes on");
    // The end of the run still compares with the build before it.
    view.update(&built, "Lamp.ino", "");
    assert_eq!(view.report.unwrap().flash.unwrap().delta, Some(96));
}

#[test]
fn a_stopped_simulation_is_not_called_a_failed_build() {
    let report = |stopped: bool| {
        let value = json!({"error":"Floating input on D2.","log":"","stopped":stopped});
        BuildReport::parse(&value, "Untitled.ino", None, None, None, "").ai_report()
    };
    assert_eq!(report(true), "Status: Simulation stopped\nError: Floating input on D2.");
    assert_eq!(report(false), "Status: Build failed\nError: Floating input on D2.");
}

#[test]
fn a_cancelled_build_says_nothing_but_a_cancelled_simulation_was_built() {
    let outcome = |value: Value, cancelled| {
        BuildReport::parse(&value, "Untitled.ino", None, None, None, "").outcome(cancelled)
    };
    let stop = |stopped| json!({"error":"cancelled","log":"","stopped":stopped});
    assert_eq!(outcome(stop(false), true), None);
    assert_eq!(outcome(stop(true), true), Some(Build::Built("no warnings".into())));
    assert_eq!(outcome(stop(false), false), Some(Build::Failed("cancelled".into())));
    let long = outcome(json!({"error":"µ".repeat(5000)}), false);
    assert!(matches!(long, Some(Build::Failed(text)) if text.chars().count() == 200));
}
