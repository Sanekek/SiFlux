//! Builds and simulations that assistants start: in the chat until it works, and for external apps.
use super::*;
use crate::assistant::{SIFLUX, bridge::Call};
use std::sync::mpsc::Receiver;

/// A project that the user trusts. The compiler seems to be there, but every build fails.
pub(super) fn trusted() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    app.book.trust(&app.project).unwrap();
    app.vouch();
    (fixture, app, ctx)
}

fn change(app: &App, text: &str, action: &str) -> Value {
    let mut reply = answer();
    reply["files"] = json!([{"name":app.project.main(),"text":text}]);
    reply["action"] = json!(action);
    reply
}

/// Waits for the reply or the build that is on.
pub(super) fn settle(app: &mut App, ctx: &Context) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.agent.busy() || app.monitor.busy() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
        // As in the update of the window: what ended in this frame is handled in it.
        let _ = ctx.run(RawInput::default(), |ctx| app.monitor.poll(ctx));
        let before = app.agent.messages.len();
        app.poll_agent(ctx);
        app.poll_bridge(ctx);
        // The next build may be on already.
        if app.agent.messages.len() > before && !app.agent.busy() {
            return;
        }
    }
}

pub(super) fn roles(app: &App) -> Vec<&str> {
    app.agent.messages.iter().map(|(role, _)| role.as_str()).collect()
}

pub(super) fn shown(app: &mut App, ctx: &Context) -> String {
    frame(app, ctx, vec![]);
    labels(frame(app, ctx, vec![]))
}

#[test]
fn the_assistant_builds_and_fixes_until_its_tries_are_used_up() {
    let (_fixture, mut app, ctx) = trusted();
    app.agent.auto.limit = Some(2);
    let show = app.monitor.show;
    app.agent.scripted = Some(change(&app, "// one\n", "build").to_string());
    app.send_agent("Blink", ctx.clone()).unwrap();
    settle(&mut app, &ctx);
    // The first build started with the reply, without a click.
    assert!(app.monitor.busy() && app.agent.verifying() && app.agent.auto.used == 1);
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Building") && text.contains("Try 1 of 2"), "{text}");
    app.agent.scripted = Some(change(&app, "// two\n", "build").to_string());
    settle(&mut app, &ctx);
    // Its result went to the assistant, and the next one starts.
    assert_eq!(roles(&app), ["You", "Codex", SIFLUX, "Codex"], "{}", app.agent.status);
    assert_eq!(app.agent.messages[2].1, "The build failed.");
    assert!(app.monitor.busy() && app.agent.auto.used == 2, "{}", app.agent.status);
    app.agent.scripted = Some(change(&app, "// three\n", "build").to_string());
    settle(&mut app, &ctx);
    assert!(!app.monitor.busy() && !app.agent.verifying());
    assert_eq!(app.project.files[&app.project.main()], "// three\n");
    assert_eq!(app.monitor.show, show, "it opens no panel");
    // From here the user decides. Going on gives it new tries.
    let text = shown(&mut app, &ctx);
    assert!(text.contains("2 tries used") && text.contains("The assistant wants to go on."), "{text}");
    dialog_click(&mut app, &ctx, "Go on");
    assert!(app.monitor.busy() && app.agent.auto.used == 1, "{}", app.agent.status);
    app.stop_run();
    app.agent.scripted = Some(answer().to_string());
    settle(&mut app, &ctx);
    app.poll_agent(&ctx);
    assert_eq!(app.agent.status, "Stopped");
    assert!(!app.agent.busy() && roles(&app).len() == 6, "a stopped run asks nothing");
    // A new message starts over.
    app.agent.auto.used = 2;
    app.send_agent("Thanks", ctx.clone()).unwrap();
    assert_eq!(app.agent.auto.used, 0);
    settle(&mut app, &ctx);
    assert!(!app.monitor.busy() && app.agent.build.is_none(), "it asked for nothing");
}

#[test]
fn the_assistant_stops_when_it_gets_no_further() {
    let (_fixture, mut app, ctx) = trusted();
    assert_eq!(app.agent.auto.limit, None);
    // Seven different errors, then one that comes back although its line moves.
    let mut errors: Vec<_> = (0..7).map(|n| format!("e{n}")).collect();
    errors.extend(["again".to_owned(), "other".into(), "again".into(), "other".into(), "again".into()]);
    app.agent.scripted = Some(change(&app, "// start\n", "build").to_string());
    app.send_agent("Blink", ctx.clone()).unwrap();
    settle(&mut app, &ctx);
    for (n, error) in errors.iter().enumerate() {
        assert!(app.monitor.busy() && app.agent.auto.used == n + 1, "{n}: {}", app.agent.status);
        app.monitor.pretend_to_debug();
        let text = shown(&mut app, &ctx);
        assert!(text.lines().any(|line| line == format!("Try {}", n + 1)), "{text}");
        let log = format!("<sketch>/blink.ino:{}:1: error: {error}", n + 1);
        let result = json!({"error":"Compilation failed","log":log});
        app.monitor.pretend_result(&app.project, app.board(), result);
        app.agent.scripted = Some(change(&app, &format!("// {n}\n"), "build").to_string());
        app.poll_agent(&ctx);
        // The reply may be there already, and the next build on.
        if app.agent.busy() {
            settle(&mut app, &ctx);
        }
    }
    assert!(!app.monitor.busy() && app.agent.build.is_some());
    let text = shown(&mut app, &ctx);
    assert!(text.contains("The assistant is stuck") && text.contains("It got the same result 3 times."), "{text}");
    dialog_click(&mut app, &ctx, "Go on");
    assert!(app.monitor.busy() && app.agent.auto.used == 1 && !app.agent.auto.stuck());
}

#[test]
fn a_reply_without_a_request_ends_the_loop() {
    let (_fixture, mut app, ctx) = trusted();
    app.agent.scripted = Some(change(&app, "// one\n", "build").to_string());
    app.send_agent("Blink", ctx.clone()).unwrap();
    settle(&mut app, &ctx);
    app.monitor.pretend_result(&app.project, app.board(), json!({"board":"uno"}));
    app.agent.scripted = Some(answer().to_string());
    app.poll_agent(&ctx);
    settle(&mut app, &ctx);
    assert_eq!(roles(&app), ["You", "Codex", SIFLUX, "Codex"]);
    assert_eq!(app.agent.messages[2].1, "The build succeeded.");
    assert!(!app.monitor.busy() && app.agent.status.is_empty() && app.agent.build.is_none());
    // The chat comes back with it.
    app.save(Some("Loop")).unwrap();
    let id = app.agent.chat.as_ref().unwrap().id;
    app.agent.reset();
    app.open_chat(id).unwrap();
    assert_eq!(roles(&app), ["You", "Codex", SIFLUX, "Codex"]);
    assert!(shown(&mut app, &ctx).contains("The build succeeded."));
}

#[test]
fn nothing_starts_without_trust_auto_or_tools() {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    app.replace(Project::new("Sketch"), false).unwrap();
    let ask = |app: &mut App, text: &str| {
        app.agent.scripted = Some(change(app, text, "build").to_string());
        app.send_agent("Blink", ctx.clone()).unwrap();
        settle(app, &ctx);
        assert!(!app.monitor.busy() && !app.agent.verifying() && app.agent.build.is_some());
        shown(app, &ctx)
    };
    let text = ask(&mut app, "// one\n");
    assert!(text.contains("Trust Untitled?") && text.contains("by itself"), "{text}");
    assert!(text.contains(crate::assistant::runs::reach().0), "{text}");
    dialog_click(&mut app, &ctx, "Skip");
    assert!(app.agent.build.is_none() && !app.trusts());
    // One click trusts the project and starts the build.
    ask(&mut app, "// two\n");
    dialog_click(&mut app, &ctx, "Trust and build");
    assert!(app.trusts() && app.monitor.busy() && app.dialog.is_none(), "{}", app.agent.status);
    app.agent.auto.on = false;
    settle(&mut app, &ctx);
    app.poll_agent(&ctx);
    assert!(app.agent.status.ends_with("The assistant sees it with your next message."), "{}", app.agent.status);
    assert!(!app.agent.busy(), "another request is up to the user");
    let text = ask(&mut app, "// three\n");
    assert!(text.contains("Ready to build") && !text.contains("Trust"), "{text}");
    app.agent.auto.on = true;
    fixture.forget_tools();
    fs::remove_file(fixture.plain().join("ready")).unwrap();
    ask(&mut app, "// four\n");
    dialog_click(&mut app, &ctx, "Build");
    assert!(matches!(app.dialog, Some(Dialog::Setup(_))) && app.agent.build.is_some());
}

#[test]
fn a_change_during_the_run_stops_the_loop() {
    let (_fixture, mut app, ctx) = trusted();
    app.agent.scripted = Some(change(&app, "// one\n", "build").to_string());
    app.send_agent("Blink", ctx.clone()).unwrap();
    settle(&mut app, &ctx);
    let main = app.project.main();
    app.project.files.insert(main, "// mine\n".into());
    app.edited_here();
    settle(&mut app, &ctx);
    app.poll_agent(&ctx);
    assert!(app.agent.status.contains("the project changed"), "{}", app.agent.status);
    assert_eq!(roles(&app), ["You", "Codex"]);
}

#[test]
fn a_result_of_another_run_is_not_handed_over() {
    let (_fixture, mut app, ctx) = trusted();
    app.agent.scripted = Some(change(&app, "// one\n", "build").to_string());
    app.send_agent("Blink", ctx.clone()).unwrap();
    settle(&mut app, &ctx);
    assert!(app.agent.verifying() && app.monitor.contacts.fixed, "it cannot be restarted");
    // Two things happen before SiFlux draws again.
    app.monitor.pretend_result(&app.project, app.board(), json!({"board":"uno"}));
    app.monitor.replay(false).unwrap();
    app.poll_agent(&ctx);
    assert!(app.agent.status.contains("Another run"), "{}", app.agent.status);
    assert_eq!(roles(&app), ["You", "Codex"]);
    // The same for an app, whose result comes before the next run of the chat.
    app.bridge.approved = vec![1];
    let revised = revision(&mut app, 1);
    let reply = call(&mut app, 1, "run_project", json!({"revision":revised,"action":"build"}));
    app.poll_bridge(&ctx);
    app.monitor.pretend_result(&app.project, app.board(), json!({"board":"uno"}));
    app.agent.build = Some((app.project.clone(), app.board(), Action::Build));
    app.collect_app_run();
    app.run_for_chat(&ctx).unwrap();
    app.poll_bridge(&ctx);
    let report = reply.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(report["ok"]["state"], "The build succeeded. Nothing was simulated.", "{report}");
}

pub(super) fn call(app: &mut App, connection: u64, tool: &str, arguments: Value) -> Receiver<Value> {
    let (call, answer) = Call::new(connection, "Test Client".into(), tool.into(), arguments);
    app.bridge_call(call);
    answer
}

pub(super) fn revision(app: &mut App, connection: u64) -> Value {
    call(app, connection, "get_project", json!({})).try_recv().unwrap()["ok"]["revision"].clone()
}

pub(super) fn error(reply: &Receiver<Value>) -> String {
    reply.try_recv().expect("answered")["error"].as_str().expect("refused").to_owned()
}

#[test]
fn external_apps_build_once_the_user_trusts_the_project() {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.bridge.approved = vec![1, 2];
    let revised = revision(&mut app, 1);
    let run = |app: &mut App, connection, arguments: Value| {
        let reply = call(app, connection, "run_project", arguments);
        app.poll_bridge(&ctx);
        reply
    };
    let build = json!({"revision":revised,"action":"build"});
    for (arguments, expected) in [
        (json!({"revision":"old","action":"build"}), "changed since get_project"),
        (json!({"revision":revised,"action":"upload"}), "action build or simulate"),
        (json!({"revision":revised,"action":"build","seconds":61}), "from 1 to 60"),
        (json!({"revision":revised,"action":"build","port":"ttyUSB0"}), "takes no port"),
    ] {
        let refused = error(&run(&mut app, 1, arguments));
        assert!(refused.contains(expected), "{refused}");
    }
    // The bar asks. Another app waits for the answer.
    let first = run(&mut app, 1, build.clone());
    assert!(first.try_recv().is_err() && !app.monitor.busy());
    let text = shown(&mut app, &ctx);
    assert!(text.contains("Test Client wants to build and simulate this project."), "{text}");
    assert!(error(&run(&mut app, 2, build.clone())).contains("busy"));
    dialog_click(&mut app, &ctx, "Don’t trust");
    assert!(error(&first).contains("does not trust") && !app.monitor.busy() && !app.trusts());
    // It can't ask over and over, but another one may.
    assert!(error(&run(&mut app, 1, build.clone())).contains("does not trust"));
    let second = run(&mut app, 2, build.clone());
    dialog_click(&mut app, &ctx, "Trust");
    if !embedded_lab::platform::limits_files() {
        // There is more to know here than fits into the bar.
        assert!(!app.trusts());
        dialog_click(&mut app, &ctx, "Trust and build");
    }
    assert!(app.trusts() && app.monitor.busy(), "{}", app.notice);
    assert!(error(&run(&mut app, 1, build.clone())).contains("busy"));
    settle(&mut app, &ctx);
    let report = second.recv_timeout(Duration::from_secs(10)).unwrap()["ok"].clone();
    assert_eq!(report["state"], "The build failed.", "{report}");
    assert_eq!(app.notice, "The build failed. Test Client got the result.");
    // From now on it needs no click, also not for the first one. The user can stop it.
    let third = run(&mut app, 1, build.clone());
    assert!(app.monitor.busy() && shown(&mut app, &ctx).contains("Test Client builds your project."));
    app.stop_run();
    settle(&mut app, &ctx);
    app.poll_bridge(&ctx);
    assert!(error(&third).contains("The user stopped this run."));
    // What it did is part of the project that it reads, but not after a change.
    let failed = run(&mut app, 1, build);
    settle(&mut app, &ctx);
    app.poll_bridge(&ctx);
    let failed = failed.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(failed["ok"].is_object(), "{failed}");
    let last = |app: &mut App| {
        call(app, 1, "get_project", json!({})).try_recv().unwrap()["ok"]["last_run"]["state"].clone()
    };
    assert_eq!(last(&mut app), "The build failed.");
    let main = app.project.main();
    app.project.files.insert(main, "// mine\n".into());
    app.edited_here();
    assert_eq!(last(&mut app), Value::Null);
}

#[test]
fn external_apps_hear_what_stops_a_run() {
    let (fixture, mut app, ctx) = trusted();
    app.bridge.approved = vec![1];
    let revised = revision(&mut app, 1);
    let build = json!({"revision":revised,"action":"build"});
    // A project with a new board has no simulator, or no tools.
    fs::remove_file(fixture.plain().join("ready")).unwrap();
    let reply = call(&mut app, 1, "run_project", build.clone());
    app.poll_bridge(&ctx);
    assert!(error(&reply).contains("Tools → Compiler setup") && app.dialog.is_none());
    fixture.forget_tools();
    // A change makes the question void, and so does another project.
    app.book.forget_trust(&app.project.name).unwrap();
    app.vouch();
    fs::write(fixture.plain().join("ready"), []).unwrap();
    let reply = call(&mut app, 1, "run_project", build);
    app.poll_bridge(&ctx);
    assert!(reply.try_recv().is_err(), "it waits for the user");
    let main = app.project.main();
    app.project.files.insert(main, "// mine\n".into());
    app.edited_here();
    app.poll_bridge(&ctx);
    assert!(error(&reply).contains("changed since get_project"));
    let build = json!({"revision":revision(&mut app, 1),"action":"build"});
    let reply = call(&mut app, 1, "run_project", build);
    app.poll_bridge(&ctx);
    assert!(reply.try_recv().is_err(), "it asks again");
    app.replace(Project::new("Blink"), false).unwrap();
    assert!(error(&reply).contains("changed since get_project"));
    assert!(!shown(&mut app, &ctx).contains("wants to build"));
}

#[test]
fn passwords_are_hidden_in_results() {
    let (_fixture, mut app, ctx) = trusted();
    let main = app.project.main();
    let source = "const char* password = \"sunny-Day42\";\nvoid setup(){}\nvoid loop(){}\n";
    app.project.files.insert(main, source.into());
    app.edited_here();
    app.bridge.approved = vec![1];
    let revised = revision(&mut app, 1);
    let reply = call(&mut app, 1, "run_project", json!({"revision":revised,"action":"build"}));
    app.poll_bridge(&ctx);
    assert!(app.monitor.busy());
    let log = "<sketch>/blink.ino:1:5: error: near \"sunny-Day42\"";
    app.monitor.pretend_result(&app.project, app.board(), json!({"error":"Compilation failed","log":log}));
    app.poll_bridge(&ctx);
    let report = reply.recv_timeout(Duration::from_secs(10)).unwrap()["ok"].to_string();
    assert!(report.contains("near") && !report.contains("sunny"), "{report}");
}

#[test]
#[ignore = "simulator avr: a run for an external app, from the build to its result"]
fn an_app_sees_what_the_circuit_does() {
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
    let revised = revision(&mut app, 1);
    let mut run = |action: &str| {
        let arguments = json!({"revision":revised,"action":action,"seconds":2});
        let reply = call(&mut app, 1, "run_project", arguments);
        app.poll_bridge(&ctx);
        assert!(app.monitor.busy(), "{}", app.notice);
        let until = Instant::now() + Duration::from_secs(60);
        while app.monitor.busy() {
            assert!(Instant::now() < until);
            let _ = ctx.run(RawInput::default(), |ctx| app.monitor.poll(ctx));
            std::thread::sleep(Duration::from_millis(5));
        }
        app.poll_bridge(&ctx);
        reply.recv_timeout(Duration::from_secs(20)).unwrap()["ok"].clone()
    };
    let built = run("build");
    assert_eq!(built["state"], "The build succeeded. Nothing was simulated.", "{built}");
    assert!(built["flash"]["used"].as_u64().unwrap() > 1000, "{built}");
    let ran = run("simulate");
    assert_eq!(ran["state"], "The build succeeded and the sketch ran in the simulator.", "{ran}");
    let seconds = ran["seconds"].as_f64().unwrap();
    assert!((1. ..4.).contains(&seconds), "{ran}");
    assert!(ran["serial"].as_str().unwrap().starts_with("tick\r\ntick"), "{ran}");
    assert_eq!((&ran["pins"][0]["pin"], &ran["pins"][0]["end"]), (&json!("D8"), &json!("high")), "{ran}");
    let current = ran["circuit_at_end"]["milliamps"]["LED1"].as_f64().unwrap();
    assert!((5. ..20.).contains(&current), "{ran}");
}
