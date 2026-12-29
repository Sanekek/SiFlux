//! Windows and macOS, where ESP32 simulation, ESP8266 uploads and command-line assistants do not work yet.
//! Every way in must say so and leave the project alone.
use super::*;

const WHY: &str = "needs Linux for now";

fn settle(app: &mut App, ctx: &Context) -> String {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let text = dialog_labels(app, ctx);
        if text.contains(WHY) || Instant::now() > end {
            return text;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn esp32_simulation_explains_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Blink");
    app.select_board(named("esp32")).unwrap();
    let project = app.project.clone();
    app.ask_build(&ctx, true);
    assert!(app.notice.contains(WHY) && app.dialog.is_none(), "{}", app.notice);
    assert!(app.project == project && !app.monitor.busy());
    app.toggle_breakpoint("blink.ino", 1);
    app.ask_build_live(&ctx);
    assert!(app.notice.contains(WHY) && !app.notice.contains("ignores the breakpoints"), "{}", app.notice);
    app.debugger.clear();
    // Plain ESP32 builds are available and ask for setup/trust as usual.
    app.ask_build(&ctx, false);
    assert!(matches!(app.dialog, Some(Dialog::Setup(_) | Dialog::Build(..))), "{:?}", app.notice);
    app.dialog = None;
    // An assistant's build action queues a build on ESP32.
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited\n"}]);
    reply["action"] = json!("build");
    app.receive_agent(&reply.to_string()).unwrap();
    assert!(app.project.files[&app.active] == "// edited\n");
    assert!(
        matches!(app.agent.build, Some((_, board, crate::assistant::runs::Action::Build)) if board.id == "esp32")
    );
    // The engine refuses simulation too, whatever the window does.
    let snapshot = app.project.snapshot(named("esp32"), true).unwrap();
    let result = embedded_lab::desktop::Operation::default().run(&snapshot.bytes);
    assert!(result["error"].as_str().unwrap().contains(WHY), "{result}");
}

#[test]
fn boards_and_uploads_explain_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    assert!(embedded_lab::desktop::ports::discover().is_ok());
    for board in ["uno", "esp32"] {
        app.select_board(named(board)).unwrap();
        app.ask_upload(&ctx);
        assert!(matches!(app.dialog, Some(Dialog::Upload(_))), "{board}");
        app.dialog = None;
    }
    app.select_board(named("d1-mini")).unwrap();
    app.ask_upload(&ctx);
    assert!(app.notice.contains(WHY) && app.upload.is_none() && app.dialog.is_none(), "{}", app.notice);
}

#[test]
fn the_bridge_explains_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    app.dialog = Some(Dialog::ExternalApps(Default::default()));
    let text = settle(&mut app, &ctx);
    assert!(text.contains(WHY), "{text}");
    click_switch(&mut app, &ctx);
    assert!(!app.bridge.enabled);
    // Preferences copied from a Linux computer.
    app.enable_external_apps(true).unwrap();
    app.poll_bridge(&ctx);
    assert!(app.bridge.error.as_deref().unwrap().contains(WHY) && !app.bridge.listening());
}
