mod boards;
// Evidence hashes cover both scorers. CI checks their original formatting separately.
#[rustfmt::skip]
mod circuit;
pub mod library;
mod live;
mod m2;
mod process;

// Keep the original scorer file byte-identical for evidence replay.
#[rustfmt::skip]
#[path = "lib.rs"]
mod scoring;
pub use scoring::*;

#[cfg(feature = "desktop")]
mod design;
#[cfg(feature = "desktop")]
pub mod desktop;
#[cfg(all(feature = "desktop", target_os = "linux"))]
mod probe;

use serde_json::{Value, json};
use std::{
    env,
    io::{self, Read, Write},
    process::ExitCode,
};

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

fn execute() -> Result<Value> {
    let mut args = env::args_os().skip(1);
    let (id, source): (&str, &[u8]) =
        match (args.next().as_deref().and_then(|s| s.to_str()), args.next()) {
            (Some("replay"), None) => {
                // A single finite trace on stdin. Replay never opens referenced files.
                const LIMIT: u64 = 16_000_000;
                let mut bytes = Vec::new();
                io::stdin().lock().take(LIMIT + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > LIMIT {
                    return Err("trace exceeds 16 MB".into());
                }
                let trace: Trace = serde_json::from_slice(&bytes)?;
                let mut result = summary(&score(&trace));
                result["backend"] = json!("replay");
                return Ok(result);
            }
            (Some("button"), None) => {
                process::install_handlers()?;
                let tools = live::lock_root()?;
                let obs = tools.button(
                    &process::Control::default(),
                    &live::new_id("button")?,
                    &circuit::example(),
                    circuit::SOURCE.as_bytes(),
                    &Default::default(),
                    &[],
                )?;
                return Ok(obs.summary);
            }
            (Some("2hz"), None) => ("2hz", include_bytes!("../fixtures/2hz.ino")),
            (Some("1hz"), None) => ("1hz", include_bytes!("../fixtures/1hz.ino")),
            (Some("stuck-high"), None) => {
                ("stuck-high", include_bytes!("../fixtures/stuck-high.ino"))
            }
            (Some("pullup"), None) => ("pullup", include_bytes!("../fixtures/pullup.ino")),
            _ => return Err("usage: embedded-lab button | 2hz | 1hz | stuck-high | pullup | replay | authorize-repair | authorize-circuit | session | mcp".into()),
        };
    live::execute(id, source)
}

pub fn cli() -> ExitCode {
    if let Some(mode @ ("authorize-repair" | "authorize-circuit" | "session" | "mcp")) =
        env::args_os().nth(1).as_deref().and_then(|s| s.to_str())
    {
        if env::args_os().nth(2).is_some() {
            eprintln!("No additional session arguments allowed");
            return ExitCode::from(3);
        }
        return m2::main(mode);
    }
    let summary = match execute() {
        Ok(summary) => summary,
        Err(e) => {
            eprintln!("{e}");
            json!({"schema":1,"verdict":"execution_error"})
        }
    };
    let line = summary.to_string();
    let mut stdout = io::stdout().lock();
    if line.len() >= 4096 {
        let _ = writeln!(stdout, "{}", json!({"schema":1,"verdict":"execution_error"}));
        return ExitCode::from(3);
    }
    if writeln!(stdout, "{line}").is_err() {
        return ExitCode::from(3);
    }
    match summary["verdict"].as_str() {
        Some("pass") => ExitCode::SUCCESS,
        Some("fail") => ExitCode::from(1),
        Some("inconclusive") => ExitCode::from(2),
        _ => ExitCode::from(3),
    }
}

#[cfg(test)]
mod button_replay {
    use super::*;

    fn capture() -> circuit::Capture {
        serde_json::from_str(include_str!("../evidence/m4/linux-x86_64/pass/button.json")).unwrap()
    }

    #[test]
    fn response_deadline_is_inclusive() {
        let schedule = circuit::example().schedule().unwrap();
        let mut data = capture();
        data.samples[3].0 = 8_016_000;
        assert_eq!(data.evaluate(&schedule).unwrap().1["verdict"], "pass");
        data.samples[3].0 += 1;
        let (_, summary) = data.evaluate(&schedule).unwrap();
        assert_eq!(summary["verdict"], "fail");
        assert_eq!(summary["first_violation_cycle"], 8_016_000);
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
