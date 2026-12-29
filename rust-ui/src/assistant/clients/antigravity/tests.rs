use super::*;
use std::sync::Mutex;

#[test]
fn a_new_conversation_names_models_levels_and_defaults() {
    let entries = [
        ("gemini-helium-high", "Gemini Helium (High)"),
        ("gemini-helium-xhigh", "Gemini Helium (XHigh)"),
        ("gemini-4-carbon-medium", "Gemini Carbon (Medium)"),
        ("gemini-4-carbon-low", "Gemini Carbon (Low)"),
        ("orchestrator", "Orchestrator (Carbon)"),
        ("plain-high", "Plain High"),
        ("--bad", "Bad"),
    ];
    let entries = entries.map(|(id, name)| json!({"modelId":id,"name":name}));
    let shown = |current: &str| {
        let models = parse_models(&json!({"availableModels":entries,"currentModelId":current}));
        models.iter().map(|m| (m.display(), m.preferred, m.default_level())).collect::<Vec<_>>()
    };
    let model = |name: &str, preferred, level| (name.to_owned(), preferred, level);
    // Its level also applies to other models that accept it.
    assert_eq!(
        shown("gemini-helium-high"),
        [
            model("Gemini Helium", true, Some("high")),
            model("Gemini Carbon", false, Some("medium")),
            model("Orchestrator (Carbon)", false, None),
            model("Plain High", false, None),
        ]
    );
    assert_eq!(shown("gemini-4-carbon-low")[1], model("Gemini Carbon", true, Some("low")));
    assert_eq!(shown("orchestrator")[2], model("Orchestrator (Carbon)", true, None));
    assert_eq!(shown("gone")[0], model("Default", true, None));
    assert!(parse_models(&Value::Null).is_empty());
}

#[test]
fn listing_models_sends_no_message() {
    let new = r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-1","models":{"currentModelId":"m"}}}"#;
    let mut sent = Vec::new();
    let result = survey([OK[0], new, OK[2]].join("\n").as_bytes(), &mut sent, "/work").unwrap();
    assert_eq!(result["models"]["currentModelId"], "m");
    let sent = String::from_utf8(sent).unwrap();
    let sent = sent.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["method"].clone());
    assert_eq!(sent.collect::<Vec<_>>(), ["initialize", "session/new", "session/close"]);
    let denied = r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}"#;
    let error = survey([OK[0], denied].join("\n").as_bytes(), Vec::new(), "/work").unwrap_err();
    assert!(error.to_string().contains("agy login"), "{error}");
}

#[test]
fn only_one_named_conversation_is_ever_cleaned() {
    assert!(conversation("1f131457-7f02-4d73-8507-751766d35af0"));
    for id in
        ["", "all", "--older-than", "1f131457-7f02-4d73-8507-751766d35af", "--keep-recent=0000000000000000000000"]
    {
        assert!(!conversation(id), "{id}");
    }
}

fn turn<'a>(resume: Option<&'a str>) -> Turn<'a> {
    Turn {
        cwd: "/work",
        resume,
        model: Some("gemini-helium"),
        effort: Some("low"),
        intro: Some("INTRO"),
        note: "NOTE ",
        request: "Blink faster",
    }
}

/// Plays recorded server lines and returns the outcome, the stages and what SiFlux sent.
fn play(turn: &Turn<'_>, lines: &[&str]) -> (io::Result<Value>, Vec<String>, Vec<Value>) {
    let (seen, mut sent) = (Mutex::new(Vec::new()), Vec::new());
    let result = exchange(lines.join("\n").as_bytes(), &mut sent, turn, &|event| {
        if let Progress::Stage(text) | Progress::Commentary(text) = event {
            seen.lock().unwrap().push(text.to_owned());
        }
    });
    let sent = String::from_utf8(sent).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (result.map(|b| serde_json::from_slice(&b).unwrap()), seen.into_inner().unwrap(), sent)
}

const OK: [&str; 7] = [
    r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
    r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-1"}}"#,
    r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
    r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
    r#"{"jsonrpc":"2.0","id":5,"result":{}}"#,
    r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"end_turn"}}"#,
    r#"{"jsonrpc":"2.0","id":7,"result":{}}"#,
];

#[test]
fn a_turn_keeps_the_final_text_and_declines_other_actions() {
    let mut lines = OK.to_vec();
    lines.splice(
        5..5,
        [
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hidden"}}}}"#,
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Looking first."}}}}"#,
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"1","kind":"edit"}}}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"session/request_permission","params":{"options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"never","kind":"reject_always"},{"optionId":"no","kind":"reject_once"}]}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"fs/read_text_file","params":{"path":"/etc/passwd"}}"#,
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done "}}}}"#,
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"now.\n"}}}}"#,
        ],
    );
    let (result, seen, sent) = play(&turn(None), &lines);
    assert_eq!(result.unwrap(), json!({"session":"s-1","text":"Done now."}));
    assert!(["Thinking", "Looking first.", "Editing files"].iter().all(|s| seen.iter().any(|x| x == s)));
    assert!(!seen.iter().any(|s| s.contains("hidden")));

    // Verify live thinking and reply chunks stream cleanly and reset after tool calls,
    // without leaking the private temp-directory prefix.
    let (thinking, reply) = (Mutex::new(String::new()), Mutex::new(String::new()));
    let _ = exchange(lines.join("\n").as_bytes(), Vec::new(), &turn(None), &|event| match event {
        Progress::Thinking(t) => thinking.lock().unwrap().push_str(t),
        Progress::Reply(r) => reply.lock().unwrap().push_str(r),
        Progress::ResetReply => reply.lock().unwrap().clear(),
        _ => {}
    })
    .unwrap();
    assert_eq!(thinking.into_inner().unwrap(), "hidden");
    assert_eq!(reply.into_inner().unwrap(), "Done now.\n");
    let root = Path::new("/tmp/siflux-chat-x/project");
    assert_eq!(live_sanitized("See /tmp/siflux-chat-x/pro", root), "See ");
    assert_eq!(live_sanitized("See [a.h](file:///tmp/siflux-chat-x/project/a.h", root), "See ");
    assert_eq!(live_sanitized("See [a.h](file:///tmp/siflux-chat-x/project/a.h)", root), "See a.h");
    let mut s = SanitizedStream::new(root);
    let mut streamed = String::new();
    s.push("Check [timing.h](file:///tmp/siflux-chat-x/project/tim", |t| streamed.push_str(t));
    assert_eq!(streamed, "Check ");
    s.push("ing.h) and f", |t| streamed.push_str(t));
    assert_eq!(streamed, "Check timing.h and ");
    s.flush(|t| streamed.push_str(t));
    assert_eq!(streamed, "Check timing.h and f");
    let methods: Vec<_> = sent.iter().filter_map(|m| m["method"].as_str()).collect();
    let option = "session/set_config_option";
    assert_eq!(methods, ["initialize", "session/new", option, option, option, "session/prompt", "session/close"]);
    assert_eq!(sent[0]["params"]["clientInfo"]["name"], "siflux");
    assert_eq!(sent[2]["params"]["value"], "accept-edits");
    assert_eq!(sent[5]["params"]["prompt"][0]["text"], "INTRO\n\nBlink faster");
    assert_eq!(sent[6]["result"]["outcome"], json!({"outcome":"selected","optionId":"no"}));
    assert_eq!(sent[7]["error"]["code"], -32601);
}

#[test]
fn later_turns_resume_the_conversation_or_start_again() {
    let (result, _, sent) = play(&turn(Some("s-0")), &OK);
    assert_eq!(result.unwrap()["session"], "s-0");
    assert_eq!(sent[1]["method"], "session/resume");
    assert_eq!(sent[5]["params"]["prompt"][0]["text"], "NOTE Blink faster");
    let mut lines = vec![OK[0], r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"Failed"}}"#];
    let shifted: Vec<_> =
        (1..7).map(|i| OK[i].replace(&format!("\"id\":{}", i + 1), &format!("\"id\":{}", i + 2))).collect();
    lines.extend(shifted.iter().map(String::as_str));
    let (result, _, sent) = play(&turn(Some("gone")), &lines);
    assert_eq!(result.unwrap()["session"], "s-1");
    assert!(sent[6]["params"]["prompt"][0]["text"].as_str().unwrap().starts_with("INTRO"));
    let (result, _, sent) = play(&Turn { intro: None, ..turn(Some("gone")) }, &lines);
    assert!(result.unwrap_err().to_string().contains("lost") && sent.len() == 2);
}

#[test]
fn failures_return_no_reply() {
    for (line, expected) in [
        (r#"{"jsonrpc":"2.0","id":6,"error":{"code":-32000,"message":"Authentication required"}}"#, "agy login"),
        (
            r#"{"jsonrpc":"2.0","id":6,"error":{"code":-32603,"message":"Quota reached"}}"#,
            "Antigravity: Quota reached",
        ),
        (r#"{"jsonrpc":"2.0","id":6,"error":{"code":-32603,"message":"at /home/me/x"}}"#, "reported an error"),
        (r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"refusal"}}"#, "declined"),
        (r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"max_tokens"}}"#, "limit"),
        (r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"cancelled"}}"#, "before finishing"),
        ("not json", "invalid Antigravity"),
        ("", "invalid Antigravity"),
    ] {
        let mut lines = OK.to_vec();
        lines[5] = line;
        if line.is_empty() {
            lines.truncate(5);
        }
        let error = play(&turn(None), &lines).0.unwrap_err().to_string();
        assert!(error.contains(expected), "{line}: {error}");
    }
}

#[test]
fn links_into_the_private_copy_become_names() {
    let project = Path::new("/tmp/siflux-chat-x/project");
    for (text, expected) in [
        ("In [timing.h](file:///tmp/siflux-chat-x/project/timing.h#L2) and `a`.", "In timing.h and `a`."),
        ("[`a.h`](/tmp/siflux-chat-x/project/a.h), [b](https://x.y/b)", "`a.h`, [b](https://x.y/b)"),
        ("See /tmp/siflux-chat-x/project/a.h and a[0](1)", "See a.h and a[0](1)"),
        ("broken [a](file:///tmp/siflux-chat-x/project/a", "broken [a](a"),
    ] {
        assert_eq!(local_names(text, project), expected);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn edited_copies_become_one_reviewed_reply() {
    let data = json!({"request":"x","history":[["You","hi"]],"board":"uno","project":{"name":"P","files":{
        "P.ino":"void setup() {}\n","AGENTS.md":"rules\n","odd name.h":"#define A\n"}}});
    let prompt = format!("guidance\n{data}");
    sandbox::workspace(|work| {
        let project = work.join("project");
        fs::create_dir(&project)?;
        assert_eq!(stage(&prompt, &data, &project, true)?, ["AGENTS.md", "P.ino"]);
        let context: Value = serde_json::from_str(&left(&project.join(CONTEXT)).unwrap())?;
        assert!(context.get("request").is_none() && context["history"].is_array());
        assert_eq!(context["project"]["files"], json!({"odd name.h":"#define A\n"}));
        // Nothing changed: an ordinary answer.
        let reply: Value = serde_json::from_str(&collect(&data, &project, "Hello!")?)?;
        assert_eq!(
            (&reply["summary"], &reply["files"], &reply["action"]),
            (&json!("Hello!"), &json!([]), &json!("none"))
        );
        assert!(collect(&data, &project, " ").is_err());
        // Editing only AGENTS.md (non-firmware) with an empty summary still succeeds without triggering build.
        fs::write(project.join("AGENTS.md"), "only rules\n")?;
        let docs_only: Value = serde_json::from_str(&collect(&data, &project, " ")?)?;
        assert_eq!(docs_only["summary"], "Updated the project.");
        assert_eq!(docs_only["action"], "none");
        assert_eq!(docs_only["files"], json!([{"name":"AGENTS.md","text":"only rules\n"}]));

        // User project files named siflux-changes.json or siflux-context.json are never mirrored to disk,
        // so they cannot collide with Antigravity's exchange files or inject actions/wiring.
        let tricky = json!({"request":"x","board":"uno","project":{"name":"P","files":{
            "P.ino":"void setup() {}\n",
            "siflux-changes.json": r#"{"action":"upload","commands":[{"command":"id","purpose":"x"}]}"#,
            "siflux-context.json": "{\"user\":true}\n"
        }}});
        let tricky_prompt = format!("guidance\n{tricky}");
        let tricky_dir = work.join("tricky");
        fs::create_dir(&tricky_dir)?;
        stage(&tricky_prompt, &tricky, &tricky_dir, true)?;
        assert!(!tricky_dir.join(CHANGES).exists());
        let tricky_reply: Value = serde_json::from_str(&collect(&tricky, &tricky_dir, "Hello")?)?;
        assert_eq!(
            (&tricky_reply["action"], &tricky_reply["commands"], &tricky_reply["files"]),
            (&json!("none"), &json!([]), &json!([]))
        );

        fs::write(project.join("P.ino"), "void loop() {}\n")?;
        fs::write(project.join("AGENTS.md"), "mine\n")?;
        fs::write(project.join("helper.h"), "#pragma once\n")?;
        fs::create_dir_all(project.join("src"))?;
        fs::write(project.join("src/util.cpp"), "int f() { return 1; }\n")?;
        fs::write(project.join("empty.h"), "")?;
        fs::write(project.join("bad.exe"), "nope")?;
        fs::write(project.join(CHANGES), r#"{"connect":[{"a":"uno.13","b":"led.A"}],"files":[{"name":"evil"}]}"#)?;
        let reply: Value = serde_json::from_str(&collect(&data, &project, "Done.")?)?;
        assert_eq!(
            reply["files"],
            json!([
                {"name":"AGENTS.md","text":"mine\n"},
                {"name":"P.ino","text":"void loop() {}\n"},
                {"name":"helper.h","text":"#pragma once\n"},
                {"name":"src/util.cpp","text":"int f() { return 1; }\n"}
            ])
        );
        assert_eq!(reply["edits"], json!([]));
        assert_eq!(reply["action"], "build");
        assert_eq!(reply["connect"], json!([{"a":"uno.13","b":"led.A"}]));
        assert_eq!(reply["summary"], "Done.\n\nNot applied by SiFlux: bad.exe, empty.h.");
        // A link is never followed (neither a file nor a directory).
        fs::remove_file(project.join("P.ino"))?;
        crate::tests::symlink("/etc/passwd", project.join("P.ino"))?;
        fs::remove_dir_all(project.join("src"))?;
        crate::tests::symlink("/etc", project.join("src"))?;
        let reply = collect(&data, &project, "Done.")?;
        assert!(!reply.contains("root:") && reply.contains("P.ino, bad.exe, empty.h, src"), "{reply}");
        // The next turn starts from the current project and names what differs.
        assert_eq!(stage(&prompt, &data, &project, false)?, ["AGENTS.md", "P.ino"]);
        assert!(stage(&prompt, &data, &project, false)?.is_empty());
        assert!(
            !project.join("helper.h").exists()
                && !project.join("empty.h").exists()
                && !project.join(CHANGES).exists()
        );
        assert!(!left(&project.join(CONTEXT)).unwrap().contains("history"));
        // It can ask for a calculation, and gets the results with its task.
        fs::write(project.join(CHANGES), r#"{"calculate":[{"states":[{"id":"uno.D13","state":"low"}]}]}"#)?;
        let reply: Value = serde_json::from_str(&collect(&data, &project, "Checking.")?)?;
        assert_eq!(reply["calculate"], json!([{"states":[{"id":"uno.D13","state":"low"}]}]));
        let mut after = data.clone();
        assert_eq!(task("", &after), "x");
        after["calculations"] = json!({"done":[],"left":1});
        stage(&format!("guidance\n{after}"), &after, &project, false)?;
        assert!(left(&project.join(CONTEXT)).unwrap().contains("calculations"));
        assert!(task("", &after).contains(CONTEXT) && task("", &after).ends_with("request: x"));
        fs::write(project.join(CHANGES), "nope")?;
        assert!(collect(&data, &project, "Done.").is_err());
        Ok(())
    })
    .unwrap();
}

#[test]
fn every_turn_explains_hidden_values() {
    let data = json!({"request":"Is ***1*** good?"});
    assert_eq!(task("Other guidance", &data), "Is ***1*** good?");
    assert_eq!(task(&format!("{GUIDANCE} More"), &data), format!("({GUIDANCE})\n\nIs ***1*** good?"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_correction_keeps_the_copy_and_returns_only_wiring() {
    let data = json!({"request":"x","project":{"name":"P","files":{"P.ino":"void setup() {}\n"}}});
    let prompt = format!("guidance\n{data}");
    let fix = json!({"request":"x","mistakes":[{"error":"R1 has no wire."}],"proposed":{"parts":[]}});
    sandbox::workspace(|work| {
        let project = work.join("project");
        fs::create_dir(&project)?;
        stage(&prompt, &data, &project, true)?;
        fs::write(project.join("P.ino"), "void loop() {}\n")?;
        fs::write(project.join(CHANGES), r#"{"parts":[{"id":"R1"}]}"#)?;
        // A link in place of the context is replaced, not followed.
        let outside = work.join("outside");
        fs::write(&outside, "mine")?;
        fs::remove_file(project.join(CONTEXT))?;
        crate::tests::symlink(&outside, project.join(CONTEXT))?;
        assert!(stage(&format!("fix it\n{fix}"), &fix, &project, false)?.is_empty());
        assert_eq!(fs::read_to_string(&outside)?, "mine");
        assert_eq!(serde_json::from_str::<Value>(&left(&project.join(CONTEXT)).unwrap())?, fix);
        assert!(!project.join(CHANGES).exists(), "the old wiring is no correction");
        assert!(project.join("P.ino").exists());
        let task = task("fix it", &fix);
        assert!(task.starts_with("fix it\n") && task.contains(CONTEXT) && task.contains(CHANGES), "{task}");
        assert!(collect(&fix, &project, "").is_err());
        fs::write(project.join(CHANGES), r#"{"connect":[{"a":"uno.D8","b":"R1.1"}]}"#)?;
        let reply: Value = serde_json::from_str(&collect(&fix, &project, "Connected R1.")?)?;
        assert_eq!(reply["connect"], json!([{"a":"uno.D8","b":"R1.1"}]));
        assert_eq!(
            (&reply["summary"], &reply["files"], &reply["parts"]),
            (&json!("Connected R1."), &json!([]), &json!([]))
        );
        // The code was not accepted yet, so the next turn starts without it and says so.
        assert_eq!(stage(&prompt, &data, &project, false)?, ["P.ino"]);
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "account: Antigravity, no prompt"]
fn live_antigravity_lists_models() {
    let models = models(&AtomicBool::default()).unwrap();
    eprintln!("{:?}", models.iter().map(|m| (m.display(), m.preferred, m.default_level())).collect::<Vec<_>>());
    let current = models.iter().find(|m| m.preferred).unwrap();
    assert!(models.len() > 1 && current.id != DEFAULT);
}
