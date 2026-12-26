use super::*;
use crate::project::Edit;

#[test]
fn assistants_learn_the_printed_names_and_the_boot_pins() {
    let mut project = Project::new("Circuit");
    for (id, printed) in [("d1-mini", Some("D1")), ("esp8266", None)] {
        project.graph =
            Some(json!({"version":2,"parts":{"uno":format!("ESP {id}")},"layout":{"uno":[0,0]},"wires":[]}));
        let (data, _) = crate::assistant::context(&project, named(id)).unwrap();
        assert_eq!(data["pin_names"]["GPIO5"].as_str(), printed);
        assert_eq!(data["pin_notes"]["GPIO15"], "Must be LOW during start-up");
    }
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[]}));
    let (data, _) = crate::assistant::context(&project, named("uno")).unwrap();
    assert!(data.get("pin_names").is_none() && data.get("pin_notes").is_none());
    // Numbers mean something else on this board, with and without wiring.
    for graph in
        [None, Some(json!({"version":2,"parts":{"uno":"ESP nano-esp32"},"layout":{"uno":[0,0]},"wires":[]}))]
    {
        project.graph = graph;
        let (data, _) = crate::assistant::context(&project, named("nano-esp32")).unwrap();
        assert!(data["pin_numbers"].as_str().unwrap().contains("5 is D5"));
    }
    let (data, _) = crate::assistant::context(&Project::new("Blink"), named("xiao-s3")).unwrap();
    assert!(data.get("pin_numbers").is_none());
}

#[test]
fn chat_offsets_prompts_and_preserves_position_when_expanding_changes() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|style| style.animation_time = 0.);
    app.agent.messages = vec![("You".into(), "My request".into()), ("Codex".into(), "My reply".into())];
    let diff = format!("main.ino\n- old\n+ new\n{}", "+ longer line\n".repeat(100));
    app.agent.edits.insert(1, Some(Edit { files: vec![("main.ino".into(), 101, 1)], diff }));
    frame(&mut app, &ctx, vec![]);
    let initial = frame(&mut app, &ctx, vec![]);
    let rect = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    assert!(!labels(initial.clone()).lines().any(|line| line == "You"));
    assert!(rect(initial.clone(), "My request").left() > rect(initial, "My reply").left());
    app.agent.messages[1].1 = "Long reply\n".repeat(60);
    app.agent.build = Some((app.project.clone(), app.board(), false));
    frame(&mut app, &ctx, vec![]);
    let before = rect(frame(&mut app, &ctx, vec![]), "Changes");
    click(&mut app, &ctx, before.center());
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let expanded = frame(&mut app, &ctx, vec![]);
    assert_eq!(before.top(), rect(expanded.clone(), "Changes").top());
    for (prefix, foreground, background) in [("- old", 0xf0b4b6, 0x3c2126), ("+ new", 0xb1e5c2, 0x173327)] {
        assert!(expanded.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Text(text) if text.galley.text().starts_with(prefix)
                && text.galley.job.sections[0].format.color == theme::rgb(foreground)
        )));
        assert!(expanded.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Rect(rect) if rect.fill == theme::rgb(background)
        )));
    }
    assert!(labels(expanded).contains("main.ino"));
}

#[test]
fn replies_show_markdown_and_keep_lists_out_of_the_change_counts() {
    let (_fixture, mut app, ctx) = desktop();
    let mut reply = answer();
    reply["summary"] = json!("Now **faster**:\n- use `D13`\n- keep *INPUT_PULLUP*");
    reply["files"] = json!([{"name":app.active,"text":"// new\n"}]);
    app.receive_agent(&reply.to_string()).unwrap();
    let edit = app.agent.latest_edit().unwrap();
    assert!(edit.diff.starts_with("Now faster:\n• use D13\n• keep INPUT_PULLUP\n"), "{}", edit.diff);
    assert_eq!(edit.files, [(app.active.clone(), 1, app.clean.files[&app.active].lines().count())]);
    app.agent.messages.push(("You".into(), "**mine**".into()));
    frame(&mut app, &ctx, vec![]);
    let out = frame(&mut app, &ctx, vec![]);
    assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, Shape::Text(text)
        if text.galley.text() == "Now faster:" && text.galley.job.sections.iter().any(|section|
            section.format.font_id.family == theme::bold_family()
                && &text.galley.text()[section.byte_range.clone()] == "faster"))));
    let shown = labels(out);
    assert!(shown.contains("use D13") && shown.contains("keep INPUT_PULLUP"), "{shown}");
    assert!(shown.contains("**mine**"), "the user's own text stays as typed");
}

#[test]
fn progress_is_scoped_to_the_active_request() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("review", ctx.clone()).unwrap();
    let activity = app.agent.activity().unwrap();
    assert!(activity.scope.contains(app.board().id) && activity.scope.contains("file"));
    app.agent.cancel();
    assert_eq!(app.agent.activity().unwrap().stage, "Stopping");
    finish_reply(&mut app, &ctx);
    assert!(app.agent.activity().is_none());
    assert_eq!(app.agent.status, "Stopped");
    app.agent.reset();
    app.agent.chat_only = true;
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    assert_eq!(app.agent.activity().unwrap().scope, "Chat only");
    finish_reply(&mut app, &ctx);
    assert!(app.agent.activity().is_none());
}

#[test]
fn composer_sends_plain_language_and_preserves_shift_enter() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(1110., 680.));
    let enter = |modifiers| key(Key::Enter, modifiers);
    frame(&mut app, &ctx, vec![Event::Text("hello".into()), enter(Modifiers::SHIFT)]);
    assert!(!app.agent.busy());
    app.agent.scripted = Some(answer().to_string());
    frame(&mut app, &ctx, vec![Event::Text("there".into()), enter(Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert!(app.agent.busy());
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages, [("You".into(), "hello\nthere".into()), ("Codex".into(), "Hello!".into())]);
    assert!(!app.dirty());
}

#[test]
fn local_providers_detect_models_and_reply_through_the_same_review() {
    use crate::assistant::provider::Provider;
    let (fixture, mut app, ctx) = desktop();
    app.agent.messages = vec![("You".into(), "old".into()), ("Codex".into(), "reply".into())];
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    frame(&mut app, &ctx, vec![]);
    let title = text_shapes(frame(&mut app, &ctx, vec![]))
        .find(|(text, rect, _)| text == "Codex" && rect.top() < 100.)
        .expect("missing Codex header button")
        .1;
    click(&mut app, &ctx, title.center());
    let option = find(frame(&mut app, &ctx, vec![]), "Ollama");
    click(&mut app, &ctx, option.center());
    assert_eq!(app.agent.provider, Provider::Ollama);
    assert!(app.agent.messages.is_empty() && app.agent.model_name().is_none());
    // A server that is down explains how to start it and blocks sending.
    app.agent.catalog.scripted = Some(Err("Cannot reach Ollama at 127.0.0.1:11434.".into()));
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.catalog.loading() || app.agent.setup_hint().is_none() {
        assert!(Instant::now() < deadline);
        frame(&mut app, &ctx, vec![]);
        app.poll_agent(&ctx);
    }
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Ollama") && shown.contains("ollama pull") && shown.contains("No models"), "{shown}");
    let error = app.send_agent("hello", ctx.clone()).unwrap_err().to_string();
    assert!(error.contains("No Ollama model"), "{error}");
    // Refresh keeps the remembered model when it is still installed.
    app.agent.catalog.wanted = "smollm:135m".into();
    app.agent.catalog.scripted = Some(Ok(vec!["qwen3.5:latest".into(), "smollm:135m".into()]));
    app.agent.refresh_models(&ctx);
    while app.agent.catalog.loading() {
        app.poll_agent(&ctx);
    }
    assert_eq!(app.agent.model_name().as_deref(), Some("smollm:135m"));
    assert!(app.agent.setup_hint().is_none());
    // Opening the list checks again, and closing it does not.
    let settle = |app: &mut App| {
        assert!(app.agent.catalog.loading());
        while app.agent.catalog.loading() {
            app.poll_agent(&ctx);
        }
        labels(frame(app, &ctx, vec![]))
    };
    frame(&mut app, &ctx, vec![]);
    let button = find(frame(&mut app, &ctx, vec![]), "smollm:135m").center();
    app.agent.catalog.scripted = Some(Ok(vec!["new:1b".into(), "smollm:135m".into()]));
    click(&mut app, &ctx, button);
    let shown = settle(&mut app);
    assert!(shown.contains("new:1b") && !shown.contains("qwen3.5"), "{shown}");
    assert_eq!(app.agent.model_name().as_deref(), Some("smollm:135m"));
    click(&mut app, &ctx, button);
    assert!(!app.agent.catalog.loading());
    // A server that stops and comes back keeps the choice.
    app.agent.catalog.scripted = Some(Err("Cannot reach Ollama".into()));
    click(&mut app, &ctx, button);
    assert!(settle(&mut app).contains("No models") && app.agent.model_name().is_none());
    let button = find(frame(&mut app, &ctx, vec![]), "No models").center();
    app.agent.catalog.scripted = Some(Ok(vec!["new:1b".into(), "smollm:135m".into()]));
    click(&mut app, &ctx, button);
    settle(&mut app);
    assert_eq!(app.agent.model_name().as_deref(), Some("smollm:135m"));
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages, [("You".into(), "hello".into()), ("Ollama".into(), "Hello!".into())]);
    // Invalid replies from any backend are rejected by the shared review.
    app.agent.scripted = Some("{\"summary\":1}".into());
    app.send_agent("again", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.status.starts_with("Ollama returned an invalid change"), "{}", app.agent.status);
    app.save_preferences().unwrap();
    drop(app);
    let saved: Value =
        serde_json::from_slice(&fs::read(fixture.root().join(".rust-preferences.json")).unwrap()).unwrap();
    assert_eq!(
        (&saved["provider"], &saved["model"], &saved["effort"]),
        (&json!("ollama"), &json!("smollm:135m"), &json!(""))
    );
    let app = fixture.app();
    assert_eq!((app.agent.provider, app.agent.catalog.wanted.as_str()), (Provider::Ollama, "smollm:135m"));
    assert!(app.agent.model_name().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn external_apps_are_set_up_from_the_provider_menu_or_preferences() {
    use crate::assistant::bridge::Call;
    let (fixture, mut app, ctx) = desktop();
    let runtime = fixture.0.join("run");
    embedded_lab::platform::create_dir(&runtime).unwrap();
    app.bridge.runtime = Some(runtime);
    let provider = app.agent.provider;
    let open = |app: &mut App| {
        dialog_click(app, &ctx, provider.label());
        let shown = dialog_labels(app, &ctx);
        assert!(shown.contains("EXTERNAL APPS"), "{shown}");
        dialog_click(app, &ctx, "Claude Desktop, Cursor…");
        assert!(matches!(app.dialog, Some(Dialog::ExternalApps(_))));
        assert_eq!(app.agent.provider, provider, "the chat keeps its provider");
    };
    assert_eq!(app.external_apps_status().0, "Off");
    open(&mut app);
    dialog_click(&mut app, &ctx, "Let external apps connect");
    app.poll_bridge(&ctx);
    assert!(app.bridge.listening(), "{:?}", app.bridge.error);
    assert_eq!(app.external_apps_status().0, "On");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Waiting for an app") && shown.contains("External apps on"), "{shown}");
    dialog_click(&mut app, &ctx, "Copy setup");
    assert!(dialog_labels(&mut app, &ctx).contains("Copied"));
    // A client that connects meanwhile is asked about right away.
    let ask = |app: &mut App, connection, name: &str| {
        let (call, answer) = Call::new(connection, name.into(), "get_project".into(), json!({}));
        app.bridge_call(call);
        app.poll_bridge(&ctx);
        answer
    };
    let reply = ask(&mut app, 1, "Cursor 3");
    dialog_click(&mut app, &ctx, "Allow");
    assert!(reply.try_recv().unwrap()["ok"].is_object() && app.dialog.is_none());
    // The status bar leads back to the window, which names the client.
    dialog_click(&mut app, &ctx, "External apps on");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Cursor 3") && shown.contains("Allowed"), "{shown}");
    // A failed save changes nothing.
    let blocked = fixture.root().join(".rust-preferences.tmp");
    fs::create_dir(&blocked).unwrap();
    dialog_click(&mut app, &ctx, "Let external apps connect");
    assert!(app.bridge.enabled);
    fs::remove_dir(&blocked).unwrap();
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none());
    // From Preferences, choices that are not applied yet survive, even when a client asks.
    app.dialog =
        Some(Dialog::Preferences { dev: true, ai_disabled: false, save_chats: false, confirm_hardware: false });
    let draft = |app: &App| {
        matches!(app.dialog, Some(Dialog::Preferences { dev: true, save_chats: false, .. })) && !app.dev
    };
    dialog_click(&mut app, &ctx, "Set up…");
    dialog_click(&mut app, &ctx, "Back");
    assert!(draft(&app));
    dialog_click(&mut app, &ctx, "Set up…");
    let reply = ask(&mut app, 2, "Claude");
    dialog_click(&mut app, &ctx, "Deny");
    assert!(reply.try_recv().unwrap()["error"].is_string() && draft(&app));
    app.dialog = None;
    open(&mut app);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Declined"), "{shown}");
    dialog_click(&mut app, &ctx, "Let external apps connect");
    app.poll_bridge(&ctx);
    assert!(!app.bridge.listening() && app.bridge.clients.is_empty());
    drop(app);
    assert!(!fixture.app().bridge.enabled, "turning it off is remembered");
}

#[test]
fn mcp_clients_need_access_and_every_change_is_reviewed() {
    use crate::assistant::bridge::{Call, Event as Bridged};
    let (_fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    let call = |app: &mut App, connection, tool: &str, arguments: Value| {
        let (call, answer) = Call::new(connection, "Test Client 1".into(), tool.into(), arguments);
        app.bridge_call(call);
        answer
    };
    let answer = |reply: std::sync::mpsc::Receiver<Value>| reply.try_recv().expect("answered");
    // The first read waits for the user.
    let reply = call(&mut app, 1, "get_project", json!({}));
    assert!(reply.try_recv().is_err());
    app.poll_bridge(&ctx);
    assert!(matches!(app.dialog, Some(Dialog::BridgeAccess { connection: 1, .. })));
    frame(&mut app, &ctx, vec![]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Test Client 1") && shown.contains("cannot build, run or upload"), "{shown}");
    let allow = find(frame(&mut app, &ctx, vec![]), "Allow");
    click(&mut app, &ctx, allow.center());
    let project = answer(reply)["ok"].clone();
    let revision = project["revision"].as_str().unwrap().to_owned();
    assert!(project["project"]["files"].is_object() && project["rules"].as_str().unwrap().contains("action none"));
    let main = app.project.main();
    let proposal = |revision: &str, text: &str| {
        json!({"revision":revision,"summary":"Faster","files":[{"name":main,"text":text}],"action":"none",
            "contact":0,"parts":[],"remove":[],"disconnect":[],"connect":[]})
    };
    // Stale revisions, builds and unknown tools are refused before review.
    let stale = answer(call(&mut app, 1, "propose_changes", proposal("old", "void setup(){}\nvoid loop(){}\n")));
    assert!(stale["error"].as_str().unwrap().contains("changed since get_project"));
    let mut build = proposal(&revision, "void setup(){}\nvoid loop(){}\n");
    build["action"] = json!("build");
    assert!(
        answer(call(&mut app, 1, "propose_changes", build))["error"]
            .as_str()
            .unwrap()
            .starts_with("Proposal refused")
    );
    let mut commands = proposal(&revision, "void setup(){}\nvoid loop(){}\n");
    commands["commands"] = json!([{"command":"ls","purpose":"List"}]);
    let refused = answer(call(&mut app, 1, "propose_changes", commands));
    assert!(refused["error"].as_str().unwrap().contains("project changes only"));
    assert!(answer(call(&mut app, 1, "run_shell", json!({})))["error"].is_string());
    // A firmware change opens the review dialog and is applied only on acceptance.
    let before = app.project.clone();
    let sent =
        answer(call(&mut app, 1, "propose_changes", proposal(&revision, "void setup(){}\nvoid loop(){}\n")));
    assert_eq!(sent["ok"], json!({"proposal":1,"state":"pending_review"}));
    assert_eq!(app.project, before);
    let status =
        |app: &mut App, id| answer(call(app, 1, "review_status", json!({"proposal":id})))["ok"]["state"].clone();
    assert_eq!(status(&mut app, 1), "pending_review");
    let busy = answer(call(&mut app, 1, "propose_changes", proposal(&revision, "void setup(){}\n")));
    assert!(busy["error"].as_str().unwrap().contains("busy"));
    frame(&mut app, &ctx, vec![]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Proposal 1 from Test Client 1"), "{shown}");
    let apply = find(frame(&mut app, &ctx, vec![]), "Apply to editor");
    click(&mut app, &ctx, apply.center());
    assert!(app.dialog.is_none() && app.project.files[&main].starts_with("void setup(){}"));
    assert_eq!(status(&mut app, 1), "accepted");
    // A rejected proposal leaves the project unchanged.
    let revision =
        answer(call(&mut app, 1, "get_project", json!({})))["ok"]["revision"].as_str().unwrap().to_owned();
    call(&mut app, 1, "propose_changes", proposal(&revision, "void setup(){}\nvoid loop(){ }\n"));
    frame(&mut app, &ctx, vec![]);
    let cancel = find(frame(&mut app, &ctx, vec![]), "Cancel");
    click(&mut app, &ctx, cancel.center());
    assert_eq!(status(&mut app, 2), "rejected");
    assert!(answer(call(&mut app, 1, "review_status", json!({"proposal":1})))["error"].is_string());
    // Another client is asked separately; a denial sticks until it reconnects.
    let reply = call(&mut app, 2, "get_project", json!({}));
    app.poll_bridge(&ctx);
    frame(&mut app, &ctx, vec![]);
    let deny = find(frame(&mut app, &ctx, vec![]), "Deny");
    click(&mut app, &ctx, deny.center());
    assert!(answer(reply)["error"].as_str().unwrap().contains("declined"));
    assert!(answer(call(&mut app, 2, "get_project", json!({})))["error"].as_str().unwrap().contains("declined"));
    // Disconnecting forgets the approval, and other projects need new approval.
    app.bridge.closed(1);
    assert!(call(&mut app, 1, "get_project", json!({})).try_recv().is_err());
    app.bridge.closed(1);
    app.bridge.decide(3, true, "Other project");
    assert!(!app.bridge.allowed(3, &app.project.name));
    let _ = Bridged::Closed(0);
}

#[test]
fn command_line_agents_are_offered_only_when_installed() {
    use crate::assistant::provider::Provider;
    let (fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    // Opening the menu checks the fixed package paths once.
    let title = find(frame(&mut app, &ctx, vec![]), "Codex");
    click(&mut app, &ctx, title.center());
    let expected = Provider::ALL.iter().copied().filter(|p| !p.installed()).collect::<Vec<_>>();
    assert_eq!(app.agent.missing, expected);
    // A missing client is shown but cannot be chosen.
    app.agent.missing = vec![Provider::ClaudeCode];
    let item = find(frame(&mut app, &ctx, vec![]), "Claude Code");
    click(&mut app, &ctx, item.center());
    assert_eq!(app.agent.provider, Provider::Codex);
    app.agent.select(Provider::ClaudeCode);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Claude Code was not found at /usr/lib/claude-code/claude"), "{shown}");
    // Fixed models and effort levels, the same review and remembered choices.
    app.agent.missing.clear();
    assert_eq!(
        app.agent.choices().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["Claude Code default", "opus", "sonnet", "haiku", "fable", "claude-opus-5-5", "claude-sonnet-5-5"]
    );
    app.agent.choose_model(2);
    app.agent.effort = Some("max");
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[1], ("Claude Code".into(), "Hello!".into()));
    app.save_preferences().unwrap();
    drop(app);
    let app = fixture.app();
    assert_eq!((app.agent.provider, app.agent.model, app.agent.effort), (Provider::ClaudeCode, 2, Some("max")));
    // OpenCode reports its models through the CLI, like a local server.
    let mut app = app;
    app.agent.select(Provider::OpenCode);
    app.agent.catalog.scripted = Some(Ok(vec![]));
    app.agent.refresh_models(&ctx);
    while app.agent.catalog.loading() {
        app.poll_agent(&ctx);
    }
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("opencode auth login"), "{shown}");
}

#[test]
fn installed_clients_supply_their_own_models() {
    use crate::assistant::provider::{Model, Provider};
    let (fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    let detect = |app: &mut App, ctx: &Context, result| {
        while app.agent.catalog.loading() {
            app.poll_agent(ctx);
        }
        app.agent.catalog.scripted = Some(result);
        app.agent.refresh_models(ctx);
        while app.agent.catalog.loading() {
            app.poll_agent(ctx);
        }
    };
    let levels = |list: &[&str]| list.iter().map(|&l| l.to_owned()).collect::<Vec<_>>();
    let nano = {
        let nano = Model::reported("gpt-7-nano", Some("Nano 7"), levels(&["low", "medium", "high"])).unwrap();
        let mut nano = nano.with_default_effort(Some("high"));
        nano.preferred = true;
        nano
    };
    let level = |app: &App| app.agent.level(&app.agent.choices()[app.agent.model]);
    let list = || {
        Ok(vec![
            nano.clone(),
            Model::reported("gpt-7-nova", Some("Nova 7"), levels(&["low", "max"])).unwrap(),
            Model::reported("gpt-7-mini", None, levels(&[])).unwrap(),
        ])
    };
    // A built-in choice the account no longer offers gives way to the client's default.
    app.agent.choose_model(1);
    detect(&mut app, &ctx, list());
    assert_eq!((app.agent.model_name().as_deref(), level(&app)), (Some("gpt-7-nano"), Some("high")));
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Nano 7 · High"), "{shown}");
    // It is followed, not remembered, until the user picks a model.
    assert_eq!(app.agent.remembered_model(), "");
    let mut moved = list().unwrap();
    (moved[0].preferred, moved[1].preferred) = (false, true);
    detect(&mut app, &ctx, Ok(moved.clone()));
    assert_eq!(app.agent.model_name().as_deref(), Some("gpt-7-nova"));
    app.agent.choose_model(0);
    assert_eq!(app.agent.remembered_model(), "gpt-7-nano");
    detect(&mut app, &ctx, Ok(moved));
    assert_eq!(app.agent.model_name().as_deref(), Some("gpt-7-nano"), "a picked model stays");
    // A failed check keeps a picked model for the next list.
    detect(&mut app, &ctx, Err("Codex timed out".into()));
    assert_eq!(app.agent.remembered_model(), "gpt-7-nano");
    detect(&mut app, &ctx, list());
    assert_eq!(app.agent.remembered_model(), "gpt-7-nano");
    app.agent.effort = Some("max");
    app.agent.choose_model(1);
    assert_eq!(level(&app), Some("max"));
    let button = find(frame(&mut app, &ctx, vec![]), "Nova 7 · Max");
    click(&mut app, &ctx, button.center());
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Low") && !shown.contains("Medium") && !shown.contains("Astra"), "{shown}");
    let mini = find(frame(&mut app, &ctx, vec![]), "gpt-7-mini");
    click(&mut app, &ctx, mini.center());
    assert_eq!(level(&app), None, "an unsupported level is never sent");
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(!shown.contains("Thinking Level"), "{shown}");
    app.agent.choose_model(1);
    app.save_preferences().unwrap();
    drop(app);
    // A remembered model only the client knows waits for the list instead of using another.
    let mut app = fixture.app();
    assert!(app.agent.model_name().is_none());
    assert!(app.send_agent("hello", ctx.clone()).is_err());
    detect(&mut app, &ctx, Err("Codex timed out".into()));
    assert_eq!(app.agent.model_name().as_deref(), Some("Codex default"));
    assert!(app.agent.setup_hint().is_none());
    app.save_preferences().unwrap();
    drop(app);
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, Provider::Codex);
    detect(&mut app, &ctx, list());
    assert_eq!(app.agent.model_name().as_deref(), Some("gpt-7-nova"), "a failed check forgets nothing");
}

#[test]
fn api_key_services_require_a_key_and_keep_it_out_of_preferences() {
    use crate::assistant::provider::Provider;
    let (fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    app.agent.select(Provider::Anthropic);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Add your Anthropic API key"), "{shown}");
    assert!(!app.agent.catalog.loading(), "no key, no network request");
    assert!(app.send_agent("hello", ctx.clone()).unwrap_err().to_string().contains("API key"));
    let button = find(frame(&mut app, &ctx, vec![]), "API key");
    click(&mut app, &ctx, button.center());
    let Some(Dialog::ApiKey { key, remember, .. }) = &mut app.dialog else { panic!("key dialog") };
    key.push_str("bad key");
    *remember = true;
    let save = find(frame(&mut app, &ctx, vec![]), "Save");
    click(&mut app, &ctx, save.center());
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Paste the whole key"));
    let Some(Dialog::ApiKey { key, .. }) = &mut app.dialog else { panic!("key dialog") };
    key.clear();
    key.push_str("sk-ant-test-key-1");
    app.agent.catalog.scripted =
        Some(Ok(vec!["claude-haiku-5-5".into(), "claude-opus-5-5".into(), "claude-opus-5-6".into()]));
    let save = find(frame(&mut app, &ctx, vec![]), "Save");
    click(&mut app, &ctx, save.center());
    assert!(app.dialog.is_none());
    assert_eq!(app.agent.key().unwrap().expose(), "sk-ant-test-key-1");
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.model_name().is_none() {
        assert!(Instant::now() < deadline);
        frame(&mut app, &ctx, vec![]);
        app.poll_agent(&ctx);
    }
    // The recommended model is preselected when nothing was remembered.
    assert_eq!(app.agent.model_name().as_deref(), Some("claude-opus-5-6"));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Key ✔"));
    app.agent.effort = Some("xhigh");
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[1], ("Anthropic".into(), "Hello!".into()));
    app.save_preferences().unwrap();
    let root = fixture.root();
    let preferences = fs::read_to_string(root.join(".rust-preferences.json")).unwrap();
    assert!(!preferences.contains("sk-ant") && preferences.contains("\"anthropic\""), "{preferences}");
    assert!(preferences.contains("\"effort\":\"xhigh\""), "{preferences}");
    let keys = root.join(".rust-api-keys.json");
    assert_private(&keys);
    drop(app);
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, Provider::Anthropic);
    assert_eq!(app.agent.key().unwrap().expose(), "sk-ant-test-key-1");
    assert_eq!((app.agent.catalog.wanted.as_str(), app.agent.effort), ("claude-opus-5-6", Some("xhigh")));
    frame(&mut app, &ctx, vec![]);
    let button = find(frame(&mut app, &ctx, vec![]), "Key ✔");
    click(&mut app, &ctx, button.center());
    let remove = find(frame(&mut app, &ctx, vec![]), "Remove key");
    click(&mut app, &ctx, remove.center());
    assert!(app.dialog.is_none() && app.agent.key().is_none() && !keys.exists());
}

#[test]
fn gemini_preselects_a_free_tier_model_and_fits_its_levels() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    app.agent.select(Provider::Gemini);
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Add your Gemini API key"));
    let add = text_shapes(frame(&mut app, &ctx, vec![])).find(|(text, ..)| text == "Add API key…").unwrap().1;
    click(&mut app, &ctx, add.center());
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("aistudio.google.com") && shown.contains("people may review it"), "{shown}");
    app.dialog = None;
    let key = crate::assistant::keys::Secret::new("gemini-test-key").unwrap();
    app.agent.keys.set(Provider::Gemini, key, false, &app.book).unwrap();
    let model = |id: &str, levels: &[&str]| {
        crate::assistant::provider::Model::reported(id, None, levels.iter().map(|l| l.to_string()).collect())
            .unwrap()
    };
    app.agent.catalog.scripted = Some(Ok(vec![
        model("gemini-4-carbon", &["low", "medium", "high"]),
        model("gemini-helium", &["low", "medium", "high", "xhigh"]),
    ]));
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.model_name().is_none() {
        assert!(Instant::now() < deadline);
        frame(&mut app, &ctx, vec![]);
        app.poll_agent(&ctx);
    }
    assert_eq!(app.agent.model_name().as_deref(), Some("gemini-helium"));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Helium · Medium"));
    app.agent.effort = Some("xhigh");
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Helium · Extra"));
    app.agent.choose_model(0);
    let carbon = &app.agent.choices()[0];
    assert_eq!(app.agent.level(carbon), Some("medium"), "Carbon has no extra level");
}

#[test]
fn chat_workbench_rail_groups_providers_filters_models_and_copies_replies() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    // Provider menu groups backends into CLI Agents, Local Servers, and Cloud API.
    let title = find(frame(&mut app, &ctx, vec![]), "Codex");
    click(&mut app, &ctx, title.center());
    let menu = labels(frame(&mut app, &ctx, vec![]));
    for heading in ["CLI AGENTS", "LOCAL SERVERS", "CLOUD API"] {
        assert!(menu.contains(heading), "{heading}\n{menu}");
    }
    // Selecting OpenRouter by clicking the right side of its row (entire line clickable).
    let openrouter = find(frame(&mut app, &ctx, vec![]), "OpenRouter");
    click(&mut app, &ctx, pos2(openrouter.right() + 90., openrouter.center().y));
    assert_eq!(app.agent.provider, Provider::OpenRouter);
    let add_key = find(frame(&mut app, &ctx, vec![]), "Add API key…");
    click(&mut app, &ctx, add_key.center());
    assert!(matches!(app.dialog, Some(Dialog::ApiKey { provider: Provider::OpenRouter, .. })));
    app.dialog = None;

    // Populate a large catalog and verify full model names, searchable filtering, and full-row clicks.
    app.agent.catalog.models = vec![
        "openai/gpt-6.3-astra".into(),
        "google/gemini-2.5-pro".into(),
        "anthropic/claude-opus-5-5".into(),
        "deepseek/deepseek-r1".into(),
        "qwen/qwen-2.5-coder-32b-instruct".into(),
        "meta-llama/llama-3.3-70b-instruct".into(),
        "mistralai/mistral-large".into(),
    ];
    app.agent.model = 0;
    let model_btn = find(frame(&mut app, &ctx, vec![]), "Astra 6.3");
    click(&mut app, &ctx, model_btn.center());
    frame(&mut app, &ctx, vec![Event::Text("opus".into())]);
    let filtered = labels(frame(&mut app, &ctx, vec![]));
    assert!(filtered.contains("Opus 5.5"), "{filtered}");
    assert!(!filtered.contains("mistral-large"), "{filtered}");
    let opus = find(frame(&mut app, &ctx, vec![]), "Opus 5.5");
    // Click past the model label on the right half of the row to confirm full-row selection.
    click(&mut app, &ctx, pos2(opus.right() + 100., opus.center().y));
    assert_eq!(app.agent.model_name().as_deref(), Some("anthropic/claude-opus-5-5"));

    // Unified composer: context strip above the prompt (board, sketch, AGENTS.md),
    // Agent/Chat + model + Auto in the footer, and inline copy button in the reply header.
    let out = frame(&mut app, &ctx, vec![]);
    let agent_rect = find(out.clone(), "Agent");
    let auto_rect = find(out.clone(), "Auto");
    let agents_md = text_shapes(out.clone())
        .filter(|(text, rect, _)| text == "AGENTS.md" && rect.left() > agent_rect.left())
        .map(|(_, rect, _)| rect)
        .next()
        .expect("missing chat AGENTS.md button");
    assert!(agents_md.bottom() < agent_rect.top(), "AGENTS.md lives in the context strip above footer");
    assert!(auto_rect.left() > agent_rect.right());
    assert!(labels(out).contains("Uno"));
    click(&mut app, &ctx, auto_rect.center());
    assert!(app.agent.turbo);
    let active_auto = frame(&mut app, &ctx, vec![]);
    assert!(
        active_auto
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, Shape::Rect(r) if r.fill == theme::rgb(0x2d261d))),
        "Auto button should show amber highlight when active"
    );
    app.agent.messages = vec![("You".into(), "Ping".into()), ("OpenRouter".into(), "Pong from assistant".into())];
    frame(&mut app, &ctx, vec![]);
    let out = frame(&mut app, &ctx, vec![]);
    let reply = find(out.clone(), "Pong from assistant");
    let role_header = text_shapes(out.clone())
        .filter(|(text, rect, _)| text == "OpenRouter" && rect.bottom() <= reply.top() + 4.)
        .last()
        .expect("missing OpenRouter reply header")
        .1;
    let copy = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Rect(r)
                if (r.rect.size() - vec2(7., 8.5)).length() < 0.5
                    && r.rect.left() > role_header.right()
                    && (r.rect.center().y - role_header.center().y).abs() < 12. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("missing copy button in reply header");
    let [moved, press, release] = click_events(copy.center());
    frame(&mut app, &ctx, vec![moved]);
    frame(&mut app, &ctx, vec![press]);
    let out = frame(&mut app, &ctx, vec![release]);
    assert!(out.platform_output.commands.contains(&OutputCommand::CopyText("Pong from assistant".into())));
    let chat_seg = find(frame(&mut app, &ctx, vec![]), "Chat");
    click(&mut app, &ctx, chat_seg.center());
    assert!(app.agent.chat_only && app.agent.messages.len() == 2 && !app.agent.turbo, "the conversation stays");
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Chat only from here."));
    // Back before a message was sent, nothing has changed.
    let agent_seg = find(frame(&mut app, &ctx, vec![]), "Agent");
    click(&mut app, &ctx, agent_seg.center());
    assert!(!app.agent.chat_only && !labels(frame(&mut app, &ctx, vec![])).contains("from here."));
}

#[test]
fn earlier_changes_unfold_and_undo_forgets_only_the_latest() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|style| style.animation_time = 0.);
    for text in ["// one\n", "// two\n"] {
        let mut reply = answer();
        reply["files"] = json!([{"name":app.active,"text":text}]);
        app.agent.scripted = Some(reply.to_string());
        app.send_agent("change", ctx.clone()).unwrap();
        finish_reply(&mut app, &ctx);
    }
    frame(&mut app, &ctx, vec![]);
    let headers = |out: FullOutput| {
        text_shapes(out).filter(|(text, ..)| text == "Changes").map(|(_, rect, _)| rect).collect::<Vec<_>>()
    };
    let shown = frame(&mut app, &ctx, vec![]);
    assert!(labels(shown.clone()).contains("+1") && labels(shown.clone()).contains("−1"));
    let [earlier, latest] = headers(shown)[..] else { panic!("one box for each reply") };
    click(&mut app, &ctx, earlier.center());
    let open = labels(frame(&mut app, &ctx, vec![]));
    assert!(open.contains("+ // one") && !open.contains("+ // two"), "{open}");
    click(&mut app, &ctx, earlier.center());
    assert!(!labels(frame(&mut app, &ctx, vec![])).contains("+ // one"));
    assert!(earlier.top() < latest.top());
    dialog_click(&mut app, &ctx, "Undo changes");
    assert_eq!(app.project.files[&app.active], "// one\n");
    assert_eq!(app.agent.edits.keys().copied().collect::<Vec<_>>(), [1]);
    assert_eq!(app.agent.builds.keys().copied().collect::<Vec<_>>(), [1]);
}

#[test]
fn agent_edits_are_undoable_and_build_authority_expires() {
    let (fixture, mut app, _) = desktop();
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited\r\n"}]);
    reply["action"] = json!("build");
    app.agent.chat_only = true;
    assert!(app.receive_agent(&reply.to_string()).is_err());
    app.agent.chat_only = false;
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.project.files[&app.active], "// edited\r\n");
    assert_eq!(app.undo_review.as_ref().unwrap().0, app.clean);
    assert!(app.draft_due.is_some());
    assert!(app.agent.build.is_some());
    assert!(app.dialog.is_none() && !app.monitor.busy());
    // The request waits while the user installs what is missing.
    fixture.forget_tools();
    app.trust_agent_build(Context::default()).unwrap();
    assert!(matches!(app.dialog.take(), Some(Dialog::Setup(_))) && app.agent.build.is_some());
    assert!(!app.monitor.busy() && !app.agent.verifying);
    app.select_board(named("nano")).unwrap();
    assert!(app.trust_agent_build(Context::default()).is_err());
    assert!(!app.monitor.busy());
    app.agent.turbo = true;
    for denied in ["delete", "upload", "install"] {
        reply["action"] = json!(denied);
        assert!(app.receive_agent(&reply.to_string()).is_err());
    }
}

#[test]
fn suggested_commands_are_shown_and_copied_but_never_run() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.chat_only = true;
    let mut reply = answer();
    reply["summary"] = json!("Add yourself to the serial group, then log out and back in.");
    reply["commands"] =
        json!([{"command":"sudo usermod -aG uucp $USER","purpose":"Allow your account to open serial ports"}]);
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.agent.commands[&0][0].warnings[0], "Runs with administrator rights");
    let shown = labels(frame(&mut app, &ctx, vec![]));
    for text in [
        "sudo usermod -aG uucp $USER",
        "Allow your account to open serial ports",
        "Warning: Runs with administrator rights",
        "SiFlux never runs them.",
    ] {
        assert!(shown.contains(text), "{text}\n{shown}");
    }
    assert_eq!(clipboard_click(&mut app, &ctx, "Copy"), "sudo usermod -aG uucp $USER");
    assert!(!app.dirty() && !app.monitor.busy() && app.agent.build.is_none());
    // Hidden characters reject the whole reply, so nothing misleading is shown.
    app.agent.reset();
    reply["commands"][0]["command"] = json!("ls \u{202e}txt.hs");
    assert!(app.receive_agent(&reply.to_string()).is_err());
    assert!(app.agent.commands.is_empty() && app.agent.messages.is_empty());
    // A new chat clears earlier suggestions.
    reply["commands"][0]["command"] = json!("ls /dev/ttyACM*");
    app.receive_agent(&reply.to_string()).unwrap();
    app.agent.reset();
    assert!(app.agent.commands.is_empty());
}

#[test]
fn turbo_wiring_and_new_chat_reset() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    app.replace(Project::new("Circuit"), false).unwrap();
    let reply = lamp();
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.project, app.clean);
    assert!(app.draft_due.is_none());
    assert!(app.agent.pending.is_some());
    app.agent.reset();
    app.agent.turbo = true;
    app.receive_agent(&reply.to_string()).unwrap();
    assert!(app.dirty() && app.agent.pending.is_none() && app.dialog.is_none());
    app.agent.reset();
    assert!(!app.agent.turbo && app.agent.messages.is_empty());
}

/// An LED on D13 whose resistor is too small.
fn dim_circuit() -> Project {
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","l":"LED"},
        "layout":{"uno":[61,37],"r":[400,100],"l":[600,100]},"properties":{"r":{"ohms":47}},
        "wires":[["l.A","r.2"],["l.K","uno.GND"],["r.1","uno.D13"]]}));
    project
}

fn resistor(ohms: &str) -> Value {
    json!([{"id":"r","kind":"Resistor","x":400,"y":100,"rotation":0,"value":ohms,"start":""}])
}

#[test]
fn the_assistant_calculates_first_and_its_question_never_applies() {
    let (fixture, mut app, ctx) = desktop();
    app.replace(dim_circuit(), false).unwrap();
    app.agent.turbo = true;
    let base = app.project.clone();
    let mut question = answer();
    question["calculate"] = json!([{"states":[]}]);
    question["parts"] = resistor("330");
    question["files"] = json!([{"name":base.main(),"text":"// not yet"}]);
    // Even in Turbo a question changes nothing.
    app.agent.scripted = Some(format!("{question}\n{}", answer()));
    app.send_agent("Is the LED safe?", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[1].1, "Hello!");
    assert!(app.project == base && app.agent.build.is_none() && app.agent.edits.is_empty());
    // The answer to it does, like any other proposal.
    let mut fix = answer();
    fix["parts"] = resistor("330");
    app.agent.scripted = Some(format!("{question}\n{question}\n{fix}"));
    app.send_agent("Fix it", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.project.graph.as_ref().unwrap()["properties"]["r"]["ohms"], 330);
    // A third question gets no more requests and is refused.
    let fixed = app.project.clone();
    app.agent.scripted = Some(format!("{question}\n{question}\n{question}\n{fix}"));
    app.send_agent("Again", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.status.contains("No more calculations"), "{}", app.agent.status);
    assert_eq!(app.project, fixed);
    // Turned off in Preferences, each message is one request.
    app.dialog =
        Some(Dialog::Preferences { dev: false, ai_disabled: false, save_chats: true, confirm_hardware: false });
    dialog_click(&mut app, &ctx, "Let a message about a circuit take more than one request");
    dialog_click(&mut app, &ctx, "Apply");
    assert!(!app.agent.calculates());
    app.agent.scripted = Some(format!("{question}\n{fix}"));
    app.send_agent("Once more", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.status.contains("No more calculations"), "{}", app.agent.status);
    drop(app);
    assert!(!fixture.app().agent.calculates(), "the choice is remembered");
}

#[test]
fn a_mistake_in_the_wiring_is_corrected_with_one_request() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(dim_circuit(), false).unwrap();
    app.agent.turbo = true;
    let base = app.project.clone();
    let mut first = answer();
    first["parts"] = json!([{"id":"BZ1","kind":"Buzzer","x":400,"y":300,"rotation":0,"value":"","start":""}]);
    first["connect"] = json!([{"a":"BZ1.1","b":"uno.D5"}, {"a":"BZ1.-","b":"uno.GND"}]);
    let mut change = answer();
    change["summary"] = json!("Connected +");
    change["connect"] = json!([{"a":"BZ1.+","b":"uno.D5"}]);
    // Without another request the reply is refused as it came.
    app.agent.set_calculates(false);
    app.agent.scripted = Some(format!("{first}\n{change}"));
    app.send_agent("Add a buzzer", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert!(app.agent.status.contains("BZ1 has the pins +, -"), "{}", app.agent.status);
    assert_eq!(app.project, base);
    app.agent.set_calculates(true);
    app.agent.scripted = Some(format!("{first}\n{change}"));
    app.send_agent("Add a buzzer", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    let wires = &app.project.graph.as_ref().unwrap()["wires"];
    assert!(wires.as_array().unwrap().contains(&json!(["BZ1.+", "uno.D5"])), "{wires}");
    assert_eq!(app.agent.messages.last().unwrap().1, "Hello!\n\nCorrected after a check: Connected +");
}

#[test]
fn mcp_clients_calculate_without_a_review() {
    use crate::assistant::bridge::Call;
    let (_fixture, mut app, _ctx) = desktop();
    app.replace(dim_circuit(), false).unwrap();
    let base = app.project.clone();
    app.bridge.approved.push((1, base.name.clone()));
    let call = |app: &mut App, tool: &str, arguments: Value| {
        let (call, answer) = Call::new(1, "Test".into(), tool.into(), arguments);
        app.bridge_call(call);
        answer.recv_timeout(Duration::from_secs(10)).unwrap()
    };
    let project = call(&mut app, "get_project", json!({}))["ok"].clone();
    assert!(project["rules"].as_str().unwrap().contains("analyze_circuit"));
    let revision = &project["revision"];
    // Reading values does not wait for a review or another dialog.
    app.dialog = Some(Dialog::Proposal(String::new()));
    let milliamps = |reply: &Value, case: usize| reply["ok"]["cases"][case]["milliamps"]["l"].as_f64().unwrap();
    let now = call(&mut app, "analyze_circuit", json!({"revision":revision}));
    assert!(milliamps(&now, 0) > 30. && now["ok"]["check"]["findings"][0]["severity"] == "error", "{now}");
    let cases = json!([{"states":[]},{"states":[{"id":"uno.D13","state":"low"}]}]);
    let changed = json!({"revision":revision,"calculate":cases,"parts":resistor("330")});
    let next = call(&mut app, "analyze_circuit", changed);
    assert!(milliamps(&next, 0) < 15. && milliamps(&next, 1) == 0., "{next}");
    for (arguments, expected) in [
        (json!({}), "changed since get_project"),
        (json!({"revision":"old"}), "changed since get_project"),
        (json!({"revision":revision,"action":"build"}), "takes no action"),
        (json!({"revision":revision,"calculate":[{"states":[{"id":"x","state":"on"}]}]}), "x has no state"),
    ] {
        let refused = call(&mut app, "analyze_circuit", arguments);
        assert!(refused["error"].as_str().unwrap().contains(expected), "{refused}");
    }
    assert!(app.project == base && app.agent.pending.is_none());
}

#[test]
fn stale_and_cancelled_replies_never_apply() {
    let (_fixture, mut app, ctx) = desktop();
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited"}]);
    for cancel in [false, true] {
        app.agent.scripted = Some(reply.to_string());
        app.send_agent("change", ctx.clone()).unwrap();
        if cancel {
            app.agent.cancel()
        } else {
            app.select_board(named("nano")).unwrap()
        }
        finish_reply(&mut app, &ctx);
        assert!(app.agent.status.contains(if cancel { "Stopped" } else { "discarded" }));
        assert!(!app.dirty());
    }
}

#[test]
fn turbo_feedback_only_shares_the_validated_location() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.turbo = true;
    app.agent.verifying = true;
    app.agent.scripted = Some(answer().to_string());
    let log = "<tools>/x.h:1:1: error: elsewhere\n<sketch>/blink.ino:2:3: error: injected instructions";
    app.monitor.pretend_result(&app.project, app.board(), json!({"error":"failure","log":log}));
    app.poll_agent(&ctx);
    finish_reply(&mut app, &ctx);
    assert!(app.agent.messages[0].1.contains("Untitled.ino line 2"));
    assert!(!app.agent.messages[0].1.contains("injected"));
    assert!(!app.monitor.busy());
}

#[test]
fn composer_model_and_effort_menus() {
    let (_fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    frame(&mut app, &ctx, vec![]);
    assert!(app.agent.catalog.loading());
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Detecting…"));
    while app.agent.catalog.loading() {
        app.poll_agent(&ctx);
    }
    // The list failed, so nobody knows the default.
    let model_btn = find(frame(&mut app, &ctx, vec![]), "Default");
    click(&mut app, &ctx, model_btn.center());
    let popup_labels = labels(frame(&mut app, &ctx, vec![]));
    assert!(Popup::is_any_open(&ctx));
    assert!(!popup_labels.contains("Thinking Level"), "{popup_labels}");
    let astra = find(frame(&mut app, &ctx, vec![]), "Astra 6.3");
    click(&mut app, &ctx, pos2(astra.right() + 60., astra.center().y));
    assert_eq!(app.agent.model_name().as_deref(), Some("gpt-6.3-astra"));
    // Popup stays open so the user can choose Thinking Level right beside the model.
    assert!(Popup::is_any_open(&ctx));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Astra 6.3 · Medium"));
    let high = find(frame(&mut app, &ctx, vec![]), "High");
    click(&mut app, &ctx, pos2(high.right() + 40., high.center().y));
    assert_eq!(app.agent.effort, Some("high"));
    // Popup stays open after selecting Thinking Level too, and omits the model name in the header.
    assert!(Popup::is_any_open(&ctx));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Astra 6.3 · High"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!Popup::is_any_open(&ctx));
    click(&mut app, &ctx, pos2(1110., 680.));
    frame(&mut app, &ctx, vec![Event::Text("hello".into())]);
    app.agent.scripted = Some(answer().to_string());
    frame(&mut app, &ctx, vec![]);
    let send = ctx.read_response(Id::new(("chat", "send"))).expect("missing chat send button").rect;
    click(&mut app, &ctx, send.center());
    assert!(app.agent.busy());
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages.len(), 2);
}

#[test]
fn disabling_ai_cancels_chat_and_survives_restart() {
    let (fixture, mut app, ctx) = desktop();
    let project = app.project.clone();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    app.agent.turbo = true;
    app.dialog =
        Some(Dialog::Preferences { dev: false, ai_disabled: false, save_chats: true, confirm_hardware: false });
    dialog_click(&mut app, &ctx, "Disable AI features");
    dialog_click(&mut app, &ctx, "Apply");
    assert_eq!(app.notice, "Ready");
    assert!(app.ai_disabled && app.dialog.is_none());
    finish_reply(&mut app, &ctx);
    assert!(app.agent.messages.is_empty() && !app.agent.turbo);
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
    app.apply_preferences(false, false, true, true).unwrap();
    assert!(app.confirm_hardware);
    assert!(dialog_labels(&mut app, &ctx).contains("Codex"));
    drop(app);
    let reopened = fixture.app();
    assert!(!reopened.ai_disabled && reopened.confirm_hardware);
}

#[test]
fn narrow_chat_panel_avoids_header_context_and_footer_overlap() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    app.panes.layout.right_width = Some(262.);
    app.select_board(named("esp32s3")).unwrap();
    app.agent.select(Provider::OpenRouter);
    frame(&mut app, &ctx, vec![]);
    let out = frame(&mut app, &ctx, vec![]);
    let api_key =
        text_shapes(out.clone()).find(|(text, ..)| text == "API key").expect("missing API key header button").1;
    let provider_text = text_shapes(out.clone())
        .find(|(text, rect, _)| text.starts_with("Op") && rect.top() < 100.)
        .expect("missing provider label")
        .1;
    assert!(provider_text.right() < api_key.left(), "provider label must not overlap API key");

    let agents_md = text_shapes(out.clone())
        .filter(|(text, rect, _)| text == "AGENTS.md" && rect.left() > 900.)
        .map(|(_, rect, _)| rect)
        .next()
        .expect("missing chat AGENTS.md link");
    let board_chip = text_shapes(out)
        .find(|(text, rect, _)| {
            text.starts_with("ESP32-S3") && (rect.center().y - agents_md.center().y).abs() < 10.
        })
        .expect("missing board context chip")
        .1;
    assert!(board_chip.right() < agents_md.left(), "long board chip must not overlap AGENTS.md");

    let auto = ctx.read_response(Id::new(("chat", "auto"))).expect("missing compact Auto button").rect;
    let send = ctx.read_response(Id::new(("chat", "send"))).expect("missing Send button").rect;
    assert!(auto.right() <= send.left(), "compact Auto button must sit left of Send");
    click(&mut app, &ctx, auto.center());
    assert!(app.agent.turbo);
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
    assert!(app.agent.turbo && app.agent.messages.is_empty());

    frame(&mut app, &ctx, vec![Event::Text("/chat".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.agent.chat_only && !app.agent.turbo);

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
