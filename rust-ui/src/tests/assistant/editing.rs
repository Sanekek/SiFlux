use super::super::*;
use crate::app::dialogs::ApiKey;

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
