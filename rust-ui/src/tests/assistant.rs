//! Headless UI tests for the assistant sidebar, providers, MCP bridge and chat features.
//!
//! Sections: layout/markdown and local/MCP providers; CLI agents and API key store/dialog;
//! workbench rail, undo and suggested commands; circuit calculation and auto-correction; slash
//! commands, secret hiding, queued follow-ups, streaming and image attachments.
use super::*;
use crate::{app::dialogs::ApiKey, assistant::keys::tests::Fake, project::Edit};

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
    app.agent.build = Some((app.project.clone(), app.board(), Action::Build));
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
    click_switch(&mut app, &ctx);
    app.poll_bridge(&ctx);
    assert!(app.bridge.listening(), "{:?}", app.bridge.error);
    assert_eq!(app.external_apps_status().0, "On");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("What apps may do") && shown.contains("External apps on"), "{shown}");
    dialog_click(&mut app, &ctx, "Copy setup");
    assert!(dialog_labels(&mut app, &ctx).contains("Copied"));
    // The bar that asks is behind the window, so it has the buttons too.
    let ask = |app: &mut App, connection, name: &str| {
        let (call, answer) = Call::new(connection, name.into(), "get_project".into(), json!({}));
        app.bridge_call(call);
        app.poll_bridge(&ctx);
        answer
    };
    let reply = ask(&mut app, 1, "Cursor 3");
    close_window(&mut app, &ctx);
    assert!(dialog_labels(&mut app, &ctx).contains("Cursor 3 needs permission to access your project."));
    dialog_click(&mut app, &ctx, "External apps on");
    let allow = text_shapes(frame(&mut app, &ctx, vec![])).filter(|(text, ..)| text == "Allow").nth(1).unwrap().1;
    click(&mut app, &ctx, allow.center());
    assert!(reply.try_recv().unwrap()["ok"].is_object());
    close_window(&mut app, &ctx);
    assert!(!dialog_labels(&mut app, &ctx).contains("needs permission"));
    // The status bar leads back to the window, which names the client.
    dialog_click(&mut app, &ctx, "External apps on");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Cursor 3") && shown.contains("\nEdits\n"), "{shown}");
    // A failed save changes nothing.
    let blocked = fixture.root().join(".rust-preferences.tmp");
    fs::create_dir(&blocked).unwrap();
    click_switch(&mut app, &ctx);
    assert!(app.bridge.enabled);
    fs::remove_dir(&blocked).unwrap();
    close_window(&mut app, &ctx);
    assert!(app.dialog.is_none());
    // From Preferences it leads back there, even when a client asks.
    app.dialog = Some(Dialog::Preferences(Default::default()));
    dialog_click(&mut app, &ctx, "Assistant");
    dialog_click(&mut app, &ctx, "Set up…");
    close_window(&mut app, &ctx);
    assert!(matches!(app.dialog, Some(Dialog::Preferences(_))));
    dialog_click(&mut app, &ctx, "Set up…");
    let reply = ask(&mut app, 2, "Claude");
    close_window(&mut app, &ctx);
    assert!(matches!(app.dialog, Some(Dialog::Preferences(_))) && reply.try_recv().is_err());
    app.dialog = None;
    dialog_click(&mut app, &ctx, "Don’t allow");
    assert!(reply.try_recv().unwrap()["error"].is_string());
    open(&mut app);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Declined until it reconnects"), "{shown}");
    click_switch(&mut app, &ctx);
    app.poll_bridge(&ctx);
    assert!(!app.bridge.listening() && app.bridge.clients.is_empty());
    drop(app);
    assert!(!fixture.app().bridge.enabled, "turning it off is remembered");
}

#[test]
fn mcp_clients_need_access_and_every_change_can_be_undone() {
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
    assert_eq!(app.bridge.asks(), Some((1, "Test Client 1")));
    frame(&mut app, &ctx, vec![]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Test Client 1 needs permission to access your project."), "{shown}");
    let allow = find(frame(&mut app, &ctx, vec![]), "Allow");
    click(&mut app, &ctx, allow.center());
    let project = answer(reply)["ok"].clone();
    let revision = project["revision"].as_str().unwrap().to_owned();
    assert!(project["project"]["files"].is_object() && project["rules"].as_str().unwrap().contains("action none"));
    let main = app.project.main();
    let change = |revision: &str, text: &str| {
        json!({"revision":revision,"summary":"Faster","files":[{"name":main,"text":text}],"action":"none",
            "contact":0,"parts":[],"remove":[],"disconnect":[],"connect":[]})
    };
    // Stale revisions, builds and unknown tools change nothing.
    let base = app.project.clone();
    let stale = answer(call(&mut app, 1, "change_project", change("old", "void setup(){}\nvoid loop(){}\n")));
    assert!(stale["error"].as_str().unwrap().contains("changed since get_project"));
    let mut build = change(&revision, "void setup(){}\nvoid loop(){}\n");
    build["action"] = json!("build");
    let refused = answer(call(&mut app, 1, "change_project", build));
    assert!(refused["error"].as_str().unwrap().starts_with("Change refused"));
    let mut commands = change(&revision, "void setup(){}\nvoid loop(){}\n");
    commands["commands"] = json!([{"command":"ls","purpose":"List"}]);
    let refused = answer(call(&mut app, 1, "change_project", commands));
    assert!(refused["error"].as_str().unwrap().contains("project changes only"));
    assert!(answer(call(&mut app, 1, "run_shell", json!({})))["error"].is_string());
    app.dialog = Some(Dialog::Info("Title", "Text"));
    let busy = answer(call(&mut app, 1, "change_project", change(&revision, "void setup(){}\n")));
    assert!(busy["error"].as_str().unwrap().contains("busy"));
    app.dialog = None;
    assert_eq!(app.project, base);
    // A change is there at once, unsaved and marked. Its answer has the revision for the next one.
    app.book.trust(&app.project).unwrap();
    app.vouch();
    let first = answer(call(&mut app, 1, "change_project", change(&revision, "void setup(){}\nvoid loop(){}\n")));
    assert!(app.project.files[&main].starts_with("void setup(){}") && app.dirty() && app.trusts());
    assert!(app.dialog.is_none() && !app.monitor.busy() && app.agent.build.is_none());
    frame(&mut app, &ctx, vec![]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Test Client 1 changed your project.") && shown.contains("to review"), "{shown}");
    let revision = first["ok"]["revision"].as_str().unwrap();
    let after = app.project.clone();
    let second = answer(call(&mut app, 1, "change_project", change(revision, "void setup(){}\nvoid loop(){ }\n")));
    assert_ne!(second["ok"]["revision"], first["ok"]["revision"]);
    // The status bar undoes the last one.
    assert!(app.can_undo());
    app.undo();
    assert_eq!((&app.project, app.notice.as_str()), (&after, "Undone"));
    assert!(!app.can_undo());
    // Another client is asked separately; a denial sticks until it reconnects.
    let reply = call(&mut app, 2, "get_project", json!({}));
    app.poll_bridge(&ctx);
    frame(&mut app, &ctx, vec![]);
    let deny = find(frame(&mut app, &ctx, vec![]), "Don’t allow");
    click(&mut app, &ctx, deny.center());
    assert!(answer(reply)["error"].as_str().unwrap().contains("declined"));
    assert!(answer(call(&mut app, 2, "get_project", json!({})))["error"].as_str().unwrap().contains("declined"));
    // Disconnecting forgets the approval, and other projects need new approval.
    app.bridge.closed(1);
    assert!(call(&mut app, 1, "get_project", json!({})).try_recv().is_err());
    app.poll_bridge(&ctx);
    assert!(app.bridge.asks().is_some());
    app.bridge.closed(1);
    assert!(app.bridge.asks().is_none(), "nobody waits for an answer any more");
    // An answer after the call timed out counts for the next one.
    drop(call(&mut app, 4, "get_project", json!({})));
    app.poll_bridge(&ctx);
    app.bridge.parked.clear();
    app.poll_bridge(&ctx);
    dialog_click(&mut app, &ctx, "Allow");
    assert!(answer(call(&mut app, 4, "get_project", json!({})))["ok"].is_object());
    app.replace(Project::new("Sketch"), false).unwrap();
    assert!(call(&mut app, 4, "get_project", json!({})).try_recv().is_err(), "also with the same name");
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
    let Some(Dialog::ApiKey(ApiKey { key, remember, .. })) = &mut app.dialog else { panic!("key dialog") };
    key.push_str("bad key");
    *remember = true;
    let save = find(frame(&mut app, &ctx, vec![]), "Save");
    click(&mut app, &ctx, save.center());
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Paste the whole key"));
    // The field has the focus, so typing goes on right away and Enter saves.
    let Some(Dialog::ApiKey(ApiKey { key, .. })) = &mut app.dialog else { panic!("key dialog") };
    key.clear();
    frame(&mut app, &ctx, vec![Event::Text("sk-ant-test-key-1".into())]);
    app.agent.catalog.scripted =
        Some(Ok(vec!["claude-haiku-5-5".into(), "claude-opus-5-5".into(), "claude-opus-5-6".into()]));
    frame(&mut app, &ctx, vec![super::key(Key::Enter, Modifiers::NONE)]);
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
    // Windows does not let anyone read the lock file while the app is open.
    drop(app);
    let mut files = fs::read_dir(&root).unwrap().map(|file| file.unwrap().path()).filter(|path| path.is_file());
    assert!(files.all(|file| !String::from_utf8_lossy(&fs::read(file).unwrap()).contains("sk-ant")));
    // The next start waits for the password store without asking for another key.
    let store = Fake::of_this_test();
    let shelf = store.shelf();
    assert_eq!(shelf.keys["anthropic"], "sk-ant-test-key-1");
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, Provider::Anthropic);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Opening key…") && !shown.contains("Add your Anthropic"), "{shown}");
    let early = app.send_agent("hello", ctx.clone()).unwrap_err().to_string();
    assert!(early.contains("has not opened your Anthropic key yet"), "{early}");
    drop(shelf);
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.agent.key().is_none() {
        assert!(Instant::now() < deadline);
        app.poll_agent(&ctx);
    }
    assert_eq!(app.agent.key().unwrap().expose(), "sk-ant-test-key-1");
    assert_eq!((app.agent.catalog.wanted.as_str(), app.agent.effort), ("claude-opus-5-6", Some("xhigh")));
    frame(&mut app, &ctx, vec![]);
    let button = find(frame(&mut app, &ctx, vec![]), "Key ✔");
    click(&mut app, &ctx, button.center());
    let remove = find(frame(&mut app, &ctx, vec![]), "Remove key");
    click(&mut app, &ctx, remove.center());
    assert!(app.dialog.is_none() && app.agent.key().is_none());
    eframe::App::on_exit(&mut app, None);
    assert!(store.shelf().keys.is_empty());
    assert!(!fs::read_to_string(root.join(".rust-preferences.json")).unwrap().contains(r#"["anthropic"]"#));
}

#[test]
fn a_password_store_that_fails_is_explained() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    let store = Fake::of_this_test();
    (store.shelf().broken, store.shelf().absent) = (Some("This desktop has no password store."), true);
    let settle = |app: &mut App, done: &dyn Fn(&App) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(app) {
            assert!(Instant::now() < deadline);
            app.poll_agent(&ctx);
        }
    };
    app.agent.select(Provider::Anthropic);
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    settle(&mut app, &|app| app.agent.keys.absent.is_some());
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("No password store found."), "{shown}");
    dialog_click(&mut app, &ctx, "Remember in password store");
    let Some(Dialog::ApiKey(ApiKey { remember, .. })) = &app.dialog else { panic!("key dialog") };
    assert!(!remember, "nothing promises to remember the key");
    app.dialog = None;

    // A store that only fails for now does not turn into a removal.
    (store.shelf().broken, store.shelf().absent) = (Some("It did not answer."), false);
    store.shelf().keys.insert("anthropic".into(), "sk-ant-test-key-1".into());
    app.agent.keys.restore(&["anthropic".into()], &[]);
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    settle(&mut app, &|app| app.agent.keys.absent.is_none());
    dialog_click(&mut app, &ctx, "Save");
    assert!(app.dialog.is_none() && app.agent.keys.remembered(Provider::Anthropic));
    assert!(!store.shelf().calls.contains(&"delete".to_owned()));

    // A keyring without a password is no protection, and the window says so.
    (store.shelf().broken, store.shelf().plain) = (None, true);
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    settle(&mut app, &|app| app.agent.keys.plain);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Not encrypted: your keyring has no password."), "{shown}");
    app.dialog = None;
    store.shelf().broken = Some("It stayed locked.");

    // A key that the store does not hand over can be asked for again. This is a new start, so that no
    // earlier answer comes late.
    app.agent.keys = Default::default();
    app.agent.keys.restore(&["anthropic".into()], &[]);
    frame(&mut app, &ctx, vec![]);
    settle(&mut app, &|app| app.agent.setup_hint().is_some());
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Your saved Anthropic key is not available."), "{shown}");
    store.shelf().broken = None;
    let again = text_shapes(frame(&mut app, &ctx, vec![])).find(|(text, ..)| text == "Try again").unwrap().1;
    click(&mut app, &ctx, again.center());
    settle(&mut app, &|app| app.agent.key().is_some());

    // Saving without a change leaves the store alone.
    store.shelf().calls.clear();
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    dialog_click(&mut app, &ctx, "Save");
    eframe::App::on_exit(&mut app, None);
    assert!(app.dialog.is_none() && !store.shelf().calls.iter().any(|call| call == "write" || call == "delete"));
}

/// A key in a plain file is a risk also for someone who no longer uses the assistant.
#[test]
fn plain_keys_move_to_the_password_store_without_ai_features() {
    let (fixture, mut app, ctx) = desktop();
    let path = fixture.root().join(".rust-api-keys.json");
    embedded_lab::platform::create_file(&path).unwrap();
    fs::write(&path, r#"{"anthropic":"sk-ant-test-key-1"}"#).unwrap();
    app.ai_disabled = true;
    let deadline = Instant::now() + Duration::from_secs(20);
    while path.exists() {
        assert!(Instant::now() < deadline);
        app.poll_agent(&ctx);
    }
    assert!(app.notice.contains("moved"), "{}", app.notice);
    assert_eq!(Fake::of_this_test().shelf().keys["anthropic"], "sk-ant-test-key-1");
}

#[test]
fn a_typed_key_is_gone_with_its_window() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    let typed = |app: &App| match &app.dialog {
        Some(Dialog::ApiKey(ApiKey { key, .. })) => key.to_string(),
        _ => panic!("key dialog"),
    };
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("sk-ant-one".into())]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(typed(&app), "sk-ant-one");
    // As when the title bar closes SiFlux.
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Cancel");
    app.open_api_key_dialog(Provider::OpenAi, &ctx);
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("x".into())]);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![super::key(Key::Z, Modifiers::COMMAND)]);
    }
    assert!(!typed(&app).contains("ant"), "{}", typed(&app));
}

#[test]
fn api_key_dialog_shows_link_remember_switch_saved_pill_and_close() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let shown = dialog_labels(&mut app, &ctx);
    for expected in [
        "Anthropic API key",
        "platform.claude.com ↗",
        "Only sent to api.anthropic.com over TLS.",
        "Remember in password store",
        "Save",
        "Cancel",
    ] {
        assert!(shown.contains(expected), "{expected} missing from {shown}");
    }
    assert!(!shown.contains("\nSaved\n"), "no Saved pill before a key exists: {shown}");

    // Clicking Remember in password store toggles persistence.
    let before = match &app.dialog {
        Some(Dialog::ApiKey(ApiKey { remember, .. })) => *remember,
        _ => panic!("key dialog"),
    };
    dialog_click(&mut app, &ctx, "Remember in password store");
    let after = match &app.dialog {
        Some(Dialog::ApiKey(ApiKey { remember, .. })) => *remember,
        _ => panic!("key dialog"),
    };
    assert_ne!(before, after);

    // Header × closes cleanly.
    dialog_click(&mut app, &ctx, "×");
    assert!(app.dialog.is_none());

    // Saving a key (with Remember on) shows the Saved pill and Remove key on reopen;
    // toggling visibility keeps the typed key and lets Enter save right away.
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let out = frame(&mut app, &ctx, vec![]);
    let hint_rect = text_shapes(out).find(|(s, ..)| s == "Paste key…").unwrap().1;
    // Click the eye toggle button to the right of the input text, then type and hit Enter.
    let eye_pos = pos2(hint_rect.left() + 375., hint_rect.center().y);
    frame(&mut app, &ctx, vec![Event::Text("sk-ant-option-a-key".into())]);
    click(&mut app, &ctx, eye_pos);
    let Some(Dialog::ApiKey(ApiKey { key, .. })) = &app.dialog else { panic!("key dialog") };
    assert_eq!(key.as_str(), "sk-ant-option-a-key");
    frame(&mut app, &ctx, vec![super::key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none(), "Enter saves even after clicking the reveal eye button");
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let reopened = dialog_labels(&mut app, &ctx);
    assert!(reopened.lines().any(|l| l == "Session only") && reopened.contains("Remove key"), "{reopened}");
    // Switching Remember on and saving updates the header pill to Saved.
    dialog_click(&mut app, &ctx, "Remember in password store");
    dialog_click(&mut app, &ctx, "Save");
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let persisted = dialog_labels(&mut app, &ctx);
    assert!(persisted.lines().any(|l| l == "Saved") && persisted.contains("Remove key"), "{persisted}");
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
    assert!(matches!(app.dialog, Some(Dialog::ApiKey(ApiKey { provider: Provider::OpenRouter, .. }))));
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

    // When a CLI provider falls back to its built-in Default after a failed model check,
    // opening the model dropdown surfaces the error inside the popup.
    app.agent.select(Provider::Antigravity);
    app.agent.catalog.scripted = Some(Err("Antigravity is signed out. Run `agy login` in a terminal.".into()));
    app.agent.refresh_models(&ctx);
    while app.agent.catalog.loading() {
        app.agent.poll_models(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    let default_btn = find(frame(&mut app, &ctx, vec![]), "Default");
    app.agent.catalog.scripted = Some(Err("Antigravity is signed out. Run `agy login` in a terminal.".into()));
    click(&mut app, &ctx, default_btn.center());
    let popup_text = labels(frame(&mut app, &ctx, vec![]));
    assert!(popup_text.contains("Antigravity is signed out"), "{popup_text}");
    click(&mut app, &ctx, default_btn.center());
    app.agent.select(Provider::OpenRouter);
    app.agent.catalog.models = vec!["anthropic/claude-opus-5-5".into()];
    app.agent.model = 0;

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
    assert!(app.agent.auto.on, "it is on from the start");
    let active_auto = frame(&mut app, &ctx, vec![]);
    assert!(
        active_auto
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, Shape::Rect(r) if r.fill == theme::rgb(0x2d261d))),
        "Auto button should show amber highlight when active"
    );
    click(&mut app, &ctx, auto_rect.center());
    assert!(!app.agent.auto.on);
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
    assert!(app.agent.chat_only && app.agent.messages.len() == 2, "the conversation stays");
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
    app.start_agent_build(&Context::default()).unwrap();
    assert!(matches!(app.dialog.take(), Some(Dialog::Setup(_))) && app.agent.build.is_some());
    assert!(!app.monitor.busy() && !app.agent.verifying());
    app.select_board(named("nano")).unwrap();
    assert!(app.start_agent_build(&Context::default()).is_err());
    assert!(!app.monitor.busy());
    for denied in ["delete", "erase", "install"] {
        reply["action"] = json!(denied);
        assert!(app.receive_agent(&reply.to_string()).is_err());
    }
    // An upload only waits for the user, and external apps cannot even ask for one.
    reply["action"] = json!("upload");
    assert!(app.project.response(&reply.to_string(), false, false).is_err());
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
    let base = app.project.clone();
    let mut question = answer();
    question["calculate"] = json!([{"states":[]}]);
    question["parts"] = resistor("330");
    question["files"] = json!([{"name":base.main(),"text":"// not yet"}]);
    // A question changes nothing.
    app.agent.scripted = Some(format!("{question}\n{}", answer()));
    app.send_agent("Is the LED safe?", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[1].1, "Hello!");
    assert!(app.project == base && app.agent.build.is_none() && app.agent.edits.is_empty());
    // The answer to it does, like any other reply.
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
    app.dialog = Some(Dialog::Preferences(Default::default()));
    dialog_click(&mut app, &ctx, "Assistant");
    dialog_click(&mut app, &ctx, "Calculate before answering");
    close_window(&mut app, &ctx);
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
fn mcp_clients_calculate_without_a_change() {
    use crate::assistant::bridge::Call;
    let (_fixture, mut app, _ctx) = desktop();
    app.replace(dim_circuit(), false).unwrap();
    let base = app.project.clone();
    app.bridge.approved.push(1);
    let call = |app: &mut App, tool: &str, arguments: Value| {
        let (call, answer) = Call::new(1, "Test".into(), tool.into(), arguments);
        app.bridge_call(call);
        answer.recv_timeout(Duration::from_secs(10)).unwrap()
    };
    let project = call(&mut app, "get_project", json!({}))["ok"].clone();
    assert!(project["rules"].as_str().unwrap().contains("analyze_circuit"));
    let revision = &project["revision"];
    // Reading values does not wait for a dialog.
    app.dialog = Some(Dialog::Info("Title", "Text"));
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
    assert!(app.project == base);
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
