//! Tool-free black-box tests of the same CLI used by live runs.
use embedded_lab::{END, Event, MAX_EVENTS, START, Trace, Verdict, score};
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

fn replay(bytes: &[u8], exit: i32) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_embedded-lab"))
        .arg("replay")
        .env_remove("M1A_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(exit), "{result:?}");
    assert!(result.stdout.len() <= 4096);
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn original_measurements_replay_without_tools() {
    for (bytes, status, count, violation) in [
        (
            &include_bytes!("../evidence/m1a/simavr/2hz/trace.json")[..],
            0,
            6,
            None,
        ),
        (
            &include_bytes!("../evidence/m1a/simavr/1hz/trace.json")[..],
            1,
            2,
            Some(32_183_295u64),
        ),
    ] {
        let report = replay(bytes, status);
        assert_eq!(report["interval_count"], count);
        assert_eq!(
            report["first_violation_cycle"],
            serde_json::json!(violation)
        );
        assert_eq!(report["backend"], "replay");
        assert_eq!(report["schema"], 1);
    }
}

fn reference(period: u64, high: u64) -> Trace {
    let mut events = vec![Event {
        cycle: 0,
        output: Some(true),
        high: false,
    }];
    // Exactly five complete intervals, including one rise at the boundary.
    for i in 0..=5 {
        let cycle = START + i * period;
        events.push(Event {
            cycle,
            output: Some(true),
            high: true,
        });
        events.push(Event {
            cycle: cycle + high,
            output: Some(true),
            high: false,
        });
    }
    Trace {
        events,
        end_exclusive: END,
        truncated: false,
    }
}

#[test]
fn exact_inclusive_limits_and_one_cycle_misses() {
    for period in [7_920_000, 8_000_000, 8_080_000] {
        for (pct, delta) in [(49, -1i64), (51, 1)] {
            let high = period * pct / 100;
            assert_eq!(score(&reference(period, high)).verdict, Verdict::Pass);
            let r = score(&reference(period, high.checked_add_signed(delta).unwrap()));
            assert_eq!(r.reason, "duty");
            assert_eq!(r.first_violation_cycle, Some(START + period));
        }
    }
    for period in [7_919_999, 8_080_001] {
        let r = score(&reference(period, period / 2));
        assert_eq!(r.reason, "period");
        assert_eq!(r.first_violation_cycle, Some(START + period));
    }
}

#[test]
fn lost_reversed_ambiguous_or_out_of_window_events_are_inconclusive() {
    let t = || reference(8_000_000, 4_000_000);
    let check = |trace: Trace| {
        assert_eq!(score(&trace).verdict, Verdict::Inconclusive);
        assert_eq!(
            replay(&serde_json::to_vec(&trace).unwrap(), 2)["reason"],
            "incomplete_trace"
        );
    };
    let mut a = t();
    a.events.remove(4);
    check(a);
    let mut a = t();
    a.events.swap(2, 3);
    check(a);
    for cycle in [START, END] {
        let mut a = t();
        a.events[2].cycle = cycle;
        check(a);
    }
    let mut a = t();
    a.events[0].output = None;
    check(a);
    let mut a = t();
    a.events.remove(0);
    check(a);
    let mut a = t();
    a.events.resize(MAX_EVENTS + 1, a.events[0]);
    assert_eq!(score(&a).verdict, Verdict::Inconclusive);
}

#[test]
fn static_output_and_high_input_are_distinct_failures() {
    let mut a = reference(8_000_000, 4_000_000);
    a.events.truncate(2);
    let r = score(&a);
    assert_eq!(
        (r.reason, r.first_violation_cycle),
        ("insufficient_intervals", Some(END))
    );
    a.events[1].output = Some(false);
    let r = score(&a);
    assert_eq!(
        (r.reason, r.first_violation_cycle),
        ("not_output", Some(START))
    );
    a.truncated = true;
    assert_eq!(score(&a).verdict, Verdict::Inconclusive);
}

#[test]
fn malformed_or_oversized_replay_is_an_execution_error() {
    for bytes in [
        b"{}".as_slice(),
        br#"{"events":[],"end_exclusive":64000000,"truncated":false,"schema":9}"#,
        &vec![b' '; 16_000_001],
    ] {
        assert_eq!(replay(bytes, 3)["verdict"], "execution_error");
    }
}

#[test]
fn malformed_json_shapes_are_bounded_execution_errors() {
    let mut nested = vec![b'['; 512];
    nested.extend(vec![b']'; 512]);
    for bytes in [
        br#"{"events":[],"events":[],"end_exclusive":64000000,"truncated":false}"#.as_slice(),
        br#"{"events":[],"end_exclusive":64000000,"truncated":false,"extra":1}"#,
        br#"{"events":[{"cycle":1.5,"output":true,"high":false}],"end_exclusive":64000000,"truncated":false}"#,
        br#"{"events":[{"cycle":-1,"output":true,"high":false}],"end_exclusive":64000000,"truncated":false}"#,
        br#"{"events":[{"cycle":1,"output":true,"high":false,"high":true}],"end_exclusive":64000000,"truncated":false}"#,
        b"\xff\xfe\x00",
        br#"{"events":[],"end_exclusive":64000000,"truncated":false} {}"#,
        &nested,
    ] {
        assert_eq!(replay(bytes, 3)["verdict"], "execution_error");
    }
}

#[test]
fn event_limit_is_inconclusive_and_crlf_is_accepted() {
    let oversized = Trace {
        events: vec![
            Event {
                cycle: 0,
                output: Some(true),
                high: false,
            };
            MAX_EVENTS + 1
        ],
        end_exclusive: END,
        truncated: false,
    };
    let report = replay(&serde_json::to_vec(&oversized).unwrap(), 2);
    assert_eq!(report["verdict"], "inconclusive");
    assert_eq!(report["reason"], "incomplete_trace");

    let mut pretty = serde_json::to_vec_pretty(&reference(8_000_000, 4_000_000)).unwrap();
    pretty.extend_from_slice(b"\r\n");
    assert_eq!(replay(&pretty, 0)["verdict"], "pass");
}

#[test]
fn direction_and_level_at_the_scoring_boundary() {
    let mut t = reference(8_000_000, 4_000_000);
    t.events[0].output = Some(false);
    assert_eq!(score(&t).verdict, Verdict::Pass);
    t.events[0].high = true;
    assert_eq!(score(&t).reason, "insufficient_intervals");
    t.events[1].cycle += 1;
    assert_eq!(score(&t).reason, "not_output");
}

#[test]
fn every_exported_firmware_case_replays() {
    for (id, status) in [("2hz", 0), ("1hz", 1), ("stuck-high", 1), ("pullup", 1)] {
        let dir = std::path::Path::new("evidence/m1b/linux-x86_64").join(id);
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        let report = replay(&std::fs::read(dir.join("trace.json")).unwrap(), status);
        for key in [
            "verdict",
            "reason",
            "expected",
            "interval_count",
            "measured",
            "first_violation_cycle",
            "observed_output",
        ] {
            assert_eq!(report[key], manifest["summary"][key], "{id} {key}");
        }
    }
}
