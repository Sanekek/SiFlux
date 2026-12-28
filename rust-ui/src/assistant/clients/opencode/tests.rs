use super::{super::stages, *};

#[test]
fn opencode_parses_acp_models_efforts_and_filters_disallowed_ones() {
    let server_out = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_1","configOptions":["#,
        r#"{"id":"model","category":"model","currentValue":"opencode/deepseek-v4.1-flash-free","options":["#,
        r#"{"value":"opencode/big-pickle","name":"OpenCode / Big Pickle"},"#,
        r#"{"value":"opencode/deepseek-v4.1-flash-free","name":"OpenCode / DeepSeek V4.1 Flash Free"},"#,
        r#"{"value":"ollama/qwen3.5:9b","name":"Ollama / Qwen 3.5 9B"},"#,
        r#"{"value":"claude-code/opus","name":"Claude / Opus"},"#,
        r#"{"value":"-x/y","name":"Bad"},"#,
        r#"{"value":"openai/text-embedding-3","name":"Embed"},"#,
        r#"{"value":"opencode/big-pickle","name":"OpenCode / Big Pickle"}"#,
        r#"]},"#,
        r#"{"id":"effort","category":"thought_level","currentValue":"default","options":["#,
        r#"{"value":"low","name":"Low"},{"value":"high","name":"High"},{"value":"max","name":"Max"},{"value":"default","name":"Default"}"#,
        r#"]}]}}"#,
        "\n",
        // Model 1: big-pickle has no effort option.
        r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"model","options":[]}]}}"#,
        "\n",
        // Model 3: ollama/qwen3.5:9b supports medium and high, defaulting to medium.
        r#"{"jsonrpc":"2.0","id":4,"result":{"configOptions":[{"id":"effort","currentValue":"medium","options":[{"value":"low"},{"value":"medium"},{"value":"high"}]}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":5,"result":{}}"#,
        "\n"
    );
    let mut sent = Vec::new();
    let models = deserialize_models(survey(server_out.as_bytes(), &mut sent, "/tmp/work").unwrap());
    assert_eq!(models.len(), 3);
    assert_eq!(
        (models[0].id.as_str(), models[0].display().as_str(), models[0].preferred),
        ("opencode/big-pickle", "Big Pickle", false)
    );
    assert_eq!(models[0].default_level(), None);
    assert_eq!(
        (models[1].id.as_str(), models[1].display().as_str(), models[1].preferred, models[1].default_level()),
        ("opencode/deepseek-v4.1-flash-free", "DeepSeek V4.1 Flash Free", true, Some("high"))
    );
    assert!(models[1].accepts("low") && models[1].accepts("max") && !models[1].accepts("medium"));
    assert_eq!(
        (models[2].id.as_str(), models[2].display().as_str(), models[2].default_level()),
        ("ollama/qwen3.5:9b", "Ollama / Qwen 3.5 9B", Some("medium"))
    );
    let sent = String::from_utf8(sent).unwrap();
    assert!(sent.contains(r#""method":"session/delete""#), "{sent}");
    assert!(instructions("Do it", true).contains("All project files are already included above"));
    assert!(instructions("Do it", true).contains("Return only one JSON object"));
}

#[test]
fn opencode_survey_caps_effort_probes_for_large_catalogs() {
    let count = EFFORT_PROBES + 10;
    let options: Vec<Value> =
        (0..count).map(|i| json!({"value": format!("provider/model-{i}"), "name": format!("M{i}")})).collect();
    let mut lines = vec![
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#.to_owned(),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "sessionId": "ses_big",
                "configOptions": [{"id": "model", "options": options}]
            }
        })
        .to_string(),
    ];
    for id in 3..=(2 + EFFORT_PROBES) {
        lines.push(json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":[]}}).to_string());
    }
    lines.push(json!({"jsonrpc":"2.0","id":3 + EFFORT_PROBES,"result":{}}).to_string());
    let wire = lines.join("\n") + "\n";
    let mut sent = Vec::new();
    let models = deserialize_models(survey(wire.as_bytes(), &mut sent, "/tmp/work").unwrap());
    assert_eq!(models.len(), count);
    let probes =
        String::from_utf8(sent).unwrap().lines().filter(|l| l.contains(r#""session/set_config_option""#)).count();
    assert_eq!(probes, EFFORT_PROBES);
}

#[test]
fn opencode_acp_streams_stages_declines_permissions_and_returns_final_reply() {
    let server_out = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_9"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"mode","currentValue":"siflux"}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":5,"result":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"reading /tmp/work/sketch.ino"}}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"checking file"}}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","kind":"read"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":100,"method":"session/request_permission","params":{"options":[{"kind":"reject_once"}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":101,"method":"unknown/request","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"```json\n{\"summary\":"}}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"\"µ\"}\n```"}}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"end_turn"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":7,"result":{}}"#,
        "\n"
    );
    let mut sent = Vec::new();
    let (reply, seen) = stages(|report| {
        exchange(
            server_out.as_bytes(),
            &mut sent,
            "/tmp/work",
            "opencode/deepseek-v4.1-flash-free",
            Some("low"),
            "prompt",
            report,
        )
    });
    assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
    assert!(seen.contains(&"Thinking".to_owned()), "{seen:?}");
    assert!(seen.contains(&"Reading project".to_owned()), "{seen:?}");
    assert!(seen.contains(&"Tool request denied".to_owned()), "{seen:?}");
    assert!(seen.contains(&"Writing reply".to_owned()), "{seen:?}");
    // Verify live thinking strips private temp paths and live reply streams only final JSON summary.
    let (thought, live) = (std::sync::Mutex::new(String::new()), std::sync::Mutex::new(String::new()));
    let _ = exchange(
        server_out.as_bytes(),
        Vec::new(),
        "/tmp/work",
        "opencode/deepseek-v4.1-flash-free",
        Some("low"),
        "prompt",
        &|event| match event {
            Progress::Thinking(t) => thought.lock().unwrap().push_str(t),
            Progress::Reply(r) => live.lock().unwrap().push_str(r),
            Progress::ResetReply => live.lock().unwrap().clear(),
            _ => {}
        },
    )
    .unwrap();
    assert_eq!(thought.into_inner().unwrap(), "reading sketch.ino");
    assert_eq!(live.into_inner().unwrap(), "µ");
    let sent: Vec<Value> =
        String::from_utf8(sent).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let has_config = |id: &str, value: &str| {
        sent.iter().any(|m| {
            m["method"] == "session/set_config_option"
                && m["params"]["configId"] == id
                && m["params"]["value"] == value
        })
    };
    assert!(has_config("mode", "siflux"), "{sent:?}");
    assert!(has_config("model", "opencode/deepseek-v4.1-flash-free"), "{sent:?}");
    assert!(has_config("effort", "low"), "{sent:?}");
    assert!(sent.iter().any(|m| m["id"] == 99 && m["result"]["outcome"]["optionId"] == "deny"), "{sent:?}");
    assert!(sent.iter().any(|m| m["id"] == 100 && m["result"]["outcome"]["outcome"] == "cancelled"), "{sent:?}");
    assert!(sent.iter().any(|m| m["id"] == 101 && m["error"]["code"] == -32601), "{sent:?}");
    assert!(sent.iter().any(|m| m["method"] == "session/delete"), "{sent:?}");
}

#[test]
fn opencode_acp_enforces_mode_bounds_stop_reasons_and_deletes_on_error() {
    let prefix = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_err"}}"#,
        "\n"
    );
    // Silent fallback from siflux to build is refused and session is deleted.
    let fallback = format!(
        "{prefix}{}\n{}\n",
        r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"mode","currentValue":"build"}]}}"#,
        r#"{"jsonrpc":"2.0","id":4,"result":{}}"#
    );
    let mut sent = Vec::new();
    let err = exchange(fallback.as_bytes(), &mut sent, "/tmp", "opencode/m", None, "p", &|_| {}).unwrap_err();
    assert!(err.to_string().contains("read-only agent mode"), "{err}");
    assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/delete""#));

    // 256 KiB reply cap aborts prompt, ignores trailing chunks during delete, and still deletes session.
    let huge = "a".repeat(REPLY + 1);
    let overflow = format!(
        "{prefix}{}\n{}\n{}\n{}\n{}\n",
        r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
        json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":huge}}}}),
        json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"trailing"}}}}),
        r#"{"jsonrpc":"2.0","id":6,"result":{}}"#
    );
    let mut sent = Vec::new();
    let err = exchange(overflow.as_bytes(), &mut sent, "/tmp", "opencode/m", None, "p", &|_| {}).unwrap_err();
    assert!(err.to_string().contains("256 KiB"), "{err}");
    assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/delete""#));

    for (reason, expected) in
        [("max_tokens", "output limit"), ("refusal", "declined"), ("end_turn", "without an answer")]
    {
        let wire = format!(
            "{prefix}{}\n{}\n{}\n{}\n",
            r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
            json!({"jsonrpc":"2.0","id":5,"result":{"stopReason":reason}}),
            r#"{"jsonrpc":"2.0","id":6,"result":{}}"#
        );
        let mut sent = Vec::new();
        let err = exchange(wire.as_bytes(), &mut sent, "/tmp", "opencode/m", None, "p", &|_| {}).unwrap_err();
        assert!(err.to_string().contains(expected), "{reason}: {err}");
        assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/delete""#));
    }
}

#[test]
fn opencode_acp_errors_hide_host_paths_and_explain_free_limit() {
    let limit = failed(json!({"code":-32000,"message":"Limit hit","data":{"errorName":"provider.free-limit"}}));
    assert!(limit.to_string().contains("free usage limit was reached"), "{limit}");

    let private = failed(json!({"code":-32000,"message":"cannot read /home/me/.config"}));
    assert!(!private.to_string().contains("/home/"), "{private}");

    let plain = failed(json!({"code":-32000,"message":"Model not found"}));
    assert_eq!(plain.to_string(), "OpenCode: Model not found");
}

#[test]
fn opencode_agent_may_only_read_its_directory() {
    let config: Value = serde_json::from_str(CONFIG).unwrap();
    let rules = config["agent"]["siflux"]["permission"].as_object().unwrap();
    assert_eq!(rules.len(), 6);
    // OpenCode applies the last matching rule, so the catch-all deny must come first.
    let rules_text = &CONFIG[CONFIG.find("\"permission\"").unwrap()..];
    assert!(rules_text.starts_with(r#""permission":{"*":"deny","#), "{rules_text}");
    for (key, effect) in rules {
        let expected = if ["read", "glob", "grep", "list"].contains(&key.as_str()) { "allow" } else { "deny" };
        assert_eq!(effect, expected, "{key}");
    }
    assert_eq!(config["lsp"], false);
}

#[cfg(target_os = "linux")]
#[test]
fn opencode_sees_only_the_files_the_prompt_shares() {
    let files = serde_json::json!({"project":{"files":{
        "sketch.ino": "void loop() {}", "timing.h": "#pragma once", "AGENTS.md": "rules",
        "../escape.h": "x", ".hidden": "x", "dir/nested.h": "x"}}});
    let prompt = format!("You are SiFlux.\n{files}");
    sandbox::workspace(|work| {
        mirror(&prompt, work)?;
        let mut names =
            fs::read_dir(work)?.map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["AGENTS.md", "sketch.ino", "timing.h"]);
        assert_eq!(fs::read_to_string(work.join("timing.h"))?, "#pragma once");
        // Chat only shares no project, so nothing is copied.
        let empty = work.join("chat");
        fs::create_dir(&empty)?;
        mirror("Chat only.\n{\"history\":[],\"request\":\"hi\"}", &empty)?;
        assert_eq!(fs::read_dir(&empty)?.count(), 0);
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "account: one small OpenCode prompt"]
fn live_opencode_returns_a_schema_reply() {
    let model = std::env::var("SIFLUX_OPENCODE_MODEL").unwrap_or_else(|_| "opencode/big-pickle".into());
    let stop = AtomicBool::default();
    let (reply, seen) = stages(|report| {
        request("Say hello in summary. Make no edits.", &model, None, false, &stop, report)
            .map(String::into_bytes)
            .map_err(|e| io::Error::other(e.to_string()))
    });
    eprintln!("stages {seen:?}");
    let reply: Value = serde_json::from_str(&reply.unwrap()).unwrap();
    assert!(reply["summary"].is_string(), "{reply}");
}
