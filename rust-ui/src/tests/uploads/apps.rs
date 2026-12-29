use super::*;

#[test]
fn each_app_needs_its_own_permission() {
    let (_fixture, mut app, ctx) = apps();
    let first = ask_from_app(&mut app, &ctx, 1);
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Test Client wants to upload to Arduino Uno. SiFlux checks the program"), "{text}");
    check_for_app(&mut app, &ctx);
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Test Client wants to upload to Arduino Uno.") && text.contains("Once"), "{text}");
    assert!(first.try_recv().is_err() && !app.agent.uploads.busy() && app.upload.is_none());
    dialog_click(&mut app, &ctx, "Allow");
    assert_eq!(app.agent.uploads.asker(), Some(Asker::App(1)), "{}", app.notice);
    upload(&mut app, &ctx, verified(), b"hello\n");
    assert!(shown(&mut app, &ctx).contains("Test Client reads what Arduino Uno prints."));
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    let result = ok(&first);
    assert!(result["serial"].as_str().unwrap().contains("hello"), "{result}");
    assert!(roles(&app).is_empty(), "the chat has no part in it");
    // Neither the chat nor another app may do it now, and they don't get what the board printed.
    let uploads = &app.agent.uploads;
    assert!(uploads.allowed(Asker::App(1)) && !uploads.allowed(Asker::App(2)) && !uploads.allowed(Asker::Chat));
    let project = ok(&call(&mut app, 2, "get_project", json!({})));
    assert!(!project.to_string().contains("hello"), "{project}");
    // The program is the same, so nothing has to be checked again.
    let second = ask_from_app(&mut app, &ctx, 2);
    assert!(!app.agent.uploads.busy() && !app.monitor.busy());
    dialog_click(&mut app, &ctx, "Skip");
    assert!(error(&second).contains("did not allow this upload") && app.agent.uploads.allowed(Asker::App(1)));
    let third = ask_from_app(&mut app, &ctx, 1);
    assert!(app.agent.uploads.sending(), "{}", app.notice);
    // There is no such board here, so its connection is not the one that was allowed.
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    assert!(ok(&third)["error"].as_str().unwrap().contains("was unplugged"));
    assert!(!app.agent.uploads.allowed_apps() && app.selected_port.is_none());
}

#[test]
fn the_permission_of_the_chat_is_not_for_apps() {
    let (_fixture, mut app, ctx) = allowed();
    app.bridge.approved = vec![1];
    let reply = ask_from_app(&mut app, &ctx, 1);
    assert!(app.bridge.runs.upload_asks().is_some());
    assert!(!app.agent.uploads.busy() && reply.try_recv().is_err() && !app.agent.uploads.allowed_apps());
    dialog_click(&mut app, &ctx, "Once");
    upload(&mut app, &ctx, verified(), b"");
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    ok(&reply);
    assert!(!app.agent.uploads.allowed_apps() && app.agent.uploads.allowed(Asker::Chat));
}

#[test]
fn an_app_that_leaves_loses_its_permission() {
    let (_fixture, mut app, ctx) = apps();
    let _reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    dialog_click(&mut app, &ctx, "Allow");
    let finish = app.pretend_upload(verified(), Some(PLACE));
    app.bridge.closed(1);
    app.poll_bridge(&ctx);
    assert!(app.upload_runs() && !app.agent.uploads.allowed_apps(), "it would leave half a program");
    finish.send(()).unwrap();
    wait(&mut app, &ctx, |app| !app.upload_busy());
    assert!(!app.agent.uploads.busy() && !app.agent.uploads.allowed_apps() && app.serial_connect.is_none());
    // One that only waits for the user goes away with its question.
    app.bridge.approved = vec![2];
    let _reply = ask_from_app(&mut app, &ctx, 2);
    assert!(shown(&mut app, &ctx).contains("wants to upload"));
    app.bridge.closed(2);
    assert!(!shown(&mut app, &ctx).contains("wants to upload"));
}

#[test]
fn the_user_stops_an_app_at_any_time() {
    // During the simulation before it.
    let (_fixture, mut app, ctx) = apps();
    let reply = ask_from_app(&mut app, &ctx, 1);
    dialog_click(&mut app, &ctx, "Stop");
    wait(&mut app, &ctx, |app| !app.monitor.busy());
    app.poll_bridge(&ctx);
    assert!(error(&reply).contains("The user stopped this run."));
    // During the upload, which was done already. The app hears both.
    let reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    dialog_click(&mut app, &ctx, "Allow");
    let finish = app.pretend_upload(verified(), Some(PLACE));
    dialog_click(&mut app, &ctx, "Stop");
    finish.send(()).unwrap();
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    let result = ok(&reply);
    assert!(result["bytes"] == 2040 && result["notes"].to_string().contains("pressed Stop"), "{result}");
    assert!(!app.agent.uploads.allowed_apps());
}

#[test]
fn an_app_hears_why_nothing_was_uploaded() {
    let (_fixture, mut app, ctx) = apps();
    let refused = |app: &mut App, arguments: Value| {
        let reply = call(app, 1, "upload_project", arguments);
        app.poll_bridge(&ctx);
        error(&reply)
    };
    let revised = revision(&mut app, 1);
    assert!(refused(&mut app, json!({"revision":"old"})).contains("changed since get_project"));
    assert!(refused(&mut app, json!({"revision":revised,"port":"ttyUSB0"})).contains("takes no port"));
    // The simulation ends with an error.
    let reply = ask_from_app(&mut app, &ctx, 1);
    app.monitor.pretend_result(&app.project.clone(), app.board(), json!({"error":"Floating input on D2."}));
    app.poll_bridge(&ctx);
    assert!(ok(&reply)["upload"].as_str().unwrap().starts_with("Nothing was uploaded."));
    // The project changes while the user is asked.
    let reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    app.project.files.insert(app.project.main(), "// mine\n".into());
    app.edited_here();
    app.poll_bridge(&ctx);
    assert!(error(&reply).contains("changed since get_project") && app.bridge.runs.upload_asks().is_none());
    // The upload fails, which also ends the permission of the others.
    let reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    dialog_click(&mut app, &ctx, "Allow");
    upload(&mut app, &ctx, Outcome::Uncertain("Lost the port.".into()), b"");
    assert!(ok(&reply)["error"].as_str().unwrap().contains("Lost the port.") && !app.agent.uploads.allowed_apps());
    assert!(shown(&mut app, &ctx).contains("Flash state uncertain"), "the chat does not show it");
}

#[test]
fn the_window_about_apps_ends_a_permission() {
    let (_fixture, mut app, ctx) = apps();
    let reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    dialog_click(&mut app, &ctx, "Allow");
    upload(&mut app, &ctx, verified(), b"");
    wait(&mut app, &ctx, |app| !app.agent.uploads.busy());
    ok(&reply);
    app.end_uploads(Some(Asker::Chat));
    assert!(app.agent.uploads.allowed(Asker::App(1)));
    app.dialog = Some(Dialog::ExternalApps(Default::default()));
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Edits, builds, uploads"), "{text}");
    dialog_click(&mut app, &ctx, "Stop uploads");
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Edits, builds") && !text.contains("Stop uploads"), "{text}");
    app.dialog = None;
    assert!(!app.agent.uploads.allowed_apps());
    // Without access to the project there is no permission either.
    let _reply = ask_from_app(&mut app, &ctx, 1);
    dialog_click(&mut app, &ctx, "Allow");
    app.bridge.approved.clear();
    app.poll_bridge(&ctx);
    assert!(!app.agent.uploads.busy() && !app.upload_busy() && !app.agent.uploads.allowed_apps());
}

#[test]
fn an_app_builds_on_what_the_chat_simulated() {
    let (_fixture, mut app, ctx) = ready();
    app.agent.build = None;
    app.agent.uploads.forget_checks();
    // The chat simulated the project last.
    let mut reply = answer();
    reply["action"] = json!("check");
    app.agent.scripted = Some(reply.to_string());
    app.send_agent("Check it", ctx.clone()).unwrap();
    settle(&mut app, &ctx);
    app.agent.scripted = Some(answer().to_string());
    end_run(&mut app, &ctx, json!({"board":"uno"}));
    wait(&mut app, &ctx, |app| app.agent.ready());
    app.bridge.approved = vec![1];
    let reply = ask_from_app(&mut app, &ctx, 1);
    wait(&mut app, &ctx, |app| app.monitor.busy());
    app.monitor.firmware = Some(Arc::new(Firmware::blank(app.board())));
    app.monitor.pretend_result(&app.project.clone(), app.board(), json!({"board":"uno"}));
    app.poll_bridge(&ctx);
    assert!(app.bridge.runs.upload_asks().is_some() && reply.try_recv().is_err(), "{:?}", reply.try_recv());
}

#[test]
fn a_question_leaves_other_runs_alone() {
    let (_fixture, mut app, ctx) = apps();
    let reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    // The user simulates meanwhile, which leaves no program for the board.
    app.monitor.firmware = None;
    app.monitor.pretend_result(&app.project.clone(), app.board(), json!({"board":"uno"}));
    app.monitor.firmware = None;
    app.poll_bridge(&ctx);
    assert!(!app.monitor.busy() && app.bridge.runs.upload_asks().is_some());
    // The program is built again after the click, and that click counts.
    dialog_click(&mut app, &ctx, "Once");
    assert!(app.monitor.busy(), "{}", app.notice);
    app.monitor.firmware = Some(Arc::new(Firmware::blank(app.board())));
    app.monitor.pretend_result(&app.project.clone(), app.board(), json!({"board":"uno"}));
    app.poll_bridge(&ctx);
    assert!(app.agent.uploads.sending() && reply.try_recv().is_err(), "{}", app.notice);
}

#[test]
fn nothing_starts_behind_a_window() {
    let (_fixture, mut app, ctx) = apps();
    let _reply = ask_from_app(&mut app, &ctx, 1);
    app.dialog = Some(Dialog::Close(None));
    app.monitor.pretend_result(&app.project.clone(), app.board(), json!({"board":"uno"}));
    app.poll_bridge(&ctx);
    assert!(!app.agent.uploads.busy() && !app.monitor.busy());
    app.dialog = None;
    app.poll_bridge(&ctx);
    assert!(app.agent.uploads.busy(), "it goes on afterwards");
    // A port that the user picks for their own upload doesn't replace the one that is on.
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Once");
    let _finish = app.pretend_upload(verified(), Some(PLACE));
    app.continue_upload_with_port(&ctx);
    assert!(app.upload_runs() && app.notice.starts_with("Wait until the current upload ends"), "{}", app.notice);
}

#[test]
fn an_upload_in_progress_is_shown_first() {
    let (_fixture, mut app, ctx) = apps();
    let _reply = ask_from_app(&mut app, &ctx, 1);
    check_for_app(&mut app, &ctx);
    dialog_click(&mut app, &ctx, "Once");
    let _finish = app.pretend_upload(verified(), Some(PLACE));
    let _other = call(&mut app, 3, "get_project", json!({}));
    app.poll_bridge(&ctx);
    assert!(app.bridge.asks().is_some());
    let text = shown(&mut app, &ctx);
    assert!(text.contains("uploads to Arduino Uno · 45%") && !text.contains("needs permission"), "{text}");
    // Also once its app is gone.
    app.bridge.closed(1);
    app.poll_bridge(&ctx);
    assert!(shown(&mut app, &ctx).contains("uploads to Arduino Uno · 45%"));
}
