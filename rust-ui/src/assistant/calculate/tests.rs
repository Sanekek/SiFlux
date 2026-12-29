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
fn talk(rounds: usize, replies: &[Value]) -> (std::result::Result<Turn, String>, Vec<Value>, Vec<bool>, String) {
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
