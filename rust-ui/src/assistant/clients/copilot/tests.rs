use super::{super::stages, *};

#[test]
fn copilot_parses_acp_models_efforts_and_filters_disabled_ones() {
    let server_out = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1","configOptions":["#,
        r#"{"id":"model","category":"model","currentValue":"claude-sonnet-5.6","options":["#,
        r#"{"value":"auto","name":"Auto","_meta":null},"#,
        r#"{"value":"claude-sonnet-5.6","name":"Claude Sonnet 5.6","_meta":{"copilotEnablement":"enabled"}},"#,
        r#"{"value":"gpt-6.3-astra","name":"GPT-6.3 Astra","_meta":{"copilotEnablement":"enabled"}},"#,
        r#"{"value":"claude-disabled","name":"Disabled","_meta":{"copilotEnablement":"disabled"}},"#,
        r#"{"value":"--bad","name":"Bad"}"#,
        r#"]},"#,
        r#"{"id":"reasoning_effort","category":"thought_level","currentValue":"high","options":["#,
        r#"{"value":"low"},{"value":"medium"},{"value":"high"}"#,
        r#"]}]}}"#,
        "\n",
        // Probe for gpt-6.3-astra (auto is skipped, claude-sonnet-5.6 is already current).
        r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"reasoning_effort","currentValue":"medium","options":[{"value":"low"},{"value":"medium"},{"value":"high"},{"value":"xhigh"}]}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
        "\n"
    );
    let mut sent = Vec::new();
    let models = deserialize_models(survey(server_out.as_bytes(), &mut sent, "/tmp/work").unwrap());
    assert_eq!(models.len(), 3);
    assert_eq!(
        (models[0].id.as_str(), models[0].display().as_str(), models[0].default_level()),
        ("auto", "Auto", None)
    );
    assert_eq!(
        (models[1].id.as_str(), models[1].display().as_str(), models[1].preferred, models[1].default_level()),
        ("claude-sonnet-5.6", "Claude Sonnet 5.6", true, Some("high"))
    );
    assert_eq!(
        (models[2].id.as_str(), models[2].display().as_str(), models[2].preferred, models[2].default_level()),
        ("gpt-6.3-astra", "GPT-6.3 Astra", false, Some("medium"))
    );
    assert!(models[2].accepts("xhigh"));
    let sent = String::from_utf8(sent).unwrap();
    assert!(sent.contains(r#""method":"session/close""#), "{sent}");
    assert!(!sent.contains(r#""value":"auto""#), "auto must not be probed for effort: {sent}");

    // Falls back to `models.availableModels` if `configOptions` has an empty model list,
    // and never attaches thinking levels to `auto` even when `auto` is current.
    let fallback = json!({
        "configOptions": [
            {"id": "model", "currentValue": "auto", "options": []},
            {"id": "reasoning_effort", "currentValue": "high", "options": [{"value": "high"}]}
        ],
        "models": {
            "currentModelId": "auto",
            "availableModels": [
                {"modelId": "auto", "name": "Auto"},
                {"modelId": "gpt-6.3-astra", "name": "GPT-6.3 Astra"}
            ]
        }
    });
    let (entries, current) = parse_model_entries(&fallback);
    assert_eq!(current.as_deref(), Some("auto"));
    assert_eq!(entries.len(), 2);
}

#[test]
fn copilot_reports_signed_out_when_session_lists_no_models() {
    let server_out = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s2","configOptions":[{"id":"mode","currentValue":"agent"},{"id":"allow_all","currentValue":"off"}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
        "\n"
    );
    let mut sent = Vec::new();
    let err = survey(server_out.as_bytes(), &mut sent, "/tmp/work").unwrap_err();
    assert_eq!(err.to_string(), SIGNED_OUT);
    assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/close""#));
}

#[test]
fn copilot_streams_stages_declines_permissions_and_returns_final_reply() {
    let server_out = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s3","configOptions":[{"id":"allow_all","currentValue":"off"}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"thinking"}}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"draft"}}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","kind":"execute"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":100,"method":"unknown/request","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"```json\n{\"summary\":\"µ\"}\n```"}}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":5,"result":{"stopReason":"end_turn"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":6,"result":{}}"#,
        "\n"
    );
    let mut sent = Vec::new();
    let (reply, seen) = stages(|report| {
        exchange(
            server_out.as_bytes(),
            &mut sent,
            "/tmp/work",
            Some("claude-sonnet-5.6"),
            Some("medium"),
            "prompt",
            report,
        )
    });
    assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
    assert!(seen.contains(&"Thinking".to_owned()), "{seen:?}");
    assert!(seen.contains(&"Tool request denied".to_owned()), "{seen:?}");
    assert!(seen.contains(&"Writing reply".to_owned()), "{seen:?}");
    let sent: Vec<Value> =
        String::from_utf8(sent).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let has_config = |id: &str, value: &str| {
        sent.iter().any(|m| {
            m["method"] == "session/set_config_option"
                && m["params"]["configId"] == id
                && m["params"]["value"] == value
        })
    };
    assert!(has_config("model", "claude-sonnet-5.6"), "{sent:?}");
    assert!(has_config("reasoning_effort", "medium"), "{sent:?}");
    assert!(sent.iter().any(|m| m["id"] == 99 && m["result"]["outcome"]["optionId"] == "deny"), "{sent:?}");
    assert!(sent.iter().any(|m| m["id"] == 100 && m["error"]["code"] == -32601), "{sent:?}");
    assert!(sent.iter().any(|m| m["method"] == "session/close"), "{sent:?}");
}

#[test]
fn copilot_enforces_manual_permissions_bounds_and_stop_reasons() {
    let prefix = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s4","configOptions":[{"id":"allow_all","currentValue":"on"}]}}"#,
        "\n"
    );
    // Refuses to run if Copilot refuses to disable allow_all or omits permissions on update.
    for bad_reply in [
        r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"allow_all","currentValue":"on"}]}}"#,
        r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
    ] {
        let bad_perm = format!("{prefix}{bad_reply}\n{}\n", r#"{"jsonrpc":"2.0","id":4,"result":{}}"#);
        let mut sent = Vec::new();
        let err = exchange(bad_perm.as_bytes(), &mut sent, "/tmp", None, None, "p", &|_| {}).unwrap_err();
        assert!(err.to_string().contains("manual permission mode"), "{err}");
        assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/close""#));
    }

    // 256 KiB reply cap cancels the in-flight prompt, ignores trailing chunks, and closes session.
    let ok_prefix = concat!(
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s5","configOptions":[{"id":"allow_all","currentValue":"off"}]}}"#,
        "\n"
    );
    let huge = "a".repeat(REPLY + 1);
    let overflow = format!(
        "{ok_prefix}{}\n{}\n{}\n",
        json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":huge}}}}),
        json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"tail"}}}}),
        r#"{"jsonrpc":"2.0","id":4,"result":{}}"#
    );
    let mut sent = Vec::new();
    let err = exchange(overflow.as_bytes(), &mut sent, "/tmp", None, None, "p", &|_| {}).unwrap_err();
    assert!(err.to_string().contains("256 KiB"), "{err}");
    let sent = String::from_utf8(sent).unwrap();
    assert!(sent.contains(r#""method":"session/cancel""#), "{sent}");
    assert!(sent.contains(r#""method":"session/close""#), "{sent}");

    for (reason, expected) in
        [("max_tokens", "output limit"), ("refusal", "declined"), ("end_turn", "without an answer")]
    {
        let wire = format!(
            "{ok_prefix}{}\n{}\n",
            json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":reason}}),
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#
        );
        let mut sent = Vec::new();
        let err = exchange(wire.as_bytes(), &mut sent, "/tmp", None, None, "p", &|_| {}).unwrap_err();
        assert!(err.to_string().contains(expected), "{reason}: {err}");
        assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/close""#));
    }

    // Auth errors map to SIGNED_OUT and host paths are hidden.
    assert_eq!(failed(json!({"code":-32000,"message":"Authentication required"})).to_string(), SIGNED_OUT);
    let private = failed(json!({"code":-32603,"message":"cannot open /home/me/.copilot"}));
    assert!(!private.to_string().contains("/home/"), "{private}");
}

#[test]
#[ignore = "account: GitHub Copilot, no prompt"]
fn live_copilot_lists_models() {
    let models = models(&AtomicBool::default()).unwrap();
    eprintln!(
        "{:?}",
        models.iter().map(|m| (m.id.as_str(), m.display(), m.preferred, m.default_level())).collect::<Vec<_>>()
    );
    assert!(!models.is_empty());
}
