//! Shared SiFlux engine: scoring, simulation, wiring checks and board access.
// ESP32 simulation, ESP8266 uploads and sandboxing only work on Linux so far, which leaves their helpers unused elsewhere.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod boards;
mod circuit;
mod cli;
mod exercise;
pub mod language;
pub mod library;
mod live;
pub mod platform;
mod process;

mod design;
pub mod desktop;
mod scoring;
pub use scoring::*;
/// Every run manifest records which scorer judged it.
pub(crate) const SCORER: &[u8] = include_bytes!("scoring.rs");

pub use cli::cli;

use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn summary(report: &Report) -> Value {
    let measured = report
        .intervals
        .iter()
        .find(|i| Some(i.next_rise) == report.first_violation_cycle)
        .or_else(|| report.intervals.first());
    json!({
        "schema":1,"pin":"D13/PB5","clock_hz":CLOCK,
        "verdict":report.verdict,"reason":report.reason,
        "expected":{"output":true,"period_cycles":PERIOD,"high_percent":DUTY,"min_intervals":MIN_INTERVALS},
        "measured":measured,"interval_count":report.intervals.len(),
        "first_violation_cycle":report.first_violation_cycle,
        "observed_output":(report.reason == "not_output").then_some(false),
    })
}

#[cfg(test)]
mod button_replay {
    use super::*;

    fn capture() -> circuit::Capture {
        serde_json::from_str(include_str!("../tests/recorded/button-pass.json")).unwrap()
    }

    #[test]
    fn recorded_runs_keep_their_verdicts() {
        let schedule = circuit::example().schedule().unwrap();
        let (_, pass) = capture().evaluate(&schedule).unwrap();
        assert_eq!((&pass["verdict"], &pass["reason"]), (&json!("pass"), &json!("button_followed")));
        assert_eq!(pass["response_cycles"], json!([74, 68, 78, 68]));
        // The same circuit with firmware that never turns the LED on.
        let stuck: circuit::Capture =
            serde_json::from_str(include_str!("../tests/recorded/button-fail.json")).unwrap();
        let (_, fail) = stuck.evaluate(&schedule).unwrap();
        assert_eq!((&fail["verdict"], &fail["reason"]), (&json!("fail"), &json!("D13_response")));
        assert_eq!(fail["first_violation_cycle"], 8_016_000);
    }

    #[test]
    fn response_deadline_is_inclusive() {
        let schedule = circuit::example().schedule().unwrap();
        let mut data = capture();
        data.samples[3].0 = 8_016_002;
        assert_eq!(data.evaluate(&schedule).unwrap().1["verdict"], "pass");
        data.samples[3].0 += 1;
        let (_, summary) = data.evaluate(&schedule).unwrap();
        assert_eq!(summary["verdict"], "fail");
        assert_eq!(summary["first_violation_cycle"], 8_016_002);
    }

    #[test]
    fn compromised_stimulus_cannot_pass() {
        let schedule = circuit::example().schedule().unwrap();
        for (index, reason) in
            ["incomplete_trace", "conflicting_D2_direction", "D2_stimulus_mismatch"].iter().enumerate()
        {
            let mut data = capture();
            match index {
                0 => data.samples.clear(),
                1 => data.samples[2].2 = 1,
                _ => data.samples[2].0 += 5,
            }
            let (_, summary) = data.evaluate(&schedule).unwrap();
            assert_eq!(summary["verdict"], "inconclusive");
            assert_eq!(summary["reason"], *reason);
        }
        let mut data = capture();
        data.samples[1].0 = 0;
        assert!(data.evaluate(&schedule).is_err());
    }
}
