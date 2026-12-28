//! Calculated voltages, currents and exceeded limits for assistants. Replies can ask what a
//! circuit would do before they propose it. Nothing here changes the project.
use super::{
    correct::correct,
    provider::{Progress, Report},
};
use crate::{Project, Result};
use embedded_lab::desktop::{
    analog::{Bench, Finding, Severity, Values},
    handle, wiring_pin,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

/// How many extra requests one message can cause.
pub const ROUNDS: usize = 2;
/// What a question consists of: states to calculate, and wiring to change first.
pub const FIELDS: [&str; 5] = ["calculate", "parts", "remove", "disconnect", "connect"];
/// Findings beyond this are only counted. The worst come first.
const FINDINGS: usize = 40;
const ABOUT: &str = "Calculated by SiFlux with ideal parts at steady state. Not measured, and no proof that a \
    circuit is safe.";
const MOMENT: &str = "Calculated by SiFlux with ideal parts, with the output pins as they stood at the end of the \
    simulation and the parts as they start.";
/// Read right after the results. Small models forget what the guidance above the project data says.
const NEXT: &str = "Answer from these results. Say that they are calculated with ideal parts, not that anything is \
    safe.";
const AGAIN: &str = " Fill calculate again only for a different circuit or state.";

/// States by pin or part, and values of parts without states, as `Bench::case` reads them.
pub type Case = BTreeMap<String, String>;

fn rounded(value: f64) -> f64 {
    // Adding zero turns -0 into 0.
    (value * 1000.).round() / 1000. + 0.
}

fn state(values: &Values) -> Value {
    let voltages: Vec<_> = values
        .nets
        .iter()
        .map(|net| {
            let mut entry = json!({"pins":net.pins,"volts":net.volts.map(rounded)});
            if let Some(zero) = &net.zero {
                entry["against"] = json!(zero);
            }
            entry
        })
        .collect();
    let states: BTreeMap<_, _> = values.states.iter().map(|(id, setting)| (id, setting.name())).collect();
    let milliamps: BTreeMap<_, _> = values.amps.iter().map(|(id, amps)| (id, rounded(amps * 1000.))).collect();
    let problems = values.findings.iter().filter(|f| f.severity > Severity::Note).take(FINDINGS);
    json!({"states":states,"voltages":voltages,"milliamps":milliamps,
        "findings":problems.map(|f| &f.text).collect::<Vec<_>>()})
}

fn finding(finding: &Finding) -> Value {
    let mut entry = json!({"severity":finding.severity,"text":finding.text,"fix":finding.fix});
    if !finding.source.is_empty() {
        entry["source"] = json!(finding.source);
    }
    entry
}

/// The circuit in each case, or as it usually is without any, and a check of all its states with
/// its own values.
pub fn report(graph: &Value, cases: &[Case]) -> Result<Value> {
    let bench = Bench::new(&serde_json::to_vec(graph)?)?;
    let usual = [Case::new()];
    let cases = if cases.is_empty() { &usual } else { cases };
    let cases = cases
        .iter()
        .map(|case| {
            // Assistants like to switch an LED on. That is an outcome, so the rest still counts.
            let outcome = |id: &str, word: &str| {
                let kind = graph["parts"][id].as_str();
                kind.is_some_and(|kind| handle(kind).is_none())
                    && ["on", "off", "high", "low"].contains(&word.to_ascii_lowercase().as_str())
            };
            let (ignored, given): (Case, Case) =
                case.clone().into_iter().partition(|(id, word)| outcome(id, word));
            let mut result = state(&bench.case(&given)?);
            result["given"] = json!(given);
            if !ignored.is_empty() {
                let ids: Vec<_> = ignored.into_keys().collect();
                result["ignored"] = json!(format!("{} cannot be set. See the results.", ids.join(", ")));
            }
            Ok(result)
        })
        .collect::<Result<Vec<_>>>()?;
    let check = bench.check(&BTreeMap::new())?;
    let findings: Vec<_> = check.findings.iter().take(FINDINGS).map(finding).collect();
    Ok(json!({"about":ABOUT,"cases":cases,"check":{"findings":findings,
        "more_findings":check.findings.len() - findings.len(),
        "states_tried":check.states,"every_state":check.complete}}))
}

/// Every maximum that the circuit exceeds in one of its states, and whether all states were tried.
pub fn limits(graph: &Value) -> Result<(Vec<String>, bool)> {
    let check = Bench::new(&serde_json::to_vec(graph)?)?.check(&BTreeMap::new())?;
    let worst = check.findings.into_iter().filter(|finding| finding.severity == Severity::Error);
    Ok((worst.take(FINDINGS).map(|finding| finding.text).collect(), check.complete))
}

/// The circuit at one moment, with the pins as a simulation left them.
pub fn moment(graph: &Value, case: &Case) -> Result<Value> {
    let parts = serde_json::from_value(graph["parts"].clone())?;
    // A run names pins as the board does, and some wirings use the names of the chip.
    let case = case.iter().map(|(pin, level)| (wiring_pin(&parts, pin.clone()), level.clone())).collect();
    let values = Bench::new(&serde_json::to_vec(graph)?)?.case(&case)?;
    let mut result = state(&values);
    result["about"] = json!(MOMENT);
    Ok(result)
}

/// Calculates the project's circuit, changed as a question with these [`FIELDS`] describes.
pub fn answer(project: &Project, question: &Value, free: bool) -> Result<Value> {
    let mut reply = json!({"summary":"Calculate","files":[],"action":"none","contact":0});
    for name in FIELDS {
        reply[name] = json!([]);
    }
    for (name, value) in question.as_object().into_iter().flatten() {
        if !FIELDS.contains(&name.as_str()) {
            return Err(format!("A calculation takes no {name}. Use {}.", FIELDS.join(", ")).into());
        }
        reply[name] = value.clone();
    }
    let (graph, cases) = project.calculation(&reply.to_string(), free)?;
    report(&graph, &cases)
}

/// The question of a reply. None if the reply is final.
fn asked(reply: &str) -> Option<Value> {
    let mut reply: Value = serde_json::from_str(reply).ok()?;
    let fields = reply.as_object_mut()?;
    fields.retain(|name, value| {
        FIELDS.contains(&name.as_str()) && value.as_array().is_some_and(|list| !list.is_empty())
    });
    fields.contains_key("calculate").then_some(reply)
}

/// Adds a field to the project data, which is the last line of a prompt.
fn extend(prompt: &str, name: &str, value: Value) -> Option<String> {
    let (guidance, data) = prompt.rsplit_once('\n')?;
    let mut data: Value = serde_json::from_str(data).ok()?;
    data[name] = value;
    Some(format!("{guidance}\n{data}")).filter(|prompt| prompt.len() <= super::MAX_PROMPT)
}

/// The circuit that a message is about.
pub struct Circuit {
    pub project: Project,
    pub free: bool,
    /// How many calculations this message may ask for. If it may, one more request can correct the wiring.
    pub rounds: usize,
    /// How a simulation left the pins, if this message is about one.
    pub pins: Option<Case>,
}

/// Outcome of a single assistant conversation turn (including any calculation rounds).
#[derive(Debug, PartialEq, Eq)]
pub enum Turn {
    /// Final reply text ready to validate and apply.
    Reply(String),
    /// Stopped at a checkpoint before another calculation or correction request because the user
    /// submitted a steering follow-up.
    Steered,
}

/// Sends a prompt with the calculated circuit, and calculates what the replies ask for until one is
/// final. `request` learns whether another reply may follow. Stops at the next checkpoint if `steer`
/// is set.
pub fn converse(
    circuit: Option<Circuit>,
    prompt: String,
    stop: &AtomicBool,
    steer: &AtomicBool,
    progress: Report<'_>,
    mut request: impl FnMut(&str, bool, Report<'_>) -> std::result::Result<String, String>,
) -> std::result::Result<Turn, String> {
    let Some(Circuit { project, free, rounds, pins }) = circuit else {
        return request(&prompt, false, progress).map(Turn::Reply);
    };
    progress(Progress::Stage("Calculating circuit"));
    let now = project.graph.as_ref().and_then(|graph| report(graph, &[]).ok());
    // A project that fills the prompt goes without.
    let start = now.and_then(|now| extend(&prompt, "calculated", now)).unwrap_or(prompt);
    let end = pins.zip(project.graph.as_ref()).and_then(|(pins, graph)| moment(graph, &pins).ok());
    let start = end.and_then(|end| extend(&start, "circuit_at_end", end)).unwrap_or(start);
    let mut prompt = start.clone();
    let mut done = vec![];
    loop {
        let left = rounds - done.len();
        let reply = request(&prompt, left > 0, progress)?;
        let Some(asked) = asked(&reply).filter(|_| left > 0) else {
            if rounds == 0 {
                return Ok(Turn::Reply(reply));
            }
            if stop.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            if steer.load(Ordering::Relaxed) {
                // Skip an extra wiring-correction request when steering is waiting: keep a valid
                // reply so its edits apply, or yield immediately if it would have been refused.
                return Ok(if project.response(&reply, free, true).is_ok() {
                    Turn::Reply(reply)
                } else {
                    Turn::Steered
                });
            }
            let task = start.rsplit_once('\n').and_then(|(_, data)| serde_json::from_str::<Value>(data).ok());
            let task = task.map(|mut data| data["request"].take()).unwrap_or_default();
            let correction_progress = |event: Progress<'_>| match event {
                // Keep the already-streamed main reply and thinking intact while correcting wiring.
                Progress::Thinking(_) | Progress::Reply(_) | Progress::ResetReply | Progress::ResetStream => {}
                other => progress(other),
            };
            let reply = correct(&project, free, &task, reply, stop, |prompt| {
                progress(Progress::Commentary("Correcting a mistake in the wiring"));
                request(prompt, false, &correction_progress)
            });
            return if stop.load(Ordering::Relaxed) { Err("Stopped".into()) } else { Ok(Turn::Reply(reply)) };
        };
        if stop.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        if steer.load(Ordering::Relaxed) {
            return Ok(Turn::Steered);
        }
        progress(Progress::ResetReply);
        progress(Progress::Stage("Calculating circuit"));
        // The assistant can correct a mistake in its next reply.
        let result = answer(&project, &asked, free).unwrap_or_else(|e| json!({"error":e.to_string()}));
        done.push(json!({"asked":asked,"result":result}));
        let next = format!("{NEXT}{}", if left > 1 { AGAIN } else { "" });
        prompt = extend(&start, "calculations", json!({"done":done,"left":left - 1,"next":next})).ok_or(
            "The calculated values do not fit into the request. Ask about a smaller part of the circuit.",
        )?;
        progress(Progress::Commentary(&format!("Calculated {} of up to {rounds} times", done.len())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, sync::Mutex};

    /// An LED with a resistor that is too small on D13.
    fn project() -> Project {
        let mut project = Project::new("Blink");
        project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","l":"LED"},
            "layout":{"uno":[0,0],"r":[400,0],"l":[600,0]},"properties":{"r":{"ohms":47}},
            "wires":[["uno.D13","r.1"],["r.2","l.A"],["l.K","uno.GND"]]}));
        project
    }

    fn resistor(ohms: &str) -> Value {
        json!([{"id":"r","kind":"Resistor","x":400,"y":0,"rotation":0,"value":ohms,"start":""}])
    }

    fn milliamps(report: &Value, case: usize) -> f64 {
        report["cases"][case]["milliamps"]["l"].as_f64().unwrap()
    }

    #[test]
    fn reports_hold_values_problems_and_their_sources() {
        let project = project();
        let report = report(project.graph.as_ref().unwrap(), &[]).unwrap();
        assert!(milliamps(&report, 0) > 30.);
        assert_eq!(report["cases"][0]["states"], json!({"uno.D13":"high"}));
        let nets = report["cases"][0]["voltages"].as_array().unwrap();
        let ground = nets.iter().find(|net| net["pins"].as_array().unwrap().contains(&json!("uno.GND"))).unwrap();
        assert_eq!(ground["volts"], 0.);
        let worst = &report["check"]["findings"][0];
        assert_eq!(worst["severity"], "error");
        assert!(worst["text"].as_str().unwrap().contains("when D13 is HIGH"), "{worst}");
        assert!(worst["fix"].as_str().unwrap().contains(" for r."), "{worst}");
        assert!(worst["source"].as_str().unwrap().len() > 5, "{worst}");
        assert_eq!((&report["check"]["states_tried"], &report["check"]["every_state"]), (&json!(2), &json!(true)));
        assert!(report["about"].as_str().unwrap().contains("Not measured"));
    }

    #[test]
    fn questions_change_a_copy_and_mistakes_say_what_to_do() {
        let project = project();
        let ask = |question: Value| answer(&project, &question, false);
        let low = json!([{"states":[]}, {"states":[{"id":"uno.D13","state":"low"}]}]);
        let report = ask(json!({"calculate":low,"parts":resistor("330")})).unwrap();
        assert!((5. ..15.).contains(&milliamps(&report, 0)) && milliamps(&report, 1) == 0., "{report}");
        assert_eq!(report["check"]["findings"], json!([]));
        assert!(milliamps(&ask(json!({})).unwrap(), 0) > 30., "the project itself is unchanged");
        // One question can compare values.
        let values = json!([{"states":[{"id":"r","state":"150"}]}, {"states":[{"id":"r","state":"1000"}]}]);
        let report = ask(json!({"calculate":values})).unwrap();
        assert!(milliamps(&report, 0) > 15. && milliamps(&report, 1) < 4., "{report}");
        assert_eq!(report["cases"][1]["given"], json!({"r":"1000"}));
        assert!(report["cases"][1]["ignored"].is_null());
        // As a small model asked: the LED cannot be switched on, but the resistor counts.
        let mixed = json!([{"states":[{"id":"l","state":"on"}, {"id":"r","state":"1000"}]}]);
        let report = ask(json!({"calculate":mixed})).unwrap();
        assert!(milliamps(&report, 0) < 4., "{report}");
        assert_eq!(report["cases"][0]["ignored"], "l cannot be set. See the results.");
        for (question, expected) in [
            (json!({"calculate":[{"states":[{"id":"uno.D13","state":"5 V"}]}]}), "Use low, high"),
            (json!({"parts":resistor("many")}), "digit"),
            (json!({"remove":["x"]}), "missing part"),
            (json!({"files":[]}), "takes no files"),
        ] {
            let error = ask(question).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
        assert!(answer(&Project::new("Blink"), &json!({}), false).unwrap_err().to_string().contains("no circuit"));
    }

    /// Runs one message against fixed replies. Returns the result, the prompts, what each request
    /// could ask, and the progress shown.
    fn talk(
        rounds: usize,
        replies: &[Value],
    ) -> (std::result::Result<Turn, String>, Vec<Value>, Vec<bool>, String) {
        let circuit = Circuit { project: project(), free: false, rounds, pins: None };
        let (sent, seen) = (RefCell::new(vec![]), Mutex::new(String::new()));
        let mut replies = replies.iter();
        let answer = converse(
            Some(circuit),
            "Guidance\n{\"request\":\"Is it bright?\"}".into(),
            &AtomicBool::default(),
            &AtomicBool::default(),
            &|event| {
                if let Progress::Stage(text) | Progress::Commentary(text) = event {
                    *seen.lock().unwrap() += &format!("{text}\n");
                }
            },
            |prompt, calculate, _| {
                let (guidance, data) = prompt.rsplit_once('\n').unwrap();
                assert_eq!(guidance, "Guidance");
                sent.borrow_mut().push((serde_json::from_str(data).unwrap(), calculate));
                Ok(replies.next().ok_or("no reply left")?.to_string())
            },
        );
        let (prompts, asked) = sent.into_inner().into_iter().unzip();
        (answer, prompts, asked, seen.into_inner().unwrap())
    }

    #[test]
    fn replies_get_their_calculations_before_they_answer() {
        let question =
            json!({"summary":"","calculate":[{"states":[]}],"parts":resistor("220"),"files":[],"connect":[]});
        let wrong = json!({"summary":"","calculate":[{"states":[]}],"remove":["nothing"]});
        let last = json!({"summary":"It gets 14 mA","calculate":[]});
        let (answer, prompts, asked, seen) = talk(ROUNDS, &[question.clone(), wrong.clone(), last.clone()]);
        assert_eq!(answer.unwrap(), Turn::Reply(last.to_string()));
        assert_eq!(asked, [true, true, false], "the last request cannot ask again");
        assert!(prompts[0]["calculations"].is_null() && milliamps(&prompts[0]["calculated"], 0) > 30.);
        assert!(
            prompts.iter().all(|p| p["request"] == "Is it bright?" && p["calculated"] == prompts[0]["calculated"])
        );
        let first = &prompts[1]["calculations"];
        assert_eq!(first["left"], 1);
        assert_eq!(first["done"][0]["asked"], json!({"calculate":[{"states":[]}],"parts":resistor("220")}));
        assert!(milliamps(&first["done"][0]["result"], 0) < 20.);
        let second = &prompts[2]["calculations"];
        assert_eq!((second["left"].as_u64(), &second["done"][0]), (Some(0), &first["done"][0]));
        assert!(second["done"][1]["result"]["error"].as_str().unwrap().contains("missing part"));
        let again = |calculations: &Value| calculations["next"].as_str().unwrap().contains("calculate again");
        assert!(again(first) && !again(second), "the last request does not offer another calculation");
        assert!(seen.contains("Calculated 2 of up to 2 times"), "{seen}");
        // Whoever keeps asking gets no third calculation. The project refuses that reply later.
        let (answer, prompts, ..) = talk(ROUNDS, &[question.clone(), question.clone(), question.clone()]);
        let Turn::Reply(reply) = answer.unwrap() else { panic!("expected reply") };
        assert!(prompts.len() == 3 && project().response(&reply, false, true).is_err());
        // Turned off, a message is one request. It still has the values of the circuit.
        let (_, prompts, asked, _) = talk(0, &[question]);
        assert!(asked == [false] && prompts.len() == 1 && prompts[0]["calculated"].is_object());
    }

    #[test]
    fn steering_stops_before_another_calculation_or_correction_round() {
        let question =
            json!({"summary":"","calculate":[{"states":[]}],"parts":resistor("220"),"files":[],"connect":[]});
        let steer = AtomicBool::new(false);
        let mut requests = 0;
        let circuit = Circuit { project: project(), free: false, rounds: ROUNDS, pins: None };
        let answer = converse(
            Some(circuit),
            "Guidance\n{\"request\":\"Check resistor\"}".into(),
            &AtomicBool::default(),
            &steer,
            &|_| {},
            |_, _, _| {
                requests += 1;
                steer.store(true, Ordering::Relaxed);
                Ok(question.to_string())
            },
        );
        assert_eq!(answer.unwrap(), Turn::Steered);
        assert_eq!(requests, 1, "steering yields before starting a second calculation request");

        // An invalid wiring reply yields Steered instead of spending a correction request when steered.
        let bad_wiring = json!({"summary":"Broken","files":[],"action":"none","contact":0,
            "parts":[],"remove":["missing"],"disconnect":[],"connect":[]});
        let steer = AtomicBool::new(true);
        let mut requests = 0;
        let circuit = Circuit { project: project(), free: false, rounds: ROUNDS, pins: None };
        let answer = converse(
            Some(circuit),
            "Guidance\n{\"request\":\"Remove missing\"}".into(),
            &AtomicBool::default(),
            &steer,
            &|_| {},
            |_, _, _| {
                requests += 1;
                Ok(bad_wiring.to_string())
            },
        );
        assert_eq!(answer.unwrap(), Turn::Steered);
        assert_eq!(requests, 1, "steering skips the correction request for an invalid reply");

        // A valid final reply still returns Reply without spending a correction request when steered.
        let valid = json!({"summary":"Done","files":[],"action":"none","contact":0,
            "parts":[],"remove":[],"disconnect":[],"connect":[]});
        let steer = AtomicBool::new(true);
        let mut requests = 0;
        let circuit = Circuit { project: project(), free: false, rounds: ROUNDS, pins: None };
        let answer = converse(
            Some(circuit),
            "Guidance\n{\"request\":\"Explain\"}".into(),
            &AtomicBool::default(),
            &steer,
            &|_| {},
            |_, _, _| {
                requests += 1;
                Ok(valid.to_string())
            },
        );
        assert_eq!(answer.unwrap(), Turn::Reply(valid.to_string()));
        assert_eq!(requests, 1);
    }

    #[test]
    fn values_never_push_a_prompt_over_its_limit() {
        let data = json!({"request":"x".repeat(super::super::MAX_PROMPT - 100)});
        assert!(extend(&format!("Guidance\n{data}"), "calculated", json!("y".repeat(200))).is_none());
        assert!(extend(&format!("Guidance\n{data}"), "calculated", json!("y")).is_some());
    }

    #[test]
    fn the_end_of_a_run_takes_the_names_that_the_board_prints() {
        for (board, pin, name) in [("ESP xiao-c3", "GPIO7", "D5"), ("Uno Rev3", "D5", "D5")] {
            let graph = json!({"version":2,"parts":{"uno":board,"R1":"Resistor","LED1":"LED"},
                "layout":{"uno":[60,30],"R1":[400,100],"LED1":[600,100]},"properties":{"R1":{"ohms":220}},
                "wires":[["LED1.A","R1.2"],["LED1.K","uno.GND"],["R1.1",format!("uno.{pin}")]]});
            let current = |level: &str| {
                let end = moment(&graph, &Case::from([(format!("uno.{name}"), level.into())])).unwrap();
                end["milliamps"]["LED1"].as_f64().unwrap()
            };
            assert!(current("high") > 1. && current("low") < 0.01, "{board}");
        }
    }
}
