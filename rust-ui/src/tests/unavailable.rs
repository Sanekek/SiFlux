//! Windows and macOS, where ESP32, boards and command-line assistants do not work yet.
//! Every way in must say so and leave the project alone.
use super::*;
use crate::device::ports;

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
fn esp32_builds_explain_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Blink");
    app.select_board(named("esp32")).unwrap();
    let project = app.project.clone();
    app.ask_build(&ctx, true, None);
    assert!(app.notice.contains(WHY) && app.dialog.is_none(), "{}", app.notice);
    assert!(app.project == project && !app.monitor.busy());
    // An assistant's edit still applies, but it cannot lead to a request to trust a build.
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited\n"}]);
    reply["action"] = json!("build");
    app.receive_agent(&reply.to_string()).unwrap();
    assert!(app.project.files[&app.active] == "// edited\n" && app.agent.build.is_none());
    assert!(app.agent.status.contains(WHY), "{}", app.agent.status);
    // The engine refuses too, whatever the window does.
    let snapshot = app.project.snapshot(named("esp32"), false, None).unwrap();
    let result = embedded_lab::desktop::Operation::default().run(&snapshot.bytes);
    assert!(result["error"].as_str().unwrap().contains(WHY), "{result}");
}

#[test]
fn boards_and_uploads_explain_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    app.dialog = Some(Dialog::Ports(ports::Ports::load(&ctx)));
    let text = settle(&mut app, &ctx);
    assert!(text.contains(WHY), "{text}");
    app.dialog = None;
    app.ask_upload(&ctx);
    let text = settle(&mut app, &ctx);
    assert!(text.contains(WHY) && app.upload.is_none(), "{text}");
}

#[test]
fn the_bridge_explains_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    app.dialog = Some(Dialog::ExternalApps(Default::default()));
    let text = settle(&mut app, &ctx);
    assert!(text.contains(WHY), "{text}");
    dialog_click(&mut app, &ctx, "Let external apps connect");
    assert!(!app.bridge.enabled);
    // Preferences copied from a Linux computer.
    app.enable_external_apps(true).unwrap();
    app.poll_bridge(&ctx);
    assert!(app.bridge.error.as_deref().unwrap().contains(WHY) && !app.bridge.listening());
}
