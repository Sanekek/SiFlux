//! The exercise is a private workspace with exactly two writable integer literals.
//! Its snapshots never incorporate client-supplied text, paths or compiler options.
use crate::{Result, circuit, live, process::Control};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::Ordering},
    thread::{self, JoinHandle},
    time::Instant,
};

pub const SOURCE: &str = include_str!("../../fixtures/1hz.ino");
pub const CHECK: &[u8] = include_bytes!("../lib.rs");
pub const ATTEMPTS: usize = 3;
pub const WINDOW: u64 = 300;
const PAGE: usize = 8;
const MIN: u16 = 100;
const MAX: u16 = 1000;

pub fn edits() -> Value {
    json!({"high_ms":[MIN,MAX],"low_ms":[MIN,MAX],"initial_ms":[500,500]})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    exercise_id: String,
    high_ms: u16,
    low_ms: u16,
}

fn snapshot(high: u16, low: u16) -> Option<String> {
    if !(MIN..=MAX).contains(&high) || !(MIN..=MAX).contains(&low) {
        return None;
    }
    let (prefix, rest) = SOURCE.split_once("_delay_ms(500);")?;
    let (middle, suffix) = rest.split_once("_delay_ms(500);")?;
    Some(format!(
        "{prefix}_delay_ms({high});{middle}_delay_ms({low});{suffix}"
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    run_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    run_id: String,
    offset: usize,
}

enum State {
    Active(
        Arc<Control>,
        JoinHandle<std::result::Result<live::Observation, std::io::ErrorKind>>,
    ),
    Complete(live::Observation),
    Cancelled,
    Error,
}

struct Attempt {
    id: String,
    state: State,
}

impl Attempt {
    fn refresh(&mut self) {
        if matches!(&self.state, State::Active(_, t) if t.is_finished()) {
            self.join();
        }
    }

    fn join(&mut self) {
        if let State::Active(control, task) = std::mem::replace(&mut self.state, State::Error) {
            self.state = match task.join() {
                // A late cancellation must not hide committed evidence.
                Ok(Ok(observation)) => State::Complete(observation),
                Ok(Err(std::io::ErrorKind::Interrupted))
                    if control.cancelled.load(Ordering::Relaxed) =>
                {
                    State::Cancelled
                }
                _ => State::Error,
            };
        }
    }

    fn status(&self) -> Value {
        let state = match &self.state {
            State::Active(control, _) if control.cancelled.load(Ordering::Relaxed) => "cancelling",
            State::Active(..) => "running",
            State::Complete(obs) => {
                return json!({"run_id":self.id,"state":"complete",
                "summary":obs.summary,"sha256":obs.digests});
            }
            State::Cancelled => "cancelled",
            State::Error => "execution_error",
        };
        json!({"run_id":self.id,"state":state})
    }

    fn cancel(&mut self) {
        if let State::Active(control, _) = &self.state {
            control.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revision {
    exercise_id: String,
    revision: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Toggle {
    exercise_id: String,
    revision: u32,
    a: String,
    b: String,
}

struct Wiring {
    graph: circuit::Graph,
    revision: u32,
    undo: Vec<circuit::Graph>,
}

pub struct Session {
    wiring: Option<Wiring>,
    tools: Arc<live::Tools>,
    id: String,
    pub end: Instant,
    attempts: Vec<Attempt>,
}

impl Drop for Session {
    fn drop(&mut self) {
        for attempt in &mut self.attempts {
            if matches!(attempt.state, State::Active(..)) {
                attempt.cancel();
                attempt.join();
            }
        }
    }
}

type Reply = std::result::Result<Value, &'static str>;

fn args<T: serde::de::DeserializeOwned>(value: Value) -> std::result::Result<T, &'static str> {
    if !value.is_object() {
        return Err("invalid_arguments");
    }
    serde_json::from_value(value).map_err(|_| "invalid_arguments")
}

impl Session {
    pub fn is_circuit(&self) -> bool {
        self.wiring.is_some()
    }

    pub fn new(tools: live::Tools, end: Instant, circuit: bool) -> Result<Self> {
        Ok(Self {
            tools: Arc::new(tools),
            end,
            id: live::new_id("exercise")?,
            attempts: vec![],
            wiring: circuit.then(|| Wiring {
                graph: circuit::Graph::empty(),
                revision: 0,
                undo: vec![],
            }),
        })
    }

    pub fn call(&mut self, name: &str, arguments: Value) -> Reply {
        if Instant::now() >= self.end {
            return Err("expired");
        }
        for attempt in &mut self.attempts {
            attempt.refresh();
        }
        if self.is_circuit() && !matches!(name, "run_status" | "cancel" | "evidence") {
            return self.wire(name, arguments);
        }
        match name {
            "capabilities" if arguments == json!({}) => Ok(json!({
                "exercise_id":self.id, "board":"arduino:avr:uno","pin":"D13/PB5",
                "goal":"2 Hz square wave, 49 to 51 percent high. Test the original first.",
                "source":SOURCE,"source_sha256":live::sha(SOURCE.as_bytes()),"check_sha256":live::sha(CHECK),
                "edits":edits(),"baseline_observed":self.baseline_observed(),
                "max_attempts":ATTEMPTS,"remaining_attempts":ATTEMPTS-self.attempts.len(),
                "max_active":1, "max_seconds":WINDOW, "events_per_page":PAGE,
                "hardware":false, "providers":[], "authentication":"none"
            })),
            "capabilities" => Err("invalid_arguments"),
            "build_check" => self.start(args(arguments)?),
            "run_status" | "cancel" => {
                let run: Run = args(arguments)?;
                let attempt = self.lookup(&run.run_id)?;
                if name == "cancel" {
                    attempt.cancel();
                }
                Ok(attempt.status())
            }
            "evidence" => {
                let Page { run_id, offset } = args(arguments)?;
                let State::Complete(obs) = &self.lookup(&run_id)?.state else {
                    return Err("evidence_unavailable");
                };
                let trace = &obs.trace;
                let total = trace.events.len();
                if offset >= total {
                    return Err("invalid_offset");
                }
                let end = (offset + PAGE).min(total);
                Ok(json!({"run_id":run_id,"offset":offset,"total":total,
                    "next_offset":(end < total).then_some(end),
                    "clock_hz":crate::CLOCK,"end_exclusive":trace.end_exclusive,
                    "truncated":trace.truncated,"events":trace.events[offset..end]}))
            }
            _ => Err("unsupported_operation"),
        }
    }

    fn lookup(&mut self, id: &str) -> std::result::Result<&mut Attempt, &'static str> {
        self.attempts
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or("unknown_run")
    }

    fn baseline_observed(&self) -> bool {
        self.attempts.iter().any(|attempt| {
            matches!(&attempt.state, State::Complete(obs)
                if obs.summary["verdict"] == "fail" && obs.summary["reason"] == "period"
                && obs.digests["source"] == live::sha(SOURCE.as_bytes()))
        })
    }

    fn wire(&mut self, name: &str, arguments: Value) -> Reply {
        let wiring = self.wiring.as_mut().ok_or("unsupported_operation")?;
        if name != "capabilities" {
            let (change, pins) = match name {
                "toggle_wire" => {
                    let t: Toggle = args(arguments)?;
                    (
                        Revision {
                            exercise_id: t.exercise_id,
                            revision: t.revision,
                        },
                        Some([t.a, t.b]),
                    )
                }
                "undo_wire" | "check_circuit" => (args::<Revision>(arguments)?, None),
                _ => return Err("unsupported_operation"),
            };
            if change.exercise_id != self.id {
                return Err("unknown_exercise");
            }
            if change.revision != wiring.revision {
                return Err("stale_revision");
            }
            if name == "check_circuit" {
                wiring.graph.schedule().map_err(|_| "invalid_wiring")?;
                let graph = wiring.graph.clone();
                return self.launch(circuit::SOURCE.into(), Some(graph));
            }
            if let Some(pins) = pins {
                let updated = wiring.graph.toggle(pins).map_err(|_| "invalid_wire")?;
                if wiring.undo.len() == 64 {
                    wiring.undo.remove(0);
                }
                wiring
                    .undo
                    .push(std::mem::replace(&mut wiring.graph, updated));
            } else {
                wiring.graph = wiring.undo.pop().ok_or("nothing_to_undo")?;
            }
            wiring.revision += 1;
        } else if arguments != json!({}) {
            return Err("invalid_arguments");
        }
        Ok(
            json!({"exercise_id":self.id,"revision":wiring.revision,"undo_depth":wiring.undo.len(),
           "circuit":wiring.graph.describe(),"source":circuit::SOURCE,
           "goal":"Pull D2 up via R2 to 5V. Ground via sw.B on press. Drive LED anode via R1 from D13. LED cathode to GND.",
           "remaining_attempts":ATTEMPTS-self.attempts.len(),"max_seconds":WINDOW,"hardware":false,
           "authentication":"none","providers":[]}),
        )
    }

    fn start(&mut self, edit: Edit) -> Reply {
        if edit.exercise_id != self.id {
            return Err("unknown_exercise");
        }
        let source = snapshot(edit.high_ms, edit.low_ms).ok_or("invalid_delay")?;
        self.launch(source, None)
    }

    fn launch(&mut self, source: String, graph: Option<circuit::Graph>) -> Reply {
        if self
            .attempts
            .iter()
            .any(|a| matches!(a.state, State::Active(..)))
        {
            return Err("busy");
        }
        if self.attempts.len() >= ATTEMPTS {
            return Err("budget_exhausted");
        }
        if graph.is_none() && source != SOURCE && !self.baseline_observed() {
            return Err("baseline_required");
        }

        let id = live::new_id(if graph.is_some() { "button" } else { "repair" })
            .map_err(|_| "execution_error")?;
        let control = Arc::new(Control {
            session_end: Some(self.end),
            ..Default::default()
        });
        let stop = control.clone();
        let tools = self.tools.clone();
        let run = id.clone();
        let task = thread::Builder::new()
            .spawn(move || {
                match graph {
                    Some(graph) => {
                        tools.button(&stop, &run, &graph, source.as_bytes(), &Default::default())
                    }
                    None => tools.run(&stop, &run, "repair", source.as_bytes()),
                }
                .map_err(|e| {
                    e.downcast_ref::<std::io::Error>()
                        .map_or(std::io::ErrorKind::Other, std::io::Error::kind)
                })
            })
            .map_err(|_| "execution_error")?;
        let attempt = Attempt {
            id,
            state: State::Active(control, task),
        };
        let reply = attempt.status();
        self.attempts.push(attempt);
        Ok(reply)
    }
}

// Use closed argument objects for both discovery and dispatch.
pub fn tools(circuit: bool) -> Value {
    let string = json!({"type":"string"});
    let delay = json!({"type":"integer","minimum":MIN,"maximum":MAX});
    let run = json!({"run_id":string});
    let schema = |name: &str, description: &str, properties: Value| {
        // All property sets below are object literals.
        let required: Vec<_> = properties
            .as_object()
            .expect("tool properties")
            .keys()
            .collect();
        json!({"name":name,"description":description,
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
    };
    let mut list = vec![schema(
        "capabilities",
        "Read the exercise, pins, allowed actions and remaining budget.",
        json!({}),
    )];
    if circuit {
        let revision = json!({"type":"integer","minimum":0});
        let base = json!({"exercise_id":string,"revision":revision});
        list.extend([
            schema(
                "toggle_wire",
                "Connect two pins or remove their wire. Start with capabilities.",
                json!({"exercise_id":string,"revision":revision,"a":string,"b":string}),
            ),
            schema("undo_wire", "Restore the preceding wiring.", base.clone()),
            schema(
                "check_circuit",
                "Compile the trusted button firmware and measure its response in simavr.",
                base,
            ),
        ]);
    } else {
        list.push(schema(
            "build_check",
            "Snapshot the two _delay_ms literals, compile offline and measure D13. Observe the 500/500 baseline before editing. Returns a run ID. Each accepted attempt consumes budget.",
            json!({"exercise_id":string,"high_ms":delay,"low_ms":delay})
        ));
    }
    list.extend([
        schema(
            "run_status",
            "Look up a run. Wait briefly between polls. At completion inspect summary and hashes.",
            run.clone()
        ),
        schema(
            "cancel",
            "Request cancellation of a run. Check run_status for the final outcome.",
            run
        ),
        schema(
            "evidence",
            "Read a page of simulated GPIO transitions. Start at offset zero and follow next_offset.",
            json!({"run_id":string,"offset":{"type":"integer","minimum":0}})
        )
    ]);
    Value::Array(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_source_edit() {
        assert_eq!(snapshot(500, 500).unwrap(), SOURCE);
        assert_eq!(
            snapshot(100, 1000).unwrap(),
            SOURCE
                .replacen("_delay_ms(500)", "_delay_ms(100)", 1)
                .replace("_delay_ms(500)", "_delay_ms(1000)")
        );
        assert!(snapshot(99, 500).is_none());
        assert!(snapshot(250, 1001).is_none());
    }
}
