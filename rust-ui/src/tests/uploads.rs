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

mod allowed_apps;
mod apps;
mod chat;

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
