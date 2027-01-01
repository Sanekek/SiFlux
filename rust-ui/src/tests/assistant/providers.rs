use super::super::*;
use crate::project::Edit;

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

#[test]
fn external_apps_are_set_up_from_the_provider_menu_or_preferences() {
    use crate::assistant::bridge::Call;
    let (fixture, mut app, ctx) = desktop();
    let runtime = fixture.plain();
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
    if cfg!(target_os = "linux") {
        assert!(shown.contains("Claude Code was not found at /usr/lib/claude-code/claude"), "{shown}");
    } else {
        assert!(shown.contains("Claude Code was not found. Install the official Claude Code CLI"), "{shown}");
    }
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
