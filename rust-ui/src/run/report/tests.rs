use super::*;
use crate::Project;
use crate::tests::named;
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
    assert!(!report.simulated && report.states.is_none());
    let message = &report.data["compiler"]["messages"][0];
    assert_eq!(message, "Untitled.ino:2:3: error: 'x' was not declared in this scope");
    let text = report.data.to_string();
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
    assert!(report.simulated);
    assert_eq!((&report.data["serial"], &report.data["seconds"]), (&json!("ready\n"), &json!(10.0)));
    assert_eq!(report.data["not_simulated"], json!(["The watchdog"]));
    assert_eq!(report.states.unwrap()["uno.D8"], "high");
    let failed = ran(None, "", json!({"error":"Floating input on D2.","stopped":true}));
    assert_eq!(failed.short, "The simulation ended with an error.");
    assert_eq!(failed.data["error"], "Floating input on D2.");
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
