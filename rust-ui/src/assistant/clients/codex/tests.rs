use super::*;

#[test]
fn turn_separates_progress_from_the_structured_reply() {
    let stream = r#"{"type":"thread.started"}
{"type":"turn.started"}
{"type":"item.completed","item":{"type":"reasoning","text":"hidden"}}
{"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":"Checking pin assignments"}}
{"type":"item.completed","item":{"type":"agent_message","phase":"final_answer","text":"{\"summary\":\"µ\"}"}}
{"type":"turn.completed"}
"#;
    for events in [stream.to_owned(), stream.replace(r#""phase":"final_answer","#, "")] {
        let updates = std::sync::Mutex::new(Vec::new());
        let thoughts = std::sync::Mutex::new(String::new());
        let reply = read_turn(events.as_bytes(), &|event| match event {
            Progress::Stage(s) | Progress::Commentary(s) => updates.lock().unwrap().push(s.to_owned()),
            Progress::Thinking(t) => thoughts.lock().unwrap().push_str(t),
            _ => {}
        })
        .unwrap();
        assert_eq!(reply, r#"{"summary":"µ"}"#.as_bytes());
        assert_eq!(thoughts.into_inner().unwrap(), "hidden");
        assert_eq!(
            updates.into_inner().unwrap(),
            ["Session started", "Waiting for Codex", "Thinking", "Checking pin assignments", "Reply received"]
        );
    }
}

#[test]
fn session_notice_before_turn_cannot_supply_a_reply() {
    let stream = r#"{"type":"thread.started"}
{"type":"item.completed","item":{"type":"error","message":"notice"}}
{"type":"turn.started"}
{"type":"item.completed","item":{"type":"agent_message","text":"OK"}}
{"type":"turn.completed"}
"#;
    assert_eq!(read_turn(stream.as_bytes(), &|_| {}).unwrap(), b"OK");
    assert!(read_turn(stream.replace("error", "agent_message").as_bytes(), &|_| {}).is_err());
    assert!(read_turn(stream.replace("turn.completed", "turn.failed").as_bytes(), &|_| {}).is_err());
}

#[test]
fn incomplete_failed_or_oversized_turns_never_return_edits() {
    let prefix = r#"{"type":"turn.started"}
{"type":"item.completed","item":{"type":"agent_message","text":"{}"}}
"#;
    for suffix in [
        "",
        "bad\n",
        r#"{"type":"turn.completed"}"#,
        "{\"type\":\"turn.failed\"}\n",
        "{\"type\":\"turn.completed\"}\n{}\n",
    ] {
        assert!(read_turn(format!("{prefix}{suffix}").as_bytes(), &|_| {}).is_err());
    }
    let commentary = prefix.replace(r#""text""#, r#""phase":"commentary","text""#);
    assert!(read_turn(format!("{commentary}{{\"type\":\"turn.completed\"}}\n").as_bytes(), &|_| {}).is_err());
    assert!(read_turn(vec![b'a'; 1048577].as_slice(), &|_| {}).unwrap_err().to_string().contains("1 MiB"));
}

#[test]
fn accepts_newer_cli_versions() {
    for version in ["0.177.4", "0.177.10", "0.178.0", "0.180.0-beta.1", "1.0.0+build.123", "12.3.4"] {
        assert!(supported(&format!("codex-cli {version}\n")));
    }
    for output in [
        "codex-cli 0.177.3",
        "codex-cli 0.99.99",
        "codex-cli 1.2",
        "codex-cli 0.177.4.5",
        "codex-cli 0.177.4x",
        "codex-cli 1.0.0-",
        "other 1.0.0",
    ] {
        assert!(!supported(output));
    }
}

#[test]
fn selected_model_and_effort_are_fixed_arguments() {
    // Arguments only: launching needs the installed client, which CI lacks.
    let mut cmd = Command::new(CLIENT);
    configure(&mut cmd, Some("gpt-6.2-sol"), Some("high"));
    let args = cmd.get_args().map(|s| s.to_str().unwrap()).collect::<Vec<_>>();
    assert!(args.windows(2).any(|w| w == ["--model", "gpt-6.2-sol"]));
    assert!(args.contains(&"model_reasoning_effort=\"high\""));
    assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
    assert!(args.contains(&"--ignore-user-config"));
    assert!(args.contains(&"--json"));
}

#[test]
fn listed_models_keep_names_efforts_and_the_default() {
    let list = serde_json::json!([
        {"id":"gpt-6-luna","model":"gpt-6-luna","displayName":"GPT-6-Luna","isDefault":true,"hidden":false,
         "defaultReasoningEffort":"max",
         "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"max"}]},
        {"id":"gpt-7-nova","displayName":"Nova preview"},
        {"id":"gpt-secret","hidden":true},
        {"id":"--dangerous"}, {"id":"a b"}, {"id":""}, {"nothing":1}
    ]);
    let models = parse_models(&list).unwrap();
    let shown = |models: &[Model]| {
        models.iter().map(|m| (m.id.clone(), m.display(), m.preferred, m.default_level())).collect::<Vec<_>>()
    };
    let nova = ("gpt-7-nova".to_owned(), "Nova preview".to_owned(), false, None);
    assert_eq!(shown(&models), [("gpt-6-luna".into(), "Luna 6".into(), true, Some("max")), nova.clone()]);
    assert!(models[0].accepts("low") && !models[0].accepts("high"));
    // Without a named default the choice stays with Codex.
    let models = parse_models(&serde_json::json!([list[1]])).unwrap();
    assert_eq!(shown(&models), [(DEFAULT.into(), "Default".into(), true, None), nova]);
    for empty in [serde_json::json!([]), serde_json::json!(null), serde_json::json!([{"id":"-x"}])] {
        assert!(parse_models(&empty).is_err());
    }
}

#[test]
#[ignore = "account: Codex, no prompt"]
fn live_model_list() {
    let models = models(&AtomicBool::default()).unwrap();
    eprintln!("{models:#?}");
    assert!(models.len() > 1);
}

#[test]
#[ignore = "host: Codex package and Landlock"]
fn restricted_client_help() {
    let stop = AtomicBool::default();
    let work = Path::new("/tmp");
    let version = run(command(work).unwrap().arg("--version"), "", &stop, Duration::from_secs(5)).unwrap();
    assert!(supported(&version));
    let mut cmd = command(work).unwrap();
    configure(&mut cmd, Some(MODELS[0]), Some("medium"));
    let help = run(cmd.arg("--help"), "", &stop, Duration::from_secs(5)).unwrap();
    assert!(help.contains("--output-schema"));
    assert!(help.contains("--json"));
}

#[cfg(target_os = "linux")]
#[test]
fn transport_bounds_and_group_cleanup() {
    use std::{os::unix::process::CommandExt, process::Stdio, time::Instant};
    let _books = crate::tests::BOOKS.write().unwrap();
    fn fixture(script: &str) -> Command {
        let mut cmd = Command::new("/usr/bin/python3");
        cmd.args(["-I", "-c", script])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }
    let stop = AtomicBool::default();
    let timeout = Duration::from_secs(3);
    let req = r#"{"id":2,"method":"model/list","params":{"limit":100}}"#;
    for invalid in [r#"{"id":1,"error":{}}"#, r#"{"id":2,"result":{}}"#, r#"{"id":1,"result":{}}"#] {
        assert!(ask(Vec::new(), format!("{invalid}\n").as_bytes(), req).is_err());
    }
    assert!(ask(Vec::new(), vec![b'a'; 262145].as_slice(), req).is_err());
    let mut cmd = fixture("import sys;sys.stderr.write('x'*1000000);sys.stdout.write(sys.stdin.read())");
    assert_eq!(run(&mut cmd, "hello µ", &stop, timeout).unwrap(), "hello µ");
    let mut signed_out = fixture("import sys;sys.stderr.write('private Error: Not logged in');sys.exit(1)");
    let msg = supervise(&mut signed_out, "", &stop, timeout, Some(&|_| {})).unwrap_err().to_string();
    assert!(msg.contains("signed out") && !msg.contains("private"));
    let mut cmd = fixture("print('x'*262145)");
    assert!(run(&mut cmd, "", &stop, timeout).unwrap_err().to_string().contains("256 KiB"));
    let mut cmd = fixture("import os,time;os.fork();time.sleep(10)");
    let start = Instant::now();
    assert!(run(&mut cmd, "", &stop, Duration::from_millis(150)).unwrap_err().to_string().contains("timed out"));
    assert!(start.elapsed() < timeout);
    let mut cmd = fixture("import os,time;time.sleep(10) if os.fork()==0 else print('done')");
    let start = Instant::now();
    assert_eq!(run(&mut cmd, "", &stop, timeout).unwrap(), "done\n");
    assert!(start.elapsed() < timeout);
}
