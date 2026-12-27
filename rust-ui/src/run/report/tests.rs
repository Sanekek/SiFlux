use super::*;
use crate::tests::named;
use crate::{Project, assistant::hide::Hidden};
use embedded_lab::desktop::capture::Point;

const HZ: u64 = 1000;

fn channel(pin: &str, part: &str, signal: Signal) -> Channel {
    Channel { pin: pin.into(), part: part.into(), signal }
}

fn point(tick: u64, levels: u128, outputs: u128) -> Point {
    Point { tick, sample: Sample { ready: true, levels, outputs, adc_mv: None }, gap: false }
}

fn capture(channels: Vec<Channel>, points: Vec<Point>) -> Capture {
    Capture { channels, hz: HZ, points, ..Default::default() }
}

/// A finished run of a sketch, with what was captured.
fn ran(batch: Option<Capture>, uart: &str, result: Value) -> Report {
    let mut monitor = Monitor::default();
    monitor.simulated = true;
    if let Some(batch) = batch {
        monitor.signals.follow(&batch);
    }
    monitor.uart = (uart.len() as u64, uart.into());
    monitor.pretend_result(&Project::new("Blink"), named("uno"), result);
    monitor.report().unwrap()
}

#[test]
fn a_blinking_pin_is_described_by_its_rate() {
    let mut signals = Signals::default();
    let channels = || {
        vec![
            channel("D2", "SW1", Signal::Input(2)),
            channel("D8", "R1", Signal::Output(8)),
            channel("D9", "R2", Signal::Output(9)),
        ]
    };
    // D8 is high for 250 of 500 ms, over two batches. The sketch leaves D9 alone.
    let points = |ticks: std::ops::Range<u64>| {
        ticks.map(|n| point(n * 250, u128::from(n % 2) << 8 | 1 << 2, 1 << 8)).collect::<Vec<_>>()
    };
    signals.follow(&capture(channels(), points(0..5)));
    signals.follow(&capture(channels(), points(5..17)));
    let report = signals.report();
    assert_eq!(report[0], json!({"pin":"D2","part":"SW1","end":"high","changes":0,"high_percent":100.0}));
    assert_eq!(
        report[1],
        json!({"pin":"D8","part":"R1","end":"low","changes":16,"high_percent":50.0,"hertz":2.0})
    );
    assert_eq!(report[2], json!({"pin":"D9","part":"R2","end":"never an output"}));
    assert_eq!(signals.states(), Case::from([("uno.D8".into(), "low".into())]));
}

#[test]
fn time_without_points_is_no_time_at_a_level() {
    let mut signals = Signals::default();
    let mut late = point(9000, 0, 1);
    late.gap = true;
    let channels = vec![channel("D0", "R1", Signal::Output(0)), channel("A0", "P1", Signal::Analog(0))];
    let mut points = vec![point(0, 1, 1), point(100, 1, 1), late, point(9100, 0, 1)];
    for (point, millivolts) in points.iter_mut().zip([900, 4100, 300, 2500]) {
        point.sample.adc_mv = Some([millivolts; 16]);
    }
    signals.follow(&capture(channels, points));
    let report = signals.report();
    assert_eq!((&report[0]["high_percent"], &report[0]["changes"]), (&json!(50.0), &json!(1)));
    assert_eq!(report[1]["millivolts"], json!({"lowest":300,"highest":4100,"end":2500}));
}

#[test]
fn a_failed_build_reports_its_messages_and_hides_the_home_folder() {
    let home = std::env::home_dir().unwrap();
    let log = format!(
        "<sketch>/blink.ino:2:3: error: 'x' was not declared in this scope\nin {}/secret-place/file.h",
        home.display()
    );
    let report = ran(None, "", json!({"error":"Compilation failed","log":log}));
    assert_eq!(report.short, "The build failed with 1 error.");
    assert!(report.kind == Kind::Build && report.states.is_none());
    let message = &report.data["compiler"]["messages"][0];
    assert_eq!(message, "Untitled.ino:2:3: error: 'x' was not declared in this scope");
    let text = report.shared(&mut Hidden::default().cover(vec![], false)).to_string();
    assert!(!text.contains(&*home.to_string_lossy()) && text.contains("~/secret-place"), "{text}");
}

#[test]
fn long_texts_keep_their_start_and_end() {
    let long = format!("first µ{}last µ", "µ".repeat(TEXT));
    let short = excerpt(&long);
    assert!(short.len() < TEXT + 60 && short.starts_with("first µ") && short.ends_with("last µ"), "{short}");
    assert!(short.contains("bytes left out]"));
    let errors: String = (1..60).map(|n| format!("<sketch>/blink.ino:{n}:1: error: e{n}\n")).collect();
    let report = ran(None, "", json!({"error":"Compilation failed","log":errors}));
    assert_eq!(report.data["compiler"]["errors"], 59);
    assert_eq!(report.data["compiler"]["messages"].as_array().unwrap().len(), MESSAGES);
}

#[test]
fn a_simulation_reports_serial_and_what_it_leaves_out() {
    let batch = capture(
        vec![channel("D8", "R1", Signal::Output(8))],
        vec![point(0, 0, 1 << 8), point(3000, 1 << 8, 1 << 8), point(10_000, 1 << 8, 1 << 8)],
    );
    let report = ran(Some(batch), "ready\n", json!({"board":"uno","not_simulated":["The watchdog"]}));
    assert_eq!(report.short, "Simulated for 10.0 s.");
    assert_eq!(report.kind, Kind::Simulation);
    assert_eq!((&report.data["serial"], &report.data["seconds"]), (&json!("ready\n"), &json!(10.0)));
    assert_eq!(report.data["not_simulated"], json!(["The watchdog"]));
    assert_eq!(report.states.unwrap()["uno.D8"], "high");
    let failed = ran(None, "", json!({"error":"Floating input on D2.","stopped":true}));
    assert_eq!(failed.short, "The simulation ended with an error.");
    assert_eq!(failed.data["error"], "Floating input on D2.");
}

/// What an assistant gets of a sketch that printed this.
fn printed(uart: &str, open: bool) -> String {
    let mut hidden = Hidden::default();
    let mut cover = hidden.cover(vec![], open);
    cover.learn("const char* password = \"correcthorsebattery\"; const char* pass2 = \"sunny-Day42\";");
    let report = ran(None, uart, json!({"board":"uno"}));
    report.shared(&mut cover)["serial"].as_str().unwrap().to_owned()
}

#[test]
fn what_a_sketch_prints_names_no_folder_and_no_password() {
    let home = std::env::home_dir().unwrap();
    let place = home.join("Tools").join("blink.ino").display().to_string();
    assert!(printed(&format!("at {place}\n"), true).starts_with("at ~"));
    // Letters alone, and with something right behind it.
    assert_eq!(printed("pw correcthorsebattery\nsunny-Day4217\n", false), "pw ***1***\n***2***17\n");
    // The output can start and end in the middle of one.
    assert_eq!(printed("horsebattery\nok\nsunny-D", false), "…\nok\n…");
    assert_eq!(printed("ery\nok\nsun", false), "ery\nok\nsun");
    assert_eq!(printed("correcthorse", true), "correcthorse", "the user turned it off");
    // Nor can what is left out, wherever that starts.
    for before in TEXT / 3 - 20..TEXT / 3 + 5 {
        let long = format!("{}correcthorsebattery{}", "-".repeat(before), "=".repeat(TEXT));
        let shown = printed(&long, false);
        assert!(shown.len() < TEXT + 60 && !shown.contains("corr"), "{before}");
    }
}

#[test]
fn the_end_of_the_circuit_is_not_calculated_after_the_user_moved_something() {
    let mut monitor = Monitor::default();
    let channels = vec![channel("D8", "R1", Signal::Output(8))];
    monitor.signals.follow(&capture(channels, vec![point(0, 0, 1 << 8), point(3000, 1 << 8, 1 << 8)]));
    (monitor.simulated, monitor.touched) = (true, true);
    monitor.pretend_result(&Project::new("Blink"), named("uno"), json!({"board":"uno"}));
    let report = monitor.report().unwrap();
    assert!(report.states.is_none() && report.data["touched"].is_string());
}

#[test]
fn the_same_result_is_known_again() {
    let blink = |half: u64, serial: &str, graph: &Value| {
        let points = (0..10_000 / half).map(|n| point(n * half, u128::from(n % 2) << 8, 1 << 8)).collect();
        let batch = capture(vec![channel("D8", "R1", Signal::Output(8))], points);
        ran(Some(batch), serial, json!({"board":"uno"})).outcome(Some(graph))
    };
    let (graph, other) = (json!({"parts":{}}), json!({"parts":{"R1":"Resistor"}}));
    let first = blink(500, "on\noff\non\n", &graph);
    // It ran a little longer, and a line was cut.
    assert!(first.same(&blink(505, "on\noff\non\nof", &graph)));
    for changed in [
        blink(250, "on\noff\non\n", &graph),
        blink(500, "on\non\non\n", &graph),
        blink(500, "", &graph),
        blink(500, "on\noff\non\n", &other),
        ran(None, "on\noff\non\n", json!({"error":"Floating input on D2."})).outcome(Some(&graph)),
    ] {
        assert!(!first.same(&changed) && !changed.same(&first));
    }
}

#[test]
fn there_is_no_report_without_a_finished_build() {
    let mut monitor = Monitor::default();
    assert!(monitor.report().is_none());
    monitor.pretend_result(&Project::new("Blink"), named("uno"), json!({"board":"uno"}));
    assert_eq!(monitor.report().unwrap().short, "The build succeeded.");
    monitor.pretend_to_debug();
    assert!(monitor.report().is_none(), "it still runs");
}
