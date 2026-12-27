//! Uploads that the assistant in the chat asks for. No test opens a port: the boards here do not exist.
use super::{
    runs::{call, error, revision, roles, settle, shown, trusted},
    *,
};
use crate::{
    assistant::{SIFLUX, uploads::Asker},
    device::serial::Physical,
};
use embedded_lab::desktop::ports::{
    Port,
    upload::{Firmware, Outcome},
};
use std::sync::{Arc, mpsc::Receiver};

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
        app.poll_bridge(ctx);
    }
}

/// The upload ends like this, and the board prints this afterwards.
fn upload(app: &mut App, ctx: &Context, outcome: Outcome, prints: &[u8]) {
    assert!(app.agent.uploads.sending(), "{}", app.agent.status);
    app.pretend_upload(outcome, Some(PLACE)).send(()).unwrap();
    // Nothing else goes on until the board below prints, since there is no port to open.
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.agent.uploads.sending() {
        assert!(Instant::now() < deadline, "{}", app.notice);
        std::thread::sleep(Duration::from_millis(5));
        app.poll_inline_upload(ctx);
    }
    if app.reads_board() {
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
fn the_view_switch_is_green_for_a_chosen_board() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("RGB"), false).unwrap();
    let switch = |app: &mut App| {
        frame(app, &ctx, vec![]);
        let slot = |name: &str| ctx.read_response(Id::new(("view", name))).unwrap().rect;
        let (wiring, all) = (slot("Wiring"), slot("Code").union(slot("Code and wiring")));
        let mut colors = Vec::new();
        for shape in frame(app, &ctx, vec![]).shapes {
            if let Shape::Circle(pin) = shape.shape
                && all.contains(pin.center)
            {
                assert!(wiring.contains(pin.center));
                colors.push(pin.stroke.color);
            }
        }
        colors
    };
    use crate::theme::{SELECTED_INK, TEAL};
    assert_eq!(switch(&mut app), [SELECTED_INK; 2]);
    app.on_board = true;
    assert_eq!(switch(&mut app), [SELECTED_INK; 2], "no port yet");
    choose(&mut app);
    assert_eq!(switch(&mut app), [TEAL; 2]);
    app.on_board = false;
    assert_eq!(switch(&mut app), [SELECTED_INK; 2]);
}

#[test]
fn the_header_tint_and_hairline_follow_the_destination() {
    let (_fixture, mut app, ctx) = desktop();
    let header_colors = |app: &mut App| {
        let mut bg = None;
        let mut edge = Vec::new();
        for shape in frame(app, &ctx, vec![]).shapes {
            match shape.shape {
                Shape::Rect(rect)
                    if rect.rect.top().abs() < 0.01
                        && (rect.rect.bottom() - 44.).abs() < 0.01
                        && rect.rect.width() > 800. =>
                {
                    bg = Some(rect.fill);
                }
                Shape::LineSegment { points: [a, b], stroke }
                    if (a.y - b.y).abs() < 0.01
                        && (a.y - 43.5).abs() < 0.01
                        && (b.x - a.x) > 800.
                        && stroke.width > 0.
                        && stroke.color.a() > 0 =>
                {
                    edge.push((stroke.width, stroke.color));
                }
                _ => {}
            }
        }
        (bg, edge)
    };
    use crate::theme::rgb;
    assert_eq!(header_colors(&mut app), (Some(rgb(0x1e2026)), vec![(1., rgb(0x292e3b))]));
    app.on_board = true;
    assert_eq!(header_colors(&mut app), (Some(rgb(0x1c2221)), vec![(1., rgb(0x233330))]));
    app.on_board = false;
    assert_eq!(header_colors(&mut app), (Some(rgb(0x1e2026)), vec![(1., rgb(0x292e3b))]));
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
    assert!(app.dialog.is_none() && !app.agent.uploads.allowed(Asker::Chat));
    // An image that does not pass the review of the engine goes nowhere, and nothing stays allowed.
    choose(&mut app);
    dialog_click(&mut app, &ctx, "Allow");
    assert!(app.agent.uploads.sending() && app.agent.uploads.allowed(Asker::Chat), "{}", app.agent.status);
    wait(&mut app, &ctx, |app| app.agent.ready());
    assert!(app.agent.status.starts_with("Upload did not start."), "{}", app.agent.status);
    assert!(!app.agent.uploads.allowed(Asker::Chat) && app.selected_port.is_none());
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
    assert!(!app.monitor.physical_active() && app.agent.uploads.allowed(Asker::Chat));
    // The next one starts by itself, but not on a board that was connected again: here there is none.
    ask(&mut app, &ctx);
    assert!(app.agent.uploads.sending(), "{}", app.agent.status);
    wait(&mut app, &ctx, |app| app.agent.ready());
    assert!(!app.agent.uploads.allowed(Asker::Chat) && app.selected_port.is_none() && app.dialog.is_none());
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
        assert!(app.agent.ready() && !app.agent.uploads.allowed(Asker::Chat) && app.dialog.is_none());
        assert!(app.agent.status.starts_with(expected), "{}", app.agent.status);
        assert!(shown(&mut app, &ctx).contains("Upload to Arduino Uno?"));
        assert_eq!(roles(&app).len(), 2, "the user reads it first");
    }
}

#[test]
fn once_allows_one_upload() {
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Once");
    assert!(!app.agent.uploads.allowed(Asker::Chat));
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
        app.stop_asked_upload();
        app.agent.build = None;
        assert!(
            app.agent.uploads.allowed(Asker::Chat) && app.agent.status.starts_with("Stopped. Uploaded 2040 bytes")
        );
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
        assert!(!app.agent.uploads.allowed(Asker::Chat));
    }
    // A new chat is about the same board. The button in the chat ends it.
    let (_fixture, mut app, ctx) = allow();
    app.agent.reset();
    app.poll_agent(&ctx);
    assert!(app.agent.uploads.allowed(Asker::Chat));
    frame(&mut app, &ctx, vec![]);
    let button = text_shapes(frame(&mut app, &ctx, vec![])).filter(|(text, ..)| text == "Uno").last();
    click(&mut app, &ctx, button.unwrap().1.center());
    assert!(!app.agent.uploads.allowed(Asker::Chat));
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
    assert!(app.agent.uploads.allowed(Asker::Chat));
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
    app.stop_asked_upload();
    assert!(app.agent.uploads.sending(), "its outcome is still to come");
    finish.send(()).unwrap();
    wait(&mut app, &ctx, |app| app.agent.ready());
    assert!(app.agent.status.starts_with("Stopped. Uploaded 2040 bytes"), "{}", app.agent.status);
    assert!(!app.agent.uploads.allowed(Asker::Chat) && app.serial_connect.is_none() && roles(&app).len() == 2);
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
    assert!(
        !app.agent.uploads.allowed(Asker::Chat) && app.serial_connect.is_none() && app.monitor.physical.is_none()
    );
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
    app.end_uploads(Some(Asker::Chat));
    assert!(app.agent.ready() && !app.upload_busy() && !app.agent.uploads.allowed(Asker::Chat));
    // One that the user started with a click goes on.
    let (_fixture, mut app, ctx) = ready();
    dialog_click(&mut app, &ctx, "Allow");
    app.end_uploads(Some(Asker::Chat));
    assert!(app.agent.uploads.sending() && !app.agent.uploads.allowed(Asker::Chat));
}

#[test]
fn a_failed_upload_of_the_user_ends_the_permission_too() {
    for outcome in [Outcome::NotStarted("No answer.".into()), Outcome::Uncertain("Lost the port.".into())] {
        let (_fixture, mut app, ctx) = allowed();
        app.pretend_upload(outcome, None).send(()).unwrap();
        wait(&mut app, &ctx, |app| !app.upload_busy());
        assert!(!app.agent.uploads.allowed(Asker::Chat) && !app.agent.uploads.unplugged);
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

/// Two apps may use a trusted project, and the user chose a board.
fn apps() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = trusted();
    app.bridge.approved = vec![1, 2];
    choose(&mut app);
    (fixture, app, ctx)
}

fn ask_from_app(app: &mut App, ctx: &Context, connection: u64) -> Receiver<Value> {
    let revised = revision(app, connection);
    let reply = call(app, connection, "upload_project", json!({"revision":revised}));
    app.poll_bridge(ctx);
    reply
}

/// The project passes the checks, until the user is asked or the upload starts.
fn check_for_app(app: &mut App, ctx: &Context) {
    let end = |app: &mut App| {
        assert!(app.monitor.busy(), "{}", app.notice);
        app.monitor.pretend_result(&app.project.clone(), app.board(), json!({"board":"uno"}));
        app.poll_agent(ctx);
        app.poll_bridge(ctx);
    };
    end(app);
    wait(app, ctx, |app| app.monitor.busy());
    app.monitor.firmware = Some(Arc::new(Firmware::blank(app.board())));
    end(app);
}

fn ok(reply: &Receiver<Value>) -> Value {
    let reply = reply.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(reply["ok"].is_object(), "{reply}");
    reply["ok"].clone()
}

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

/// Clicks Ask or Allow for this permission in the window about apps.
fn set_permission(app: &mut App, ctx: &Context, name: &str, option: &str) {
    app.dialog = Some(Dialog::ExternalApps(Default::default()));
    frame(app, ctx, vec![]);
    let texts: Vec<_> = text_shapes(frame(app, ctx, vec![])).collect();
    let row = texts.iter().find(|(text, ..)| text == name).expect("no such permission").1.center().y;
    let beside = |at: &Rect| (at.center().y - row).abs() < 4.;
    let button = texts.iter().find(|(text, at, _)| text == option && beside(at)).unwrap().1.center();
    click(app, ctx, button);
    app.dialog = None;
}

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
        assert!(app.trusts() && app.dialog.is_none(), "{}", app.notice);
    } else {
        assert!(app.dialog.is_some() && !app.trusts(), "there is more to read first");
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
    app.book.trust(&app.project, app.board()).unwrap();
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
