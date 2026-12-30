//! Shared SiFlux engine: scoring, simulation, wiring checks and board access.
// Some sandboxing and platform helpers are only used on specific targets.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod boards;
mod cli;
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
