//! The `embedded-lab` command line. One JSON line on stdout, diagnostics on stderr.
use crate::{Result, Trace, circuit, exercise, live, process, score, summary};
use serde_json::{Value, json};
use std::{
    env,
    io::{self, Read, Write},
    process::ExitCode,
};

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
        return exercise::main(mode);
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
