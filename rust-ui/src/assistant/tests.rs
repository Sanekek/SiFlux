use super::*;
use crate::tests::named;
use std::time::Instant;
#[test]
fn progress_keeps_only_recent_public_updates() {
    let mut activity = Activity::new(String::new());
    for text in ["one", "two", "three", "four", "four", "/home/user", "{}", "token: secret", &"x".repeat(1025)] {
        activity.record(Progress::Commentary(text));
    }
    assert_eq!(activity.updates, ["two", "three", "four"]);
    activity.record(Progress::Stage("Thinking"));
    activity.record(Progress::Thinking("Step 1"));
    assert!(activity.thinking_active);
    activity.record(Progress::Stage("Editing files"));
    assert!(!activity.thinking_active);
    activity.record(Progress::Thinking("Step 2"));
    assert!(activity.thinking_active);
    assert_eq!(activity.thinking, "Step 1\n\nStep 2");
}

#[test]
fn prompt_keeps_all_pin_labels_without_repeating_the_catalog() {
    let project = Project::new("RGB");
    let prompt = Agent::default().prompt(&project, named("uno"), "review", None, false).unwrap();
    let data: serde_json::Value = serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
    let design = project.check().unwrap().unwrap();
    assert!(data["pins"]["r2"].is_null());
    for (id, labels) in design["pins"].as_object().unwrap() {
        let kind = design["graph"]["parts"][id].as_str().unwrap();
        assert_eq!(data["pins"].get(id).unwrap_or(&data["library"][kind]), labels);
    }
}

#[test]
fn prompt_scope_and_limits() {
    let project = Project::new("Blink");
    let mut agent = Agent::default();
    let prompt = agent.prompt(&project, named("uno"), "hello", None, false).unwrap();
    assert!(prompt.contains("AGENTS.md") && prompt.contains("timing.h"));
    agent.chat_only = true;
    let prompt = agent.prompt(&project, named("uno"), "hello", None, false).unwrap();
    assert!(!prompt.contains("timing.h"));
    // Long chats continue: the oldest exchanges are left out and the prompt says how many.
    agent.messages = vec![("You".into(), "test".into()); 32];
    assert!(!agent.prompt(&project, named("uno"), "hello", None, false).unwrap().contains("history_omitted"));
    let long = "x".repeat(300_000);
    agent.messages = (0..6).flat_map(|_| [("You".into(), long.clone()), ("Claude".into(), "ok".into())]).collect();
    agent.chat_questions = (0..12).step_by(2).collect();
    let prompt = agent.prompt(&project, named("uno"), "hello", None, false).unwrap();
    assert!(
        prompt.len() <= MAX_PROMPT && prompt.contains("3 earlier exchanges are not included"),
        "{}",
        prompt.len()
    );
    agent.messages.clear();
    assert!(
        agent.prompt(&project, named("uno"), &"y".repeat(MAX_PROMPT), None, false).is_err(),
        "an oversized request alone is refused"
    );
}

#[test]
fn secrets_stay_out_of_prompts_and_nothing_else_does() {
    let mut project = Project::new("Blink");
    let mut agent = Agent::default();
    agent.keys.hold(Provider::OpenAi, "own-key-of-any-kind");
    project.files.insert("timing.h".into(), "#define WIFI_PASS \"sunny-Day42\"\n".into());
    agent.messages =
        vec![("You".into(), "Is sunny-Day42 a good password?".into()), ("Codex".into(), "Yes".into())];
    agent.chat_questions.insert(0);
    let text = "In /home/ada/blink token = 5 and own-key-of-any-kind";
    for chat_only in [false, true] {
        agent.chat_only = chat_only;
        let prompt = agent.prompt(&project, named("uno"), text, None, false).unwrap();
        assert!(!prompt.contains("sunny") && !prompt.contains("own-key"), "{prompt}");
        assert!(prompt.contains(hide::GUIDANCE) && prompt.contains("Is ***1*** a good password?"));
        assert!(prompt.contains("In /home/ada/blink token = 5 and ***2***"), "{prompt}");
        assert_eq!(prompt.contains("WIFI_PASS \\\"***1***"), !chat_only);
        let places =
            if chat_only { "your message and earlier messages" } else { "timing.h, your message and 1 more" };
        assert_eq!(agent.hid.take().unwrap(), format!("Hid 2 secrets in {places}"));
    }
    // A question right before the password, and one that only the earlier chat explains.
    let mut fresh = Agent::default();
    let empty = Project::new("Blink");
    let both = "Is misty-Day42 ok? password = \"misty-Day42\"";
    assert!(!fresh.prompt(&empty, named("uno"), both, None, false).unwrap().contains("misty"));
    let mut fresh = Agent::default();
    fresh.messages = vec![("You".into(), both.into()), ("Codex".into(), "Yes".into())];
    assert!(!fresh.prompt(&empty, named("uno"), "And misty-Day42?", None, false).unwrap().contains("misty"));
    agent.set_hides_secrets(false);
    let prompt = agent.prompt(&project, named("uno"), text, None, false).unwrap();
    assert!(prompt.contains("sunny-Day42") && prompt.contains("own-key-of-any-kind") && !prompt.contains("***"));
    assert_eq!(agent.hid, None);
    agent.set_hides_secrets(true);
    agent.messages.clear();
    assert!(!agent.prompt(&project, named("uno"), "token = 5", None, false).unwrap().contains("***"));
    assert_eq!(agent.hid, None);
}

#[test]
fn chat_only_never_sends_what_agent_mode_said() {
    let project = Project::new("Blink");
    let mut agent = Agent::default();
    agent.messages =
        [("You", "agent ask"), ("Codex", "agent quote"), ("You", "chat ask"), ("Codex", "chat reply")]
            .map(|(role, text)| (role.into(), text.into()))
            .into();
    agent.chat_questions.insert(2);
    let session = agent.session.clone();
    agent.set_chat_only(true);
    assert!(agent.messages.len() == 4);
    assert!(!Arc::ptr_eq(&session, &agent.session), "Antigravity must not go on with the project's session");
    let prompt = agent.prompt(&project, named("uno"), "next", None, false).unwrap();
    assert!(prompt.contains("chat reply") && prompt.contains("1 earlier exchanges are not included"), "{prompt}");
    assert!(!prompt.contains("agent ask") && !prompt.contains("agent quote") && !prompt.contains("timing.h"));
    agent.set_chat_only(false);
    let prompt = agent.prompt(&project, named("uno"), "next", None, false).unwrap();
    assert!(["agent quote", "chat reply", "timing.h"].iter().all(|text| prompt.contains(text)));
    assert!(!prompt.contains("history_omitted"));
}

/// Sends the sample Blink project and checks the reply as the panel does.
fn live_project_reply(name: &str, send: impl FnOnce(&str) -> Result<String>) {
    let project = Project::new("Blink");
    let prompt =
        Agent::default().prompt(&project, named("uno"), "Make the LED blink twice as fast.", None, false).unwrap();
    let started = Instant::now();
    let reply = send(&prompt).unwrap();
    let response = project.response(&reply, false, true).unwrap();
    eprintln!("{name} {:?} action {} summary {:?}", started.elapsed(), response.action, response.summary);
    let (_, edit) = response.edit.expect("an edit for the requested change");
    eprintln!("{}", edit.diff);
}

/// Asks a question that needs the user's own terminal, without project data.
fn live_command_reply(name: &str, send: impl FnOnce(&str) -> Result<String>) {
    let project = Project::new("Blink");
    let mut agent = Agent::default();
    agent.chat_only = true;
    let question =
        "Uploading to my Arduino Uno on Linux fails with permission denied on /dev/ttyACM0. How do I fix it?";
    let prompt = agent.prompt(&project, named("uno"), question, None, false).unwrap();
    let response = project.response(&send(&prompt).unwrap(), false, false).unwrap();
    eprintln!("{name}: {}", response.summary);
    for suggestion in &response.commands {
        eprintln!("  $ {}  # {} {:?}", suggestion.command, suggestion.purpose, suggestion.warnings);
    }
    assert!(response.edit.is_none() && !response.commands.is_empty());
}

#[test]
#[ignore = "account: one Claude Code prompt"]
fn live_claude_code_suggests_commands() {
    let stop = std::sync::atomic::AtomicBool::default();
    live_command_reply("Claude Code", |prompt| {
        crate::assistant::clients::claude::request(prompt, None, None, true, &stop, &|_| {})
    });
}

#[test]
#[ignore = "account: one OpenCode prompt"]
fn live_opencode_suggests_commands() {
    let model = std::env::var("SIFLUX_OPENCODE_MODEL").unwrap_or_else(|_| "opencode/big-pickle".into());
    let stop = std::sync::atomic::AtomicBool::default();
    live_command_reply(&model, |prompt| {
        crate::assistant::clients::opencode::request(prompt, &model, None, true, &stop, &|_| {})
    });
}

#[test]
#[ignore = "host: Ollama with a chat model"]
fn live_ollama_answers_a_project_prompt() {
    use crate::assistant::api::{self, Api};
    let stop = std::sync::atomic::AtomicBool::default();
    let model = std::env::var("SIFLUX_OLLAMA_MODEL")
        .unwrap_or_else(|_| api::models(Api::Ollama, Api::Ollama.host(), None, &stop).unwrap()[0].id.clone());
    live_project_reply(&model, |prompt| {
        let host = Api::Ollama.host();
        let request = api::Request {
            api: Api::Ollama,
            host,
            key: None,
            model: &model,
            effort: None,
            prompt,
            images: &[],
            calculate: true,
        };
        api::chat(&request, &stop, &|_| {})
    });
}

#[test]
#[ignore = "host: Ollama with a chat model"]
fn live_ollama_calculates_before_it_answers() {
    use crate::assistant::api::{self, Api};
    let stop = AtomicBool::default();
    let host = Api::Ollama.host();
    let model = std::env::var("SIFLUX_OLLAMA_MODEL")
        .unwrap_or_else(|_| api::models(Api::Ollama, host, None, &stop).unwrap()[0].id.clone());
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","l":"LED"},
        "layout":{"uno":[60,30],"r":[400,100],"l":[600,100]},"properties":{"r":{"ohms":47}},
        "wires":[["l.A","r.2"],["l.K","uno.GND"],["r.1","uno.D13"]]}));
    let question = "How many mA would the LED l get if r were 1000 ohms instead? Calculate it, then answer. \
            Do not propose the change.";
    let prompt = Agent::default().prompt(&project, named("uno"), question, None, false).unwrap();
    let (mut requests, mut last) = (0, String::new());
    let circuit = Circuit { project: project.clone(), free: false, rounds: calculate::ROUNDS, pins: None };
    let reply = calculate::converse(
        Some(circuit),
        prompt,
        &stop,
        &AtomicBool::default(),
        &|_| {},
        |prompt, calculate, report| {
            requests += 1;
            last = prompt.into();
            let started = Instant::now();
            let request = api::Request {
                api: Api::Ollama,
                host,
                key: None,
                model: &model,
                effort: None,
                prompt,
                images: &[],
                calculate,
            };
            let reply = api::chat(&request, &stop, report).map_err(|e| e.to_string())?;
            eprintln!("{model} request {requests}, {} bytes, {:?}: {reply}", prompt.len(), started.elapsed());
            Ok(reply)
        },
    );
    let calculate::Turn::Reply(reply) = reply.unwrap() else { panic!("expected reply") };
    let response = project.response(&reply, false, true).unwrap();
    let data: Value = serde_json::from_str(last.lines().last().unwrap()).unwrap();
    let done = data["calculations"]["done"].as_array().expect("a calculation before the answer");
    let milliamps = done.iter().find_map(|done| done["result"]["cases"][0]["milliamps"]["l"].as_f64());
    assert!((2. ..4.).contains(&milliamps.expect("a question that could be calculated")), "{done:?}");
    // How well the answer uses it depends on the model.
    eprintln!("{milliamps:?} mA, {requests} requests: {}", response.summary);
}

#[test]
#[ignore = "account: Claude Code with the Blink project"]
fn live_claude_code_answers_a_project_prompt() {
    let stop = std::sync::atomic::AtomicBool::default();
    live_project_reply("Claude Code", |prompt| {
        crate::assistant::clients::claude::request(prompt, None, None, true, &stop, &|_| {})
    });
}

#[test]
#[ignore = "account: Codex with the Blink project"]
fn live_codex_answers_a_project_prompt() {
    let stop = std::sync::atomic::AtomicBool::default();
    live_project_reply("Codex", |prompt| {
        crate::assistant::clients::codex::request(prompt, None, None, true, &stop, &|_| {})
    });
}

#[test]
#[ignore = "account: Antigravity with the Blink project"]
fn live_antigravity_edits_the_project_and_remembers() {
    let stop = std::sync::atomic::AtomicBool::default();
    let slot = Mutex::default();
    let mut agent = Agent::default();
    agent.provider = Provider::Antigravity;
    let project = Project::new("Blink");
    let mut ask = |project: &Project, text: &str| {
        let prompt = agent.prompt(project, named("uno"), text, None, false).unwrap();
        let reply = crate::assistant::clients::antigravity::request(&prompt, None, None, &slot, &stop, &|event| {
            if let Progress::Stage(text) | Progress::Commentary(text) = event {
                eprintln!("  {text}");
            }
        });
        let response = project.response(&reply.unwrap(), false, true).unwrap();
        eprintln!("action {} summary {:?}", response.action, response.summary);
        agent.messages.push(("You".into(), text.into()));
        agent.messages.push(("Antigravity".into(), response.summary.clone()));
        response
    };
    let (next, edit) = ask(&project, "Make the LED blink twice as fast.").edit.expect("an edit");
    eprintln!("{}", edit.diff);
    let answer = ask(&next, "What did I ask you to change? Do not edit anything.");
    assert!(answer.edit.is_none() && answer.summary.to_lowercase().contains("fast"));
}

#[test]
#[ignore = "account: Antigravity with an empty project"]
fn live_antigravity_wires_corrects_and_remembers() {
    let stop = std::sync::atomic::AtomicBool::default();
    let slot = Mutex::default();
    let mut agent = Agent::default();
    agent.provider = Provider::Antigravity;
    agent.set_calculates(false);
    let mut project = Project::new("Blink");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[60,30]},"wires":[]}));
    let send = |prompt: &str| {
        crate::assistant::clients::antigravity::request(prompt, None, None, &slot, &stop, &|_| {}).unwrap()
    };
    let edited = |reply: &str| {
        let response = project.response(reply, true, true).unwrap();
        eprintln!("wiring action {} summary {:?}", response.action, response.summary);
        let (next, _) = response.edit.expect("a wiring change");
        assert!(next.files == project.files);
        next.graph.unwrap()
    };
    let request = "Add a red LED with a 220 ohm resistor on D13 to the wiring. Leave the code as it is.";
    let reply = send(&agent.prompt(&project, named("uno"), request, None, false).unwrap());
    let right = edited(&reply);
    eprintln!("{right}");
    assert_eq!(right["parts"].as_object().unwrap().len(), 3);
    // One wire gets lost, and the same conversation brings it back.
    let mut broken: serde_json::Value = serde_json::from_str(&reply).unwrap();
    let lost = broken["connect"].as_array_mut().unwrap().pop();
    eprintln!("without {lost:?}");
    let fixed = correct::correct(&project, true, &json!(request), broken.to_string(), &stop, |prompt| {
        let answer = send(prompt);
        eprintln!("{answer}");
        Ok(answer)
    });
    assert_eq!(edited(&fixed)["wires"], right["wires"]);
    let answer =
        send(&agent.prompt(&project, named("uno"), "Which color did I want? Edit nothing.", None, false).unwrap());
    eprintln!("{answer}");
    let answer = project.response(&answer, true, true).unwrap();
    assert!(answer.edit.is_none() && answer.summary.to_lowercase().contains("red"));
}

#[test]
#[ignore = "account: OpenCode with the Blink project"]
fn live_opencode_answers_a_project_prompt() {
    let model = std::env::var("SIFLUX_OPENCODE_MODEL").unwrap_or_else(|_| "opencode/big-pickle".into());
    let stop = std::sync::atomic::AtomicBool::default();
    live_project_reply(&model, |prompt| {
        crate::assistant::clients::opencode::request(prompt, &model, None, true, &stop, &|_| {})
    });
}

#[test]
fn steer_task_keeps_active_chain_only_and_hides_secrets() {
    let project = Project::new("Blink");
    let mut agent = Agent::default();
    // A previously stopped or failed message (index 0) must never be resurrected.
    agent.messages = vec![("You".into(), "Stopped old task".into())];
    assert_eq!(agent.steer_task("Use D5"), "Use D5");

    // Only the active steered chain starting at `steered_from` (index 1) is included.
    agent.messages.push(("You".into(), "Blink LED with password = \"misty-Day42\"".into()));
    agent.steered_from = Some(1);
    let task = agent.steer_task("Actually use D5 and token = \"secret-Token99\"");
    assert!(task.contains("Original request:") && task.contains("Steering update from the user"));
    assert!(task.contains("Blink LED") && task.contains("Actually use D5"));
    assert!(!task.contains("Stopped old task"));
    let prompt = agent.prompt(&project, named("uno"), &task, None, false).unwrap();
    assert!(!prompt.contains("misty-Day42") && !prompt.contains("secret-Token99"), "{prompt}");

    // Chat-only mode never leaks an unanswered Agent-mode message into a steered task.
    agent.set_chat_only(true);
    assert_eq!(agent.steer_task("Just explain"), "Just explain");
}

#[test]
fn prompt_hides_standalone_marker_and_disables_esp_adc_check() {
    let project = Project::legacy_divider("esp32c3");
    let prompt = Agent::default().prompt(&project, named("esp32c3"), "review", None, false).unwrap();
    let data: serde_json::Value = serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
    assert_eq!(data["can_run_check"], false);
    assert_eq!(data["simulation_limit"], crate::project::ESP_ADC_SIMULATION_LIMIT);
    assert!(data["project"]["files"].get(crate::project::STANDALONE_ANALOG).is_none());
    assert!(prompt.contains("This saved example is standalone only. Do not request check."));
    assert!(!prompt.contains(crate::project::STANDALONE_ANALOG));
}
