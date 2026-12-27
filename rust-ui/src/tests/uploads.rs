//! Uploads that the assistant in the chat asks for. No test opens a port: the boards here do not exist.
use super::{
    runs::{roles, settle, shown, trusted},
    *,
};
use crate::{assistant::SIFLUX, device::serial::Physical};
use embedded_lab::desktop::ports::{
    Port,
    upload::{Firmware, Outcome},
};
use std::sync::Arc;

const PLACE: &str = "3-1:14";

fn port() -> Port {
    Port {
        tty: "ttyUSB999".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: Some(PLACE.into()),
    }
}

fn verified() -> Outcome {
    Outcome::ToolVerified { bytes: 2040, mega_marker: None, running: true }
}

/// The assistant asks for an upload.
fn ask(app: &mut App, ctx: &Context) {
    let mut reply = answer();
    reply["action"] = json!("upload");
    app.agent.scripted = Some(reply.to_string());
    app.send_agent("Put it on my board", ctx.clone()).unwrap();
    settle(app, ctx);
}

/// Ends the run that is on with this result.
fn end_run(app: &mut App, ctx: &Context, result: Value) {
    assert!(app.monitor.busy() && app.agent.verifying(), "{}", app.agent.status);
    app.monitor.pretend_result(&app.project.clone(), app.board(), result);
    app.poll_agent(ctx);
}

/// Simulates, checks the circuit and builds, until the user is asked or the upload starts.
fn check(app: &mut App, ctx: &Context) {
    end_run(app, ctx, json!({"board":"uno"}));
    wait(app, ctx, |app| app.monitor.busy() || app.agent.ready());
    // Only a normal build leaves a program for the board.
    app.monitor.firmware = Some(Arc::new(Firmware::blank(app.board())));
    end_run(app, ctx, json!({"board":"uno"}));
}

fn wait(app: &mut App, ctx: &Context, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(app) {
        assert!(Instant::now() < deadline, "{} {}", app.agent.status, app.notice);
        std::thread::sleep(Duration::from_millis(5));
        let _ = ctx.run(RawInput::default(), |ctx| app.monitor.poll(ctx));
        app.poll_serial_end();
        app.poll_inline_upload(ctx);
        app.poll_quick_serial(ctx);
        app.poll_agent(ctx);
    }
}

/// The upload ends like this, and the board prints this afterwards.
fn upload(app: &mut App, ctx: &Context, outcome: Outcome, prints: &[u8]) {
    assert!(app.agent.uploads.sending(), "{}", app.agent.status);
    app.pretend_upload(outcome, Some(PLACE)).send(()).unwrap();
    wait(app, ctx, |app| !app.agent.uploads.sending());
    if app.chat_reads() {
        assert!(app.serial_connect.take().is_some());
        app.monitor.physical = Some(Physical::received(prints, false));
    }
}

/// The user picks the board in the toolbar.
fn choose(app: &mut App) {
    (app.selected_port, app.on_board) = (Some(port()), true);
}

/// A project that is ready for its upload, on a board that the user chose.
fn ready() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = trusted();
    choose(&mut app);
    ask(&mut app, &ctx);
    check(&mut app, &ctx);
    (fixture, app, ctx)
}

#[test]
fn the_user_is_asked_once_the_program_passed_the_checks() {
    let (_fixture, mut app, ctx) = trusted();
    let show = app.monitor.show;
    // A run of the user may have been shorter, so it does not count.
    app.monitor.pretend_result(&app.project.clone(), app.board(), json!({"board":"uno"}));
    ask(&mut app, &ctx);
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Try 1") && !text.contains("Upload to"), "{text}");
    check(&mut app, &ctx);
    // The assistant hears nothing before the upload, and all of it is one try.
    assert_eq!(roles(&app), ["You", "Codex"]);
    assert!(!app.monitor.busy() && app.agent.ready() && app.agent.auto.used == 1);
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Upload to Arduino Uno?\n"), "{text}");
    assert!(text.contains("Allow lasts until you unplug it.") && !text.contains("break"), "{text}");
    // Without a port the user chooses one first. SiFlux never picks it.
    dialog_click(&mut app, &ctx, "Allow");
    assert!(matches!(app.dialog, Some(Dialog::Upload(_))) && app.upload.is_none());
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none() && !app.agent.uploads.allowed());
    // An image that does not pass the review of the engine goes nowhere, and nothing stays allowed.
    choose(&mut app);
    dialog_click(&mut app, &ctx, "Allow");
    assert!(app.agent.uploads.sending() && app.agent.uploads.allowed(), "{}", app.agent.status);
    wait(&mut app, &ctx, |app| app.agent.ready());
    assert!(app.agent.status.starts_with("Upload did not start."), "{}", app.agent.status);
    assert!(!app.agent.uploads.allowed() && app.selected_port.is_none());
    assert!(shown(&mut app, &ctx).contains("Upload to Arduino Uno?"));
    assert_eq!(app.monitor.show, show, "it opens no panel");
    dialog_click(&mut app, &ctx, "Skip");
    assert!(app.agent.build.is_none() && roles(&app).len() == 2);
}

#[test]
fn allowed_uploads_go_on_until_the_board_is_unplugged() {
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Allow");
    let finish = app.pretend_upload(verified(), Some(PLACE));
    let text = shown(&mut app, &ctx);
    assert!(
        text.contains("Uploading") && text.contains("Arduino Uno · 45%") && text.contains("\nUno\n"),
        "{text}"
    );
    drop(finish);
    upload(&mut app, &ctx, verified(), b"hello from /home\n");
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Reading Serial"), "{text}");
    app.agent.scripted = Some(answer().to_string());
    wait(&mut app, &ctx, |app| app.agent.ready() && app.agent.messages.len() == 4);
    assert_eq!(roles(&app), ["You", "Codex", SIFLUX, "Codex"]);
    assert_eq!(app.agent.messages[2].1, "Uploaded 2040 bytes to Arduino Uno. Read Serial for 1 s.");
    assert!(!app.monitor.physical_active() && app.agent.uploads.allowed());
    // The next one starts by itself, but not on a board that was connected again: here there is none.
    ask(&mut app, &ctx);
    assert!(app.agent.uploads.sending(), "{}", app.agent.status);
    wait(&mut app, &ctx, |app| app.agent.ready());
    assert!(!app.agent.uploads.allowed() && app.selected_port.is_none() && app.dialog.is_none());
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Arduino Uno was unplugged") && text.contains("Allow again"), "{text}");
    assert!(!text.contains("Upload to Arduino"), "{text}");
    dialog_click(&mut app, &ctx, "Allow again");
    assert!(matches!(app.dialog, Some(Dialog::Upload(_))), "the user says which one it is");
}

#[test]
fn a_failed_upload_ends_the_permission_and_tries_nothing_again() {
    for (outcome, expected) in [
        (Outcome::NotStarted("The board did not answer.".into()), "Upload did not start. The board did not"),
        (Outcome::Uncertain("Lost the port.".into()), "Flash state uncertain. Lost the port."),
    ] {
        let (_fixture, mut app, ctx) = ready();
        dialog_click(&mut app, &ctx, "Allow");
        upload(&mut app, &ctx, outcome, b"");
        assert!(app.agent.ready() && !app.agent.uploads.allowed() && app.dialog.is_none());
        assert!(app.agent.status.starts_with(expected), "{}", app.agent.status);
        assert!(shown(&mut app, &ctx).contains("Upload to Arduino Uno?"));
        assert_eq!(roles(&app).len(), 2, "the user reads it first");
    }
}

#[test]
fn once_allows_one_upload() {
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Once");
    assert!(!app.agent.uploads.allowed());
    upload(&mut app, &ctx, verified(), b"");
    app.agent.scripted = Some(answer().to_string());
    wait(&mut app, &ctx, |app| app.agent.ready() && app.agent.messages.len() == 4);
    ask(&mut app, &ctx);
    assert!(app.agent.ready() && app.upload.as_ref().is_some_and(|_| !app.upload_busy()));
    assert!(shown(&mut app, &ctx).contains("Upload to Arduino Uno?"));
}

#[test]
fn the_permission_is_for_one_board_and_project() {
    let allow = || {
        let (fixture, mut app, ctx) = ready();
        dialog_click(&mut app, &ctx, "Allow");
        upload(&mut app, &ctx, verified(), b"");
        app.stop_chat_upload();
        app.agent.build = None;
        assert!(app.agent.uploads.allowed() && app.agent.status.starts_with("Stopped. Uploaded 2040 bytes"));
        (fixture, app, ctx)
    };
    let ends: [fn(&mut App); 5] = [
        |app| app.selected_port = Some(Port { connection: Some("3-1:15".into()), ..port() }),
        |app| app.select_board(named("mega2560")).unwrap(),
        |app| app.replace(Project::new("Blink"), false).unwrap(),
        |app| app.confirm_hardware = true,
        |app| {
            app.monitor.physical = Some(Physical::received(b"", true));
            app.selected_port = Some(Port { tty: "ttyUSB0".into(), ..port() });
            app.poll_serial_end();
        },
    ];
    for end in ends {
        let (_fixture, mut app, ctx) = allow();
        end(&mut app);
        app.poll_agent(&ctx);
        assert!(!app.agent.uploads.allowed());
    }
    // A new chat is about the same board. The button in the chat ends it.
    let (_fixture, mut app, ctx) = allow();
    app.agent.reset();
    app.poll_agent(&ctx);
    assert!(app.agent.uploads.allowed());
    frame(&mut app, &ctx, vec![]);
    let button = text_shapes(frame(&mut app, &ctx, vec![])).filter(|(text, ..)| text == "Uno").last();
    click(&mut app, &ctx, button.unwrap().1.center());
    assert!(!app.agent.uploads.allowed());
}

#[test]
fn a_program_that_fails_a_check_is_not_uploaded() {
    let (_fixture, mut app, ctx) = trusted();
    choose(&mut app);
    // The simulation ends with an error.
    ask(&mut app, &ctx);
    app.agent.scripted = Some(answer().to_string());
    end_run(&mut app, &ctx, json!({"error":"Floating input on D2."}));
    wait(&mut app, &ctx, |app| app.agent.ready() && app.agent.messages.len() == 4);
    assert!(app.agent.messages[2].1.ends_with("Nothing was uploaded."), "{:?}", app.agent.messages[2]);
    // The circuit exceeds a limit.
    let mut project = Project::new("Blink");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","l":"LED"},
        "layout":{"uno":[0,0],"r":[400,0],"l":[600,0]},"properties":{"r":{"ohms":47}},
        "wires":[["uno.D13","r.1"],["r.2","l.A"],["l.K","uno.GND"]]}));
    app.replace(project, false).unwrap();
    app.book.trust(&app.project, app.board()).unwrap();
    app.vouch();
    choose(&mut app);
    ask(&mut app, &ctx);
    app.agent.scripted = Some(answer().to_string());
    end_run(&mut app, &ctx, json!({"board":"uno"}));
    wait(&mut app, &ctx, |app| app.agent.ready() && app.agent.messages.len() == 4);
    assert!(app.agent.messages[2].1.ends_with("Nothing was uploaded."), "{:?}", app.agent.messages[2]);
    assert!(app.agent.build.is_none() && !app.ready_to_upload());
}

#[test]
fn a_change_after_the_checks_needs_new_ones() {
    let (_fixture, mut app, ctx) = ready();
    let main = app.project.main();
    app.project.files.insert(main, "// mine\n".into());
    app.edited_here();
    assert!(!app.ready_to_upload());
    assert!(!shown(&mut app, &ctx).contains("Upload to") && app.agent.build.is_none());
    assert!(app.allow_upload(&ctx, true).is_err() && app.agent.ready());
}

#[test]
fn details_are_shown_each_time_if_the_user_wants_that() {
    let (_fixture, mut app, ctx) = ready();
    app.confirm_hardware = true;
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Upload to Arduino Uno?") && !text.contains("Allow"), "{text}");
    // Without Auto the user starts each upload too.
    (app.confirm_hardware, app.agent.auto.on) = (false, false);
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Upload to Arduino Uno?") && !text.contains("Allow"), "{text}");
}

/// The board is allowed, and the assistant knows what it printed.
fn allowed() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Allow");
    upload(&mut app, &ctx, verified(), b"secret of the board\n");
    app.agent.scripted = Some(answer().to_string());
    wait(&mut app, &ctx, |app| app.agent.ready() && app.agent.messages.len() == 4);
    assert!(app.agent.uploads.allowed());
    (fixture, app, ctx)
}

#[test]
fn external_apps_never_get_what_the_board_printed() {
    let (_fixture, app, _ctx) = allowed();
    let run = app.last_run().unwrap();
    assert!(!run.short.contains("Uploaded"), "{}", run.short);
}

#[test]
fn stop_counts_even_if_the_upload_was_done_already() {
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Allow");
    let finish = app.pretend_upload(verified(), Some(PLACE));
    app.stop_chat_upload();
    assert!(app.agent.uploads.sending(), "its outcome is still to come");
    finish.send(()).unwrap();
    wait(&mut app, &ctx, |app| app.agent.ready());
    assert!(app.agent.status.starts_with("Stopped. Uploaded 2040 bytes"), "{}", app.agent.status);
    assert!(!app.agent.uploads.allowed() && app.serial_connect.is_none() && roles(&app).len() == 2);
}

#[test]
fn another_choice_during_the_upload_is_not_read_and_not_allowed() {
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Allow");
    let finish = app.pretend_upload(verified(), Some(PLACE));
    let other = Port { tty: "ttyUSB998".into(), connection: Some("3-2:20".into()), ..port() };
    app.selected_port = Some(other.clone());
    finish.send(()).unwrap();
    app.agent.scripted = Some(answer().to_string());
    wait(&mut app, &ctx, |app| app.agent.ready() && app.agent.messages.len() == 4);
    assert!(app.agent.messages[2].1.ends_with("Serial was not read."), "{:?}", app.agent.messages[2]);
    assert!(!app.agent.uploads.allowed() && app.serial_connect.is_none() && app.monitor.physical.is_none());
    assert_eq!(app.selected_port, Some(other));
}

#[test]
fn the_port_stays_closed_if_the_user_confirms_each_connection() {
    let (_fixture, mut app, ctx) = ready();
    app.confirm_hardware = true;
    // The toolbar has a button with the same name.
    app.allow_upload(&ctx, false).unwrap();
    assert!(app.agent.uploads.sending());
    app.pretend_upload(verified(), Some(PLACE)).send(()).unwrap();
    app.agent.scripted = Some(answer().to_string());
    wait(&mut app, &ctx, |app| app.agent.ready() && app.agent.messages.len() == 4);
    assert!(app.serial_connect.is_none() && app.monitor.physical.is_none());
    assert!(app.agent.messages[2].1.ends_with("Serial was not read."), "{:?}", app.agent.messages[2]);
}

#[test]
fn taking_the_permission_back_stops_an_upload_that_needs_it() {
    let (_fixture, mut app, ctx) = allowed();
    ask(&mut app, &ctx);
    assert!(app.agent.uploads.sending() && !app.upload_runs(), "{}", app.agent.status);
    app.end_uploads();
    assert!(app.agent.ready() && !app.upload_busy() && !app.agent.uploads.allowed());
    // One that the user started with a click goes on.
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Allow");
    app.end_uploads();
    assert!(app.agent.uploads.sending() && !app.agent.uploads.allowed());
}

#[test]
fn a_failed_upload_of_the_user_ends_the_permission_too() {
    for outcome in [Outcome::NotStarted("No answer.".into()), Outcome::Uncertain("Lost the port.".into())] {
        let (_fixture, mut app, ctx) = allowed();
        app.pretend_upload(outcome, None).send(()).unwrap();
        wait(&mut app, &ctx, |app| !app.upload_busy());
        assert!(!app.agent.uploads.allowed() && !app.agent.uploads.unplugged);
    }
}

#[test]
fn the_simulator_as_target_needs_a_new_choice() {
    let (_fixture, mut app, ctx) = ready();
    app.use_simulator();
    dialog_click(&mut app, &ctx, "Allow");
    assert!(matches!(app.dialog, Some(Dialog::Upload(_))) && app.upload.is_none());
}

#[test]
fn an_uncertain_board_is_shown_without_the_chat() {
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Once");
    app.panes.layout.right = false;
    upload(&mut app, &ctx, Outcome::Uncertain("Lost the port.".into()), b"");
    assert!(shown(&mut app, &ctx).contains("Flash state uncertain"));
}

#[test]
fn a_new_chat_waits_for_the_upload() {
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Once");
    let _finish = app.pretend_upload(verified(), Some(PLACE));
    dialog_click(&mut app, &ctx, "+ New");
    assert!(app.agent.uploads.sending() && roles(&app).len() == 2);
}

#[test]
fn a_circuit_that_is_too_large_to_check_needs_a_click_each_time() {
    let (_fixture, mut app, ctx) = ready();
    app.pretend_incomplete();
    let text = shown(&mut app, &ctx);
    assert!(
        text.contains("Not every state of the circuit could be checked.") && !text.contains("Allow"),
        "{text}"
    );
    let (_fixture, mut app, ctx) = allowed();
    app.pretend_incomplete();
    ask(&mut app, &ctx);
    assert!(app.agent.ready() && app.agent.build.is_some(), "{}", app.agent.status);
}
