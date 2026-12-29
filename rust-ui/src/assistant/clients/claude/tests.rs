use super::{super::stages, *};
use std::sync::Mutex;

#[test]
fn claude_code_accepts_only_the_users_own_sign_in() {
    assert!(sign_in(br#"{"loggedIn":true,"authMethod":"api_key"}"#).is_ok());
    assert!(sign_in(br#"{"loggedIn":true,"authMethod":"claude.ai","email":"private"}"#).is_ok());
    for (status, expected) in [
        (r#"{"loggedIn":true,"authMethod":"oauth_token","email":"private"}"#, "token"),
        (r#"{"loggedIn":false,"authMethod":"none"}"#, "signed out"),
        (r#"{"loggedIn":true,"authMethod":"future"}"#, "Unsupported Claude Code sign-in (future)"),
        (r#"{"loggedIn":true}"#, "(unknown)"),
        ("not json", "Cannot read"),
    ] {
        let message = sign_in(status.as_bytes()).unwrap_err().to_string();
        assert!(message.contains(expected) && !message.contains("private"), "{message}");
    }
}

#[test]
fn claude_code_runs_without_tools_settings_or_sessions() {
    let mut cmd = Command::new("/bin/false");
    configure(&mut cmd, Some("opus"), Some("high"), true);
    let args = cmd.get_args().map(|a| a.to_str().unwrap()).collect::<Vec<_>>();
    for pair in [["--tools", ""], ["--model", "opus"], ["--effort", "high"], ["--permission-mode", "dontAsk"]] {
        assert!(args.windows(2).any(|w| w == pair), "{pair:?}");
    }
    for flag in [
        "--include-partial-messages",
        "--strict-mcp-config",
        "--restricted",
        "--safe-mode",
        "--no-session-persistence",
        "-p",
    ] {
        assert!(args.contains(&flag), "{flag}");
    }
    let schema = args[args.iter().position(|a| *a == "--json-schema").unwrap() + 1];
    let _: Value = serde_json::from_str(schema).unwrap();
    let mut cmd = Command::new("/bin/false");
    configure(&mut cmd, None, None, false);
    assert!(!cmd.get_args().any(|a| a == "--model" || a == "--effort"));
}

#[test]
fn claude_code_reply_comes_only_from_structured_output() {
    let stream = r#"{"type":"system","subtype":"init","tools":["StructuredOutput"]}
{"type":"assistant","message":{"content":[{"type":"thinking","thinking":""},{"type":"text","text":"Checking pins"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","name":"StructuredOutput","input":{"summary":"µ"}}]}}
{"type":"result","subtype":"success","is_error":false,"result":"ignored","structured_output":{"summary":"µ"}}
"#;
    let (reply, seen) = stages(|report| read_turn(stream.as_bytes(), report));
    assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
    assert_eq!(seen, ["Session started", "Thinking", "Writing reply", "Reply received"]);
    let missing = stream.replace(r#","structured_output":{"summary":"µ"}"#, "");
    let error = read_turn(missing.as_bytes(), &|_| {}).unwrap_err().to_string();
    assert!(error.contains("without a structured reply"));
    let signed_out = r#"{"type":"result","is_error":true,"api_error":"no_credential","result":"Not logged in"}"#;
    assert!(read_turn(signed_out.as_bytes(), &|_| {}).unwrap_err().to_string().contains("signed out"));
    let private = r#"{"type":"result","is_error":true,"result":"denied for /home/me/key"}"#;
    let error = read_turn(private.as_bytes(), &|_| {}).unwrap_err().to_string();
    assert!(!error.contains("/home/") && error.contains("failed"));
    let limit = r#"{"type":"result","is_error":true,"result":"Rate limited"}"#;
    assert_eq!(read_turn(limit.as_bytes(), &|_| {}).unwrap_err().to_string(), "Claude Code: Rate limited");
    for bad in ["", "{\"type\":\"system\"}\n", "not json\n"] {
        assert!(read_turn(bad.as_bytes(), &|_| {}).is_err());
    }
    let flood = format!("{}\n", " ".repeat(STREAM as usize + 1));
    assert!(read_turn(flood.as_bytes(), &|_| {}).unwrap_err().to_string().contains("16 MiB"));
}

#[test]
fn claude_code_streams_partial_thinking_and_structured_summary() {
    let stream = concat!(
        r#"{"type":"system","subtype":"init"}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Checking "}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"pins"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"StructuredOutput"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"summary\":\"All "}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"good!\"}"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1}}"#,
        "\n",
        r#"{"type":"result","subtype":"success","is_error":false,"structured_output":{"summary":"All good!"}}"#,
        "\n",
    );
    let thinking = Mutex::new(String::new());
    let reply = Mutex::new(String::new());
    let out = read_turn(stream.as_bytes(), &|event| match event {
        Progress::Thinking(t) => thinking.lock().unwrap().push_str(t),
        Progress::Reply(r) => reply.lock().unwrap().push_str(r),
        Progress::ResetReply => reply.lock().unwrap().clear(),
        _ => {}
    })
    .unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), r#"{"summary":"All good!"}"#);
    assert_eq!(thinking.into_inner().unwrap(), "Checking pins");
    assert_eq!(reply.into_inner().unwrap(), "All good!");

    // api_retry resets prior partial thinking and reply so retried output never concatenates.
    let retried = concat!(
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"stale"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"StructuredOutput"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"summary\":\"stale"}}}"#,
        "\n",
        r#"{"type":"system","subtype":"api_retry"}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"fresh"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"StructuredOutput"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"summary\":\"ok\"}"}}}"#,
        "\n",
        r#"{"type":"result","subtype":"success","is_error":false,"structured_output":{"summary":"ok"}}"#,
        "\n",
    );
    let thinking = Mutex::new(String::new());
    let reply = Mutex::new(String::new());
    read_turn(retried.as_bytes(), &|event| match event {
        Progress::Thinking(t) => thinking.lock().unwrap().push_str(t),
        Progress::Reply(r) => reply.lock().unwrap().push_str(r),
        Progress::ResetReply => reply.lock().unwrap().clear(),
        Progress::ResetStream => {
            thinking.lock().unwrap().clear();
            reply.lock().unwrap().clear();
        }
        _ => {}
    })
    .unwrap();
    assert_eq!(thinking.into_inner().unwrap(), "fresh");
    assert_eq!(reply.into_inner().unwrap(), "ok");
}

#[test]
fn claude_code_lists_its_models_without_a_prompt() {
    let stream = concat!(
        r#"{"type":"system","subtype":"notice"}"#,
        "\n",
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"models","response":{"account":{"email":"private"},"models":[{"value":"default","displayName":"Default (recommended)","supportedEffortLevels":["low","max"]},{"value":"opus","resolvedModel":"claude-opus-9-1","displayName":"Opus","supportedEffortLevels":["low"]},{"value":"claude-old","displayName":"Old\u0007"},{"value":"--bad"}]}}}"#,
        "\n",
    );
    let list = read_models(stream.as_bytes()).unwrap();
    assert!(!String::from_utf8_lossy(&list).contains("private"));
    let models = parse_models(&serde_json::from_slice(&list).unwrap()).unwrap();
    let shown = models.iter().map(|m| (m.id.as_str(), m.display())).collect::<Vec<_>>();
    assert_eq!(
        shown,
        [
            (DEFAULT, "Default".into()),
            ("opus", "Opus 9.1".into()),
            ("claude-old", "claude-old".into()),
            ("claude-opus-5-5", "Opus 5.5".into()),
            ("claude-sonnet-5-5", "Sonnet 5.5".into())
        ]
    );
    assert_eq!(models.iter().filter(|m| m.preferred).count(), 1);
    assert_eq!(
        models.iter().map(Model::default_level).collect::<Vec<_>>()[..4],
        [None, Some("low"), None, Some("medium")]
    );
    // The model behind the default is preselected, listed or not.
    let named = |default: &str| {
        let list = serde_json::json!([
            {"value":"default","resolvedModel":default,"supportedEffortLevels":["low","high"]},
            {"value":"sonnet","resolvedModel":"claude-sonnet-9","supportedEffortLevels":["max"]},
            {"value":"opus","resolvedModel":"claude-opus-9-1","supportedEffortLevels":["low"]}
        ]);
        let models = parse_models(&list).unwrap();
        assert!(models.iter().all(|m| m.display() != "Default"));
        let mut preferred = models.into_iter().filter(|m| m.preferred);
        let model = preferred.next().unwrap();
        assert!(preferred.next().is_none());
        (model.id.clone(), model.display(), model.default_level())
    };
    assert_eq!(named("claude-opus-9-1"), ("opus".into(), "Opus 9.1".into(), Some("low")));
    assert_eq!(named("claude-fable-9"), ("claude-fable-9".into(), "Fable 9".into(), Some("high")));
    for bad in ["", "{\"type\":\"system\"}\n", "nope\n"] {
        assert!(read_models(bad.as_bytes()).is_err(), "{bad}");
    }
    assert!(parse_models(&Value::Null).is_err());
}

#[test]
fn claude_code_reads_usage_from_control_response() {
    let stream = concat!(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"init","response":{}}}"#,
        "\n",
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"usage","response":{"subscription_type":"pro","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":45,"resets_at":"2026-12-25T17:50:00+00:00"}}}}}"#,
        "\n",
    );
    let raw = read_usage(stream.as_bytes()).unwrap();
    let data: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(data["subscription_type"], "pro");
    assert_eq!(data["rate_limits"]["five_hour"]["utilization"], 45);
    let err_stream = r#"{"type":"control_response","response":{"subtype":"error","request_id":"usage","error":"Not logged in"}}"#;
    assert!(read_usage(err_stream.as_bytes()).unwrap_err().to_string().contains("Not logged in"));
    assert!(read_usage("".as_bytes()).is_err());
}

#[test]
#[ignore = "account: Claude Code, no prompt"]
fn live_claude_code_model_list() {
    let models = models(&AtomicBool::default()).unwrap();
    eprintln!("{models:#?}");
    assert!(models.len() > 1);
}

#[test]
#[ignore = "account: one small Claude Code prompt"]
fn live_claude_code_returns_a_schema_reply() {
    let stop = AtomicBool::default();
    let (seen, result) = {
        let seen = Mutex::new(Vec::new());
        let result = request("Say hello in summary. Make no edits.", None, None, false, &stop, &|event| {
            if let Progress::Stage(text) | Progress::Commentary(text) = event {
                seen.lock().unwrap().push(text.to_owned());
            }
        });
        (seen.into_inner().unwrap(), result.map_err(|e| e.to_string()))
    };
    eprintln!("stages {seen:?} result {result:?}");
    assert!(serde_json::from_str::<Value>(&result.unwrap()).unwrap()["summary"].is_string());
}
