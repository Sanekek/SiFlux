use super::*;

#[test]
fn allowed_apps_edit_without_a_question() {
    let (fixture, mut app, ctx) = apps();
    app.bridge.approved.clear();
    app.bridge.denied = vec![2];
    let waits = call(&mut app, 1, "get_project", json!({}));
    app.poll_bridge(&ctx);
    assert!(app.bridge.asks().is_some());
    set_permission(&mut app, &ctx, "Edit project", "Allow");
    ok(&waits);
    ok(&call(&mut app, 2, "get_project", json!({})));
    ok(&call(&mut app, 3, "get_project", json!({})));
    app.poll_bridge(&ctx);
    assert!(app.bridge.asks().is_none());
    // The apps lose their access when the user wants to be asked again.
    set_permission(&mut app, &ctx, "Edit project", "Ask");
    let waits = call(&mut app, 1, "get_project", json!({}));
    app.poll_bridge(&ctx);
    assert!(app.bridge.asks().is_some() && waits.try_recv().is_err());
    // The question ends too if the app has given up its call meanwhile.
    app.bridge.parked.clear();
    set_permission(&mut app, &ctx, "Edit project", "Allow");
    assert!(app.bridge.asks().is_none());
    set_permission(&mut app, &ctx, "Edit project", "Ask");
    // What the user chose is remembered.
    set_permission(&mut app, &ctx, "Upload to a board", "Allow");
    drop(app);
    let rules = fixture.app().bridge.rules;
    assert!(rules.upload && !rules.edit && !rules.build);
}

#[test]
fn a_permission_that_cannot_be_saved_does_not_count() {
    let (fixture, mut app, ctx) = apps();
    std::fs::create_dir(fixture.root().join(".rust-preferences.tmp")).unwrap();
    set_permission(&mut app, &ctx, "Upload to a board", "Allow");
    assert!(!app.bridge.rules.upload);
}

#[test]
fn allowed_apps_build_what_was_made_here() {
    let run = |app: &mut App, ctx: &Context| {
        let revised = revision(app, 1);
        let reply = call(app, 1, "run_project", json!({"revision":revised,"action":"build"}));
        app.poll_bridge(ctx);
        reply
    };
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    app.new_project("Sketch");
    app.bridge.approved = vec![1];
    let _reply = run(&mut app, &ctx);
    assert!(app.bridge.runs.undecided().is_some() && !app.monitor.busy());
    // It goes on once the window is closed, so nothing opens behind it.
    set_permission(&mut app, &ctx, "Build and simulate", "Allow");
    assert!(app.bridge.runs.undecided().is_some());
    app.poll_bridge(&ctx);
    if embedded_lab::platform::limits_files() {
        assert!(app.trusted_record() && app.dialog.is_none(), "{}", app.notice);
    } else {
        assert!(app.dialog.is_some() && !app.trusted_record(), "there is more to read first");
    }
    app.monitor.cancel();
    wait(&mut app, &ctx, |app| !app.monitor.busy());
    // A folder can be from anyone, also as a copy, and so can what another program changed.
    save_sketch(&app.book, "Downloaded");
    let asks = |app: &mut App| {
        app.dialog = None;
        app.bridge.approved = vec![1];
        let _reply = run(app, &ctx);
        assert!(app.bridge.runs.undecided().is_some() && !app.monitor.busy() && !app.trusts());
    };
    for saved in [true, false] {
        let mut project = app.book.open("Downloaded").unwrap();
        project.files.insert(project.main(), format!("// {saved}\n"));
        app.choose(project, saved);
        asks(&mut app);
    }
    app.new_project("Sketch");
    assert!(app.made_here());
    app.project.files.insert(app.project.main(), "// other program\n".into());
    app.edited();
    asks(&mut app);
}

#[test]
fn an_app_without_access_gets_nothing_more() {
    let (_fixture, mut app, ctx) = apps();
    set_permission(&mut app, &ctx, "Edit project", "Allow");
    set_permission(&mut app, &ctx, "Upload to a board", "Allow");
    let reply = ask_from_app(&mut app, &ctx, 1);
    assert!(app.monitor.busy());
    set_permission(&mut app, &ctx, "Edit project", "Ask");
    assert!(error(&reply).contains("ended the access") && app.bridge.runs.upload_asks().is_none());
    wait(&mut app, &ctx, |app| !app.monitor.busy());
    // Also between the checks and the upload.
    app.bridge.approved = vec![1];
    let reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    assert!(app.agent.uploads.sending());
    set_permission(&mut app, &ctx, "Edit project", "Allow");
    set_permission(&mut app, &ctx, "Edit project", "Ask");
    assert!(error(&reply).contains("ended the access") && !app.agent.uploads.busy() && !app.upload_busy());
}

#[test]
fn stop_counts_even_if_the_app_connects_again() {
    let (_fixture, mut app, ctx) = apps();
    set_permission(&mut app, &ctx, "Upload to a board", "Allow");
    let _reply = ask_from_app(&mut app, &ctx, 1);
    dialog_click(&mut app, &ctx, "Stop");
    app.bridge.closed(1);
    wait(&mut app, &ctx, |app| !app.monitor.busy());
    let _reply = ask_from_app(&mut app, &ctx, 2);
    check_for_app(&mut app, &ctx);
    assert!(app.bridge.runs.upload_asks().is_some() && !app.agent.uploads.busy());
    // A click that ends without an upload changes nothing.
    app.selected_port = None;
    app.allow_app_upload(&ctx, false);
    assert!(matches!(app.dialog.take(), Some(Dialog::Upload(_))) && app.bridge.wary);
    choose(&mut app);
    app.poll_bridge(&ctx);
    assert!(app.bridge.runs.upload_asks().is_some());
}

#[test]
fn an_upload_that_waits_goes_on_once_nothing_is_missing() {
    let (_fixture, mut app, ctx) = apps();
    let _reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    app.selected_port = None;
    set_permission(&mut app, &ctx, "Upload to a board", "Allow");
    app.poll_bridge(&ctx);
    assert!(app.bridge.runs.upload_asks().is_some(), "SiFlux picks no port");
    choose(&mut app);
    app.poll_bridge(&ctx);
    assert!(app.agent.uploads.sending(), "{}", app.notice);
    // The user chooses the simulator before the upload starts.
    app.on_board = false;
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    assert!(app.notice.contains("another place") && app.bridge.wary, "{}", app.notice);
}

#[test]
fn allowed_apps_upload_until_something_goes_wrong() {
    let (_fixture, mut app, ctx) = apps();
    set_permission(&mut app, &ctx, "Upload to a board", "Allow");
    let first = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    assert!(app.agent.uploads.sending() && app.bridge.runs.upload_asks().is_none(), "{}", app.notice);
    upload(&mut app, &ctx, verified(), b"hello\n");
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    assert!(ok(&first)["serial"].as_str().unwrap().contains("hello"));
    assert!(app.apps_may_upload());
    // Another app may do it too, but the chat needs its own permission.
    let second = ask_from_app(&mut app, &ctx, 2);
    assert!(app.agent.uploads.sending() && !app.agent.uploads.allowed(Asker::Chat), "{}", app.notice);
    upload(&mut app, &ctx, Outcome::Uncertain("Lost the port.".into()), b"");
    assert!(ok(&second)["error"].as_str().unwrap().contains("Lost the port."));
    assert!(matches!(app.dialog.take(), Some(Dialog::Upload(_))), "it says what to do with the board");
    // Nothing tries again by itself, also not after the app connected again.
    app.bridge.closed(2);
    app.bridge.approved = vec![3];
    choose(&mut app);
    let third = ask_from_app(&mut app, &ctx, 3);
    let text = shown(&mut app, &ctx);
    assert!(text.contains("The last upload failed or was stopped.") && !text.contains("Once"), "{text}");
    // The button with this name in the toolbar is another one.
    app.allow_app_upload(&ctx, false);
    upload(&mut app, &ctx, verified(), b"");
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    ok(&third);
    // One click was enough.
    let fourth = ask_from_app(&mut app, &ctx, 3);
    assert!(app.agent.uploads.sending(), "{}", app.notice);
    // Until the user stops it, or wants to be asked again.
    app.stop_app_upload();
    assert!(error(&fourth).contains("The user stopped") && app.bridge.wary);
    set_permission(&mut app, &ctx, "Upload to a board", "Ask");
    set_permission(&mut app, &ctx, "Upload to a board", "Allow");
    let fifth = ask_from_app(&mut app, &ctx, 3);
    assert!(app.agent.uploads.sending(), "{}", app.notice);
    set_permission(&mut app, &ctx, "Upload to a board", "Ask");
    assert!(error(&fifth).contains("The user stopped") && !app.upload_busy() && !app.apps_may_upload());
}

#[test]
fn allowed_apps_still_ask_when_in_doubt() {
    let doubts: [fn(&mut App); 4] = [
        |app| app.selected_port = None,
        |app| app.on_board = false,
        |app| app.confirm_hardware = true,
        App::pretend_incomplete,
    ];
    for (index, doubt) in doubts.into_iter().enumerate() {
        let (_fixture, mut app, ctx) = apps();
        set_permission(&mut app, &ctx, "Upload to a board", "Allow");
        let _reply = ask_from_app(&mut app, &ctx, 1);
        check_for_app(&mut app, &ctx);
        app.agent.uploads.revoke(None);
        app.stop_asked_upload();
        app.bridge.wary = false;
        doubt(&mut app);
        let _reply = ask_from_app(&mut app, &ctx, 1);
        assert!(app.bridge.runs.upload_asks().is_some() && !app.agent.uploads.busy(), "{index}: {}", app.notice);
    }
}

#[test]
#[ignore = "simulator avr: an upload for an external app, from the simulation to the question"]
fn an_app_asks_after_the_real_checks() {
    assert!(std::env::var_os("SIFLUX_TOOLS").is_some());
    let (_fixture, mut app, ctx) = desktop();
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED"},
        "layout":{"uno":[61,37],"R1":[400,100],"LED1":[600,100]},"properties":{"R1":{"ohms":220}},
        "wires":[["LED1.A","R1.2"],["LED1.K","uno.GND"],["R1.1","uno.D8"]]}));
    let sketch = "void setup() { Serial.begin(9600); pinMode(8, OUTPUT); digitalWrite(8, HIGH); }\n\
        void loop() { Serial.println(\"tick\"); delay(500); }\n";
    project.files.insert(project.main(), sketch.into());
    app.replace(project, false).unwrap();
    app.book.trust(&app.project).unwrap();
    app.vouch();
    app.bridge.approved = vec![1];
    let reply = ask_from_app(&mut app, &ctx, 1);
    assert!(app.monitor.busy(), "{}", app.notice);
    let until = Instant::now() + Duration::from_secs(90);
    while app.bridge.runs.upload_asks().is_none() {
        assert!(Instant::now() < until && reply.try_recv().is_err(), "{}", app.notice);
        std::thread::sleep(Duration::from_millis(5));
        let _ = ctx.run(RawInput::default(), |ctx| app.monitor.poll(ctx));
        app.poll_agent(&ctx);
        app.poll_bridge(&ctx);
    }
    // It has a program for the board, but no board and no permission.
    assert!(app.ready_to_upload() && app.proven_fully() && app.upload.is_none());
    assert!(shown(&mut app, &ctx).contains("Test Client wants to upload to Arduino Uno."));
}
