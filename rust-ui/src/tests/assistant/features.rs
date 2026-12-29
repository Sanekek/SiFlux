use super::super::*;

#[test]
fn disabling_ai_cancels_chat_and_survives_restart() {
    let (fixture, mut app, ctx) = desktop();
    let project = app.project.clone();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    app.dialog = Some(Dialog::Preferences(Default::default()));
    dialog_click(&mut app, &ctx, "Assistant");
    dialog_click(&mut app, &ctx, "AI features");
    // A wrong click stops the request but keeps the chat until the window closes.
    assert!(app.ai_disabled && app.agent.messages.len() == 1);
    dialog_click(&mut app, &ctx, "Save chats");
    assert!(app.save_chats, "it is disabled as well");
    dialog_click(&mut app, &ctx, "Editor");
    dialog_click(&mut app, &ctx, "Change…");
    assert_eq!(app.agent.messages.len(), 1, "Preferences come back after this window");
    // Closing SiFlux asks in place of these windows.
    app.dialog = Some(Dialog::Close(None));
    frame(&mut app, &ctx, vec![]);
    app.dialog = None;
    finish_reply(&mut app, &ctx);
    assert!(app.agent.messages.is_empty());
    assert_eq!(app.project, project);
    assert!(app.send_agent("hello", ctx.clone()).is_err());
    assert!(app.receive_agent(&answer().to_string()).is_err());
    drop(app);

    let mut app = fixture.app();
    assert!(app.ai_disabled && !app.dirty());
    assert!(!app.project.files.contains_key("AGENTS.md"));
    let output = dialog_labels(&mut app, &ctx);
    assert!(!output.contains("Codex"));
    app.new_project("Circuit");
    assert!(app.wiring && !app.project.files.contains_key("AGENTS.md"));
    app.save_choices(Choices { ai: true, confirm_hardware: true, ..app.choices() }).unwrap();
    assert!(app.confirm_hardware);
    assert!(dialog_labels(&mut app, &ctx).contains("Codex"));
    drop(app);
    let reopened = fixture.app();
    assert!(!reopened.ai_disabled && reopened.confirm_hardware);
}

#[test]
fn slash_commands_autocomplete_execute_locally_and_show_dismissible_usage() {
    let (_fixture, mut app, ctx) = desktop();
    // Usage is strictly on-demand: startup never fetches Codex limits.
    app.agent.usage.scripted = Some(
        r#"{"primary":{"usedPercent":38.14,"windowDurationMins":300},"secondary":{"usedPercent":10.37,"windowDurationMins":10080}}"#
            .into(),
    );
    frame(&mut app, &ctx, vec![]);
    assert!(!app.agent.usage.is_open() && app.agent.usage.scripted.is_some());

    // Typing `/` opens the autocomplete menu and filters commands.
    click(&mut app, &ctx, pos2(1110., 680.));
    frame(&mut app, &ctx, vec![Event::Text("/u".into())]);
    let menu = labels(frame(&mut app, &ctx, vec![]));
    assert!(menu.contains("/usage") && menu.contains("/undo") && !menu.contains("/rules"), "{menu}");

    // Pressing Enter runs `/usage`, clears the draft, and fetches live Codex limits.
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.agent.usage.is_open() && app.panes.draft().is_empty());
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let shown = labels(frame(&mut app, &ctx, vec![]));
        if shown.contains("Weekly Limit Remaining") && shown.contains("89.6%") && shown.contains("61.9%") {
            break;
        }
        assert!(Instant::now() < deadline);
    }

    // Escape dismisses the `/usage` overlay cleanly (even when global shortcuts run first) and keeps focus in the chat input.
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
            events: vec![key(Key::Escape, Modifiers::NONE)],
            ..Default::default()
        },
        |ctx| {
            app.shortcuts(ctx);
            app.layout(ctx);
        },
    );
    assert!(!app.agent.usage.is_open());

    // Reopen via `/usage` on Claude Code (no extra click needed) and dismiss with the × button.
    app.agent.select(crate::assistant::provider::Provider::ClaudeCode);
    app.agent.usage.scripted = Some(
        r#"{"subscription_type":"pro","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":45,"utilization_precise":45},"seven_day":{"utilization":11,"utilization_precise":10.1}}}"#
            .into(),
    );
    frame(&mut app, &ctx, vec![Event::Text("/usage".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.agent.usage.is_open());
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let shown = labels(frame(&mut app, &ctx, vec![]));
        if shown.contains("Weekly Limit Remaining") && shown.contains("89.9%") && shown.contains("55%") {
            break;
        }
        assert!(Instant::now() < deadline);
    }
    let close = ctx.read_response(Id::new(("chat", "usage-close"))).expect("missing usage × button").rect;
    click(&mut app, &ctx, close.center());
    assert!(!app.agent.usage.is_open());

    // Local commands work right away without clicking back into the chat input.
    frame(&mut app, &ctx, vec![Event::Text("/auto".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(!app.agent.auto.on && app.agent.messages.is_empty());

    frame(&mut app, &ctx, vec![Event::Text("/chat".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.agent.chat_only);

    frame(&mut app, &ctx, vec![Event::Text("/agent".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(!app.agent.chat_only);

    frame(&mut app, &ctx, vec![Event::Text("/rules".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.active, "AGENTS.md");

    // Unknown slash command shows a quiet status note and is never sent to the assistant.
    frame(&mut app, &ctx, vec![Event::Text("/doesnotexist".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.agent.messages.is_empty() && app.agent.status.contains("Unknown command /doesnotexist"));
}

#[test]
fn hidden_passwords_come_back_with_the_reply() {
    use crate::assistant::bridge::Call;
    let (fixture, mut app, ctx) = desktop();
    let main = app.project.main();
    let old = "const char* password = \"sunny-Day42\";\nvoid setup() {}\nvoid loop() {}\n";
    app.project.files.insert(main.clone(), old.into());
    let reply = |text: &str| {
        let mut reply = answer();
        reply["summary"] = json!("Kept ***1*** as it is.");
        reply["files"] = json!([{"name":main,"text":text}]);
        reply
    };
    let sent = old.replace("sunny-Day42", "***1***").replace("loop() {}", "loop() { delay(9); }");
    let wanted = old.replace("loop() {}", "loop() { delay(9); }");
    app.agent.scripted = Some(reply(&sent).to_string());
    app.send_agent("Slower", ctx.clone()).unwrap();
    let note = format!("Hid 1 password in {main}");
    assert!(labels(frame(&mut app, &ctx, vec![])).contains(&note));
    finish_reply(&mut app, &ctx);
    assert_eq!(app.project.files[&main], wanted);
    assert_eq!(app.agent.messages[1].1, "Kept ******** as it is.");
    assert_eq!(app.agent.edits[&1].as_ref().unwrap().files, [(main.clone(), 1, 1)], "the password did not change");
    // A reply that lost the number changes nothing.
    app.agent.scripted = Some(reply(&sent.replace("***1***", "********")).to_string());
    app.send_agent("Again", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.status.contains("stars instead of a password"), "{}", app.agent.status);
    // Putting values back does not hide that a field is there twice.
    let twice = reply(&sent.replace("delay(9)", "delay(7)")).to_string().replacen('{', "{\"files\":[],", 1);
    app.agent.scripted = Some(twice);
    app.send_agent("Once more", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.status.contains("invalid change"), "{}", app.agent.status);
    assert_eq!(app.project.files[&main], wanted);
    assert_eq!(labels(frame(&mut app, &ctx, vec![])).matches(&note).count(), 1, "the same is not said twice");

    // External apps get and return the same.
    let call = |app: &mut App, tool: &str, arguments: Value| {
        let (call, answer) = Call::new(1, "Test".into(), tool.into(), arguments);
        app.bridge_call(call);
        for call in app.bridge.decide(1, true) {
            app.bridge_call(call);
        }
        answer.try_recv().unwrap()
    };
    let project = call(&mut app, "get_project", json!({}))["ok"].clone();
    assert!(!project.to_string().contains("sunny") && project["rules"].as_str().unwrap().contains("***1***"));
    let text = project["project"]["files"][&main].as_str().unwrap().replace("delay(9)", "delay(5)");
    let mut change = reply(&text);
    change.as_object_mut().unwrap().remove("commands");
    change["revision"] = project["revision"].clone();
    let mut wired = change.clone();
    wired["connect"] = json!([{"a":"***1***","b":"uno.D2"}]);
    let refused = call(&mut app, "change_project", wired).to_string();
    assert!(refused.contains("outside of a file") && !refused.contains("sunny"), "{refused}");
    let result = call(&mut app, "change_project", change);
    assert!(result["ok"].is_object(), "{result}");
    assert_eq!(app.project.files[&main], wanted.replace("delay(9)", "delay(5)"));
    app.undo_edit();
    assert_eq!(app.project.files[&main], wanted);

    // External apps can also use targeted edits (with hidden secrets), create new files, and edit AGENTS.md.
    let project = call(&mut app, "get_project", json!({}))["ok"].clone();
    let mut targeted = json!({
        "revision": project["revision"],
        "summary": "Targeted edit and new header",
        "files": [{"name": "helper.h", "text": "#pragma once\n"}],
        "edits": [
            {"name": main, "old": "const char* password = \"***1***\";\nvoid setup() {}", "new": "#include \"helper.h\"\nconst char* password = \"***1***\";\nvoid setup() {}"},
            {"name": "AGENTS.md", "old": "Avoid unnecessary dependencies.", "new": "Avoid unnecessary dependencies and keep files small."}
        ],
        "action": "none",
        "contact": 0,
        "parts": [],
        "remove": [],
        "disconnect": [],
        "connect": []
    });
    let result = call(&mut app, "change_project", targeted.clone());
    assert!(result["ok"].is_object(), "{result}");
    assert_eq!(app.project.files["helper.h"], "#pragma once\n");
    assert!(app.project.files[&main].contains("#include \"helper.h\"\nconst char* password = \"sunny-Day42\";"));
    assert!(app.project.files["AGENTS.md"].contains("keep files small."));
    app.undo_edit();
    assert!(!app.project.files.contains_key("helper.h"));
    assert_eq!(app.project.files[&main], wanted);

    // Replacing a secret with plain stars in a targeted MCP edit is refused atomically.
    targeted["edits"][0]["new"] = json!("const char* password = \"********\";\nvoid setup() {}");
    let bad_secret = call(&mut app, "change_project", targeted).to_string();
    assert!(bad_secret.contains("stars instead of a password") && !bad_secret.contains("sunny"), "{bad_secret}");
    assert!(!app.project.files.contains_key("helper.h"));
    assert_eq!(app.project.files[&main], wanted);

    // Turned off in Preferences, nothing is hidden. An answer to what was sent before still works.
    app.dialog = Some(Dialog::Preferences(Default::default()));
    dialog_click(&mut app, &ctx, "Assistant");
    dialog_click(&mut app, &ctx, "Hide passwords and keys");
    assert!(!app.agent.hides_secrets());
    close_window(&mut app, &ctx);
    app.agent.scripted = Some(reply(&sent.replace("delay(9)", "delay(3)")).to_string());
    app.send_agent("Is sunny-Day42 good?", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.project.files[&main], wanted.replace("delay(9)", "delay(3)"));
    assert_eq!(labels(frame(&mut app, &ctx, vec![])).matches("Hid 1").count(), 1);
    let (call, answer) = Call::new(1, "Test".into(), "get_project".into(), json!({}));
    app.bridge_call(call);
    let project = answer.try_recv().unwrap()["ok"].to_string();
    assert!(project.contains("sunny-Day42") && !project.contains("***"), "{project}");
    drop(app);
    assert!(!fixture.app().agent.hides_secrets(), "the choice is remembered");
}

#[test]
fn chat_links_open_copy_icon_is_muted_and_follow_ups_queue_while_busy() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let ctx = Context::default();
    app.agent.catalog.models = vec!["gpt-6.3-astra".into()];
    let find_text = |out: FullOutput, needle: &str| {
        text_shapes(out)
            .find(|(text, _, _)| text == needle)
            .map(|(_, rect, _)| rect)
            .unwrap_or_else(|| panic!("missing text {needle:?}"))
    };

    // 1. Bare and markdown web links in assistant replies open on click, and the copy icon is muted at rest.
    app.agent.messages = vec![
        ("You".into(), "Where are the docs?".into()),
        (
            "Codex".into(),
            "See https://docs.github.com/en/copilot/reference/ai-models/supported-models. Also [guide](https://a.b/guide)."
                .into(),
        ),
    ];
    let out = frame(&mut app, &ctx, vec![]);
    let copy_stroke = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Rect(r) if (r.rect.size() - vec2(7., 8.5)).length() < 0.5 => Some(r.stroke.color),
            _ => None,
        })
        .expect("missing copy button stroke");
    assert_eq!(copy_stroke, theme::rgb(0x5c6068), "copy icon should be darker at rest");

    let bare_rect = text_shapes(out.clone())
        .find(|(text, _, _)| text.contains("https://docs.github.com/"))
        .map(|(_, rect, _)| rect)
        .expect("missing bare link in reply");
    let [moved, press, release] = click_events(bare_rect.center());
    frame(&mut app, &ctx, vec![moved]);
    frame(&mut app, &ctx, vec![press]);
    let out = frame(&mut app, &ctx, vec![release]);
    assert!(
        out.platform_output.commands.contains(&OutputCommand::OpenUrl(OpenUrl::new_tab(
            "https://docs.github.com/en/copilot/reference/ai-models/supported-models"
        ))),
        "{:?}",
        out.platform_output.commands
    );

    // 2. Follow-up prompts can steer while the assistant is busy, be edited/removed, and auto-dispatch.
    let answer = |summary: &str| {
        json!({
            "summary": summary,
            "files": [],
            "action": "none",
            "contact": 0,
            "parts": [],
            "remove": [],
            "disconnect": [],
            "connect": [],
            "commands": []
        })
        .to_string()
    };
    app.agent.scripted = Some(answer("First reply"));
    app.send_agent("First prompt", ctx.clone()).unwrap();
    assert!(app.agent.busy());

    // Focus the composer, type a follow-up while busy, and add it via the Steer button.
    let hint_rect = find_text(frame(&mut app, &ctx, vec![]), "Steer the assistant…");
    click(&mut app, &ctx, hint_rect.center());
    frame(&mut app, &ctx, vec![Event::Text("Follow-up question".into())]);
    assert_eq!(app.panes.draft(), "Follow-up question");
    let queue_btn = ctx.read_response(Id::new(("chat", "queue"))).expect("missing Steer button while busy").rect;
    click(&mut app, &ctx, queue_btn.center());
    assert_eq!(app.agent.queued, ["Follow-up question"]);
    assert!(app.panes.draft().is_empty());
    let pending_ui = labels(frame(&mut app, &ctx, vec![]));
    assert!(pending_ui.contains("Steer"), "{pending_ui}");
    assert!(ctx.read_response(Id::new(("chat", "steer-now"))).is_some());

    // Edit moves it back to the composer draft; pressing Enter while busy adds it again.
    let edit_btn = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(text, rect, _)| text == "Edit" && rect.top() > 100.)
        .map(|(_, rect, _)| rect)
        .last()
        .expect("missing pending Edit button");
    click(&mut app, &ctx, edit_btn.center());
    assert!(app.agent.queued.is_empty());
    assert_eq!(app.panes.draft(), "Follow-up question");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.agent.queued, ["Follow-up question"]);
    assert!(app.panes.draft().is_empty());

    app.agent.scripted = Some(answer("Second reply"));
    // First turn finishes and automatically starts the steering follow-up.
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.agent.messages.iter().all(|(_, text)| text != "Second reply") {
        app.poll_agent(&ctx);
        frame(&mut app, &ctx, vec![]);
        std::thread::sleep(Duration::from_millis(5));
        assert!(Instant::now() < deadline, "steering follow-up did not finish: {:?}", app.agent.messages);
    }
    assert!(app.agent.queued.is_empty());
    assert!(app.agent.messages.iter().any(|(r, t)| r == "You" && t == "Follow-up question"));
    assert!(app.agent.messages.iter().any(|(_, t)| t == "Second reply"));

    // 3. Pending steer skips auto-starting a requested build/simulation and redirects immediately.
    let build_reply = json!({
        "summary": "Proposed build",
        "files": [],
        "action": "build",
        "contact": 0,
        "parts": [],
        "remove": [],
        "disconnect": [],
        "connect": [],
        "commands": []
    })
    .to_string();
    app.agent.scripted = Some(build_reply);
    app.send_agent("Build something", ctx.clone()).unwrap();
    app.agent.queue("Actually change pin D5 first".into());
    app.agent.scripted = Some(answer("Steered before build"));
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.agent.messages.iter().all(|(_, text)| text != "Steered before build") {
        app.poll_agent(&ctx);
        std::thread::sleep(Duration::from_millis(5));
        assert!(Instant::now() < deadline, "steer before build did not finish: {:?}", app.agent.messages);
    }
    assert!(!app.agent.verifying() && app.agent.build.is_none());
    assert!(app.agent.messages.iter().any(|(r, t)| r == "You" && t == "Actually change pin D5 first"));

    // 4. Steer now interrupts an in-flight LLM request without pausing and dispatches immediately.
    app.agent.scripted = Some(answer("Interrupted reply"));
    app.send_agent("Original task", ctx.clone()).unwrap();
    app.agent.queue("Use pin D6 instead".into());
    app.agent.scripted = Some(answer("Steered reply"));
    app.steer_now(&ctx);
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.agent.messages.iter().all(|(_, text)| text != "Steered reply") {
        app.poll_agent(&ctx);
        std::thread::sleep(Duration::from_millis(5));
        assert!(Instant::now() < deadline, "steer_now did not finish: {:?}", app.agent.messages);
    }
    assert!(!app.agent.queued_paused);
    assert!(app.agent.messages.iter().all(|(_, text)| text != "Interrupted reply"));
    assert!(app.agent.messages.iter().any(|(r, t)| r == "You" && t == "Use pin D6 instead"));

    // 5. Stopping a turn manually still pauses pending follow-ups instead of auto-sending them.
    app.agent.scripted = Some(answer("Cancelled turn"));
    app.send_agent("Third prompt", ctx.clone()).unwrap();
    app.agent.queue("Wait after stop".into());
    app.agent.cancel();
    while app.agent.busy() {
        app.poll_agent(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.agent.queued_paused);
    assert_eq!(app.agent.queued, ["Wait after stop"]);
    let paused_ui = labels(frame(&mut app, &ctx, vec![]));
    assert!(paused_ui.contains("Paused"), "{paused_ui}");
    assert!(paused_ui.contains("Send"), "{paused_ui}");
}

#[test]
fn live_streaming_thinking_cleanup_and_keep_thinking_preference() {
    let (fixture, mut app, ctx) = desktop();
    let answer = |summary: &str| {
        json!({
            "summary": summary,
            "files": [],
            "action": "none",
            "contact": 0,
            "parts": [],
            "remove": [],
            "disconnect": [],
            "connect": [],
            "commands": []
        })
        .to_string()
    };

    // 1. Live thinking starts expanded and live reply streams in, auto-collapsing thinking.
    assert!(!app.agent.keep_thinking, "thinking is cleaned up after replies by default");
    let gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    app.agent.scripted = Some(answer("Final streamed reply"));
    app.agent.scripted_thinking = Some("Checking D13 resistor value".into());
    app.agent.scripted_wait = Some(gate.clone());
    app.send_agent("Check LED", ctx.clone()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.activity().is_none_or(|a| a.thinking.is_empty()) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let thinking_ui = labels(frame(&mut app, &ctx, vec![]));
    assert!(thinking_ui.contains("Thinking"), "{thinking_ui}");
    assert!(thinking_ui.contains("Checking D13 resistor value"), "{thinking_ui}");

    // Once reply tokens start arriving, thinking auto-collapses and the reply appears live.
    app.agent.push_progress(crate::assistant::provider::Progress::Reply("Partial live "));
    let streaming_ui = labels(frame(&mut app, &ctx, vec![]));
    assert!(streaming_ui.contains("Partial live"), "{streaming_ui}");
    assert!(
        !streaming_ui.contains("Checking D13 resistor value"),
        "auto-collapsed once reply started: {streaming_ui}"
    );

    // Clicking the collapsed Thought header expands it again during streaming.
    let header_rect = text_shapes(frame(&mut app, &ctx, vec![]))
        .find(|(text, ..)| text.starts_with("Thought"))
        .expect("missing collapsed Thought header")
        .1;
    click(&mut app, &ctx, header_rect.center());
    let expanded_live = labels(frame(&mut app, &ctx, vec![]));
    assert!(expanded_live.contains("Checking D13 resistor value"), "{expanded_live}");

    // Releasing the gate finishes the reply; with keep_thinking off, thinking is cleaned up.
    gate.store(false, std::sync::atomic::Ordering::Relaxed);
    finish_reply(&mut app, &ctx);
    assert!(app.agent.thoughts.is_empty(), "thinking should be cleaned up by default");
    let finished_ui = labels(frame(&mut app, &ctx, vec![]));
    assert!(finished_ui.contains("Final streamed reply"), "{finished_ui}");
    assert!(!finished_ui.contains("Checking D13 resistor value"), "{finished_ui}");
    assert!(!finished_ui.contains("Thought"), "{finished_ui}");

    // 2. Enabling "Keep thinking after replies" in Preferences keeps the collapsible Thinking section.
    app.dialog = Some(Dialog::Preferences(Default::default()));
    dialog_click(&mut app, &ctx, "Assistant");
    let toggle = text_shapes(frame(&mut app, &ctx, vec![]))
        .find(|(text, ..)| text == "Keep thinking after replies")
        .expect("missing Keep thinking preference")
        .1;
    click(&mut app, &ctx, toggle.center());
    close_window(&mut app, &ctx);
    assert!(app.agent.keep_thinking);

    app.agent.scripted = Some(answer("Kept reply"));
    app.agent.scripted_thinking = Some("Detailed reasoning trace".into());
    app.send_agent("Explain timer", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.thoughts.len(), 1);
    // Collapsed by default on the finished reply, expandable on click.
    let collapsed_done = labels(frame(&mut app, &ctx, vec![]));
    assert!(collapsed_done.contains("Kept reply"), "{collapsed_done}");
    assert!(collapsed_done.contains("Thought"), "{collapsed_done}");
    assert!(!collapsed_done.contains("Detailed reasoning trace"), "{collapsed_done}");
    let header_rect = text_shapes(frame(&mut app, &ctx, vec![]))
        .find(|(text, ..)| text.starts_with("Thought"))
        .expect("missing Thought header")
        .1;
    click(&mut app, &ctx, header_rect.center());
    let expanded_done = labels(frame(&mut app, &ctx, vec![]));
    assert!(expanded_done.contains("Detailed reasoning trace"), "{expanded_done}");

    // Reopening the saved chat restores kept thinking, and preferences persist across restarts.
    let saved_id = app.agent.chat.as_ref().expect("chat saved").id;
    app.agent.reset();
    app.open_chat(saved_id).unwrap();
    assert_eq!(app.agent.thoughts.len(), 1);
    assert_eq!(app.agent.thoughts.values().next().unwrap().text, "Detailed reasoning trace");
    drop(app);
    assert!(fixture.app().agent.keep_thinking, "keep_thinking preference is persisted");
}

#[test]
fn chat_image_attachments_preview_persistence_gc_and_text_only_fallback() {
    use crate::assistant::{
        images::{self, Attachment, MAX_PER_PROMPT},
        provider::{Model, Provider},
    };
    use image::ImageEncoder;
    let (fixture, mut app, ctx) = desktop();
    // Switch to an API provider with one vision model and one text-only model.
    app.agent.select(Provider::OpenRouter);
    app.agent.keys.hold(Provider::OpenRouter, "sk-or-test-key");
    app.agent.catalog.scripted = Some(Ok(vec![
        Model::from("anthropic/claude-opus-5-6").with_vision(true),
        Model::from("meta/text-only-8b").with_vision(false),
    ]));
    app.agent.refresh_models(&ctx);
    while app.agent.catalog.loading() {
        app.agent.poll_models(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    app.agent.model = 0;
    assert!(app.agent.current_model_supports_images());

    // Build a valid tiny PNG in memory.
    let mut png = Vec::new();
    {
        let img = [40u8, 180, 140, 255].repeat(16 * 16);
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&img, 16, 16, image::ExtendedColorType::Rgba8)
            .unwrap();
    }
    let prepared = images::normalize_bytes(&png, Some("pinout.png".into())).unwrap();
    let hash = prepared.meta.hash.clone();
    let ext = prepared.meta.ext().unwrap();

    // Drag-and-drop onto chat panel decodes off-thread and shows thumbnail in composer.
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
            dropped_files: vec![DroppedFile {
                name: "pinout.png".into(),
                bytes: Some(std::sync::Arc::from(png.clone())),
                ..Default::default()
            }],
            ..Default::default()
        },
        |ctx| app.layout(ctx),
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.agent.images.pending.is_empty() {
        app.poll_agent(&ctx);
        assert!(Instant::now() < deadline, "dropped image did not finish decoding");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.agent.images.pending.len(), 1);
    assert_eq!(app.agent.images.pending[0].meta.hash, hash);

    // Clicking the preview opens the full-res overlay, and Escape closes it.
    app.agent.images.open_preview(prepared.meta.clone(), &app.book, app.chats.folder(), &ctx);
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.images.preview.as_ref().is_some_and(|p| p.texture.is_none()) {
        app.poll_agent(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let overlay = dialog_labels(&mut app, &ctx);
    assert!(overlay.contains("pinout.png") && overlay.contains("16 × 16"), "{overlay}");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.agent.images.preview.is_none());

    // Sending a message with the attached image persists sidecar (never inline base64) and shows privacy note.
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("Check this pinout", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.images.pending.is_empty());
    assert_eq!(app.agent.attachments.get(&0).map(Vec::len), Some(1));
    assert!(
        app.agent.notes.get(&0).and_then(Option::as_deref).is_some_and(|n| n.contains("not scanned")),
        "{:?}",
        app.agent.notes
    );
    let chat_id = app.agent.chat.as_ref().expect("chat saved").id;
    let sidecar =
        fixture.root().join(".siflux-chats").join(".unsaved").join("images").join(format!("{hash}.{ext}"));
    assert!(sidecar.exists(), "sidecar image must be written on disk");
    let chat_jsonl = std::fs::read_to_string(
        fixture.root().join(".siflux-chats").join(".unsaved").join(format!("{chat_id}.jsonl")),
    )
    .unwrap();
    assert!(chat_jsonl.contains(&hash) && !chat_jsonl.contains("data:image/"), "{chat_jsonl}");

    // Reopening the saved chat restores attachment metadata and allows follow-up turns.
    app.agent.reset();
    app.open_chat(chat_id).unwrap();
    assert_eq!(app.agent.attachments.get(&0).map(Vec::len), Some(1));

    // Switching to a text-only model mid-chat blocks new attachments but lets text follow-ups continue gracefully.
    app.agent.model = 1;
    assert!(!app.agent.current_model_supports_images());
    assert!(app.agent.image_disabled_reason().is_some());
    app.agent.images.stage_prepared(prepared.clone(), &ctx);
    assert!(app.send_agent("New image on text-only", ctx.clone()).is_err());
    app.agent.images.clear_pending();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("Follow-up without new image", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages.len(), 4);

    // Chat-only isolation excludes Agent-mode turns and their images.
    app.agent.model = 0;
    app.agent.set_chat_only(true);
    let (chat_prompt, chat_parts) = app
        .agent
        .prompt_with_images_for_test(
            &app.project,
            app.board(),
            "General question",
            &[],
            true,
            &app.book,
            app.chats.folder(),
        )
        .unwrap();
    assert!(chat_parts.is_empty() && !chat_prompt.contains("pinout.png"), "{chat_prompt}");

    // Cap at MAX_PER_PROMPT (8) images per prompt.
    for _ in 0..MAX_PER_PROMPT {
        app.agent.images.stage_prepared(prepared.clone(), &ctx);
    }
    assert_eq!(app.agent.images.pending.len(), MAX_PER_PROMPT);
    assert!(app.agent.images.attach(vec![images::ImageInput::Bytes { bytes: png, name: None }], &ctx).is_some());
    app.agent.images.clear_pending();

    // Deleting the chat garbage-collects the unreferenced sidecar image.
    app.book.delete_chat(".unsaved", chat_id).unwrap();
    app.book.gc_chat_images(".unsaved", &std::collections::BTreeSet::new()).unwrap();
    assert!(!sidecar.exists(), "unreferenced sidecar image must be garbage-collected");
    let _ = Attachment::valid_hash(&hash);
}
