//! Windows and macOS, where simulators, boards and command-line assistants do not work yet.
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
fn builds_and_simulators_explain_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Blink");
    let project = app.project.clone();
    app.ask_build(&ctx, true, None);
    let text = settle(&mut app, &ctx);
    assert!(text.contains(WHY) && text.contains("Editing, wiring and libraries work here."), "{text}");
    assert!(!text.contains("Install Uno tools"), "{text}");
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none() && app.project == project && !app.monitor.busy());
    // An assistant's edit still applies, but it cannot lead to a request to trust a build.
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited\n"}]);
    reply["action"] = json!("build");
    app.receive_agent(&reply.to_string()).unwrap();
    assert!(app.project.files[&app.active] == "// edited\n" && app.agent.build.is_none());
    assert!(app.agent.status.contains(WHY), "{}", app.agent.status);
    // The engine refuses too, whatever the window does.
    let snapshot = app.project.snapshot("uno", false, None).unwrap();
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
fn choosers_and_the_bridge_explain_what_is_missing() {
    let (_fixture, mut app, ctx) = desktop();
    let error = crate::project::folder::choose(ctx.clone(), "Choose").err().unwrap();
    assert!(error.to_string().contains(WHY), "{error}");
    app.apply_preferences(false, false, true, true, true).unwrap();
    app.poll_bridge(&ctx);
    assert!(app.bridge.error.as_deref().unwrap().contains(WHY) && !app.bridge.listening());
}
