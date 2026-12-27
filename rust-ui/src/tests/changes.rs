//! Changes of assistants: they apply at once, the user sees each one and can take it back.
use super::*;

/// The circuit of a button with a resistor, open and trusted.
fn button_circuit() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = desktop();
    let mut base = Project::new("Circuit");
    let mut graph: Value = serde_json::from_str(include_str!("../../../fixtures/button.json")).unwrap();
    graph["version"] = json!(2);
    base.graph = Some(graph);
    app.replace(base, true).unwrap();
    trust(&mut app);
    frame(&mut app, &ctx, vec![]);
    (fixture, app, ctx)
}

/// Replaces the button with a switch and changes a resistor and the sketch.
fn switch(main: &str) -> Value {
    let mut reply = answer();
    reply["parts"] = json!([
        {"id":"toggle","kind":"Switch","x":520,"y":50,"rotation":0,"value":""},
        {"id":"r1","kind":"Resistor","x":360,"y":286,"rotation":0,"value":"470"}
    ]);
    reply["remove"] = json!(["sw"]);
    reply["connect"] =
        json!([{"a":"uno.D2","b":"toggle.A"},{"a":"toggle.B","b":"uno.GND"},{"a":"r2.2","b":"toggle.A"}]);
    reply["files"] = json!([{"name":main,"text":"// new\n"}]);
    reply
}

fn resistor(id: &str, ohms: &str) -> Value {
    let mut reply = answer();
    reply["parts"] = json!([{"id":id,"kind":"Resistor","x":360,"y":286,"rotation":0,"value":ohms}]);
    reply
}

/// As after a build that the user approved.
fn trust(app: &mut App) {
    app.book.trust(&app.project, app.board()).unwrap();
    app.vouch();
    assert!(app.trusts());
}

/// The wiring in the order that every edit brings it into.
fn wiring(project: &Project) -> Value {
    let graph = serde_json::to_vec(project.graph.as_ref().unwrap()).unwrap();
    embedded_lab::desktop::describe(&graph).unwrap()["graph"].take()
}

fn ohms(app: &App, id: &str) -> Value {
    app.project.graph.as_ref().unwrap()["properties"][id]["ohms"].clone()
}

fn shown(app: &mut App, ctx: &Context) -> String {
    frame(app, ctx, vec![]);
    labels(frame(app, ctx, vec![]))
}

#[test]
fn a_reply_changes_wiring_and_code_at_once_and_is_marked() {
    let (_fixture, mut app, ctx) = button_circuit();
    let (base, main) = (app.project.clone(), app.project.main());
    let mut reply = switch(&main);
    reply["action"] = json!("build");
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!((ohms(&app, "r1"), app.project.files[&main].as_str()), (json!(470), "// new\n"));
    let parts = &app.project.graph.as_ref().unwrap()["parts"];
    assert!(parts.get("sw").is_none() && parts["toggle"] == "Switch");
    assert!(app.wiring && app.dirty() && app.canvas.marked());
    assert!(app.agent.build.is_some() && !app.monitor.busy(), "a build still waits for the user");
    assert!(!app.trusts(), "the user did not write this");
    let text = shown(&mut app, &ctx);
    for part in ["1 added", "changed", "1 removed", "1 file", "Keep all", "Undo all", "Next"] {
        assert!(text.contains(part), "{part} missing from {text}");
    }
    // What is gone is still to be seen.
    assert!(text.lines().any(|line| line == "sw") && text.lines().any(|line| line == "toggle"), "{text}");
    app.undo_edit();
    assert_eq!(app.project, base);
    assert!(!app.canvas.marked() && !shown(&mut app, &ctx).contains("Undo all"));
}

#[test]
fn the_wiring_is_kept_or_undone_and_next_leads_to_the_code() {
    let (_fixture, mut app, ctx) = button_circuit();
    let (base, main) = (app.project.clone(), app.project.main());
    app.receive_agent(&switch(&main).to_string()).unwrap();
    dialog_click(&mut app, &ctx, "Next");
    assert!(!app.wiring && app.active == main);
    assert!(shown(&mut app, &ctx).contains("the wiring"));
    dialog_click(&mut app, &ctx, "Next");
    assert!(app.wiring);
    trust(&mut app);
    dialog_click(&mut app, &ctx, "Undo all");
    assert_eq!(wiring(&app.project), wiring(&base));
    assert_eq!(app.project.files[&main], "// new\n", "the code is decided on its own");
    assert!(!app.canvas.marked() && !app.trusts());
    tool_click(&mut app, &ctx, "Undo");
    assert_eq!(ohms(&app, "r1"), 470);

    app.receive_agent(&resistor("r1", "1000").to_string()).unwrap();
    let changed = app.project.clone();
    dialog_click(&mut app, &ctx, "Keep all");
    assert!(app.project == changed && !app.canvas.marked());
}

#[test]
fn keys_undo_wiring_of_assistants_and_never_pass_it_off_as_the_users() {
    let (_fixture, mut app, ctx) = button_circuit();
    let base = app.project.clone();
    app.receive_agent(&resistor("r1", "470").to_string()).unwrap();
    let changed = app.project.clone();
    frame(&mut app, &ctx, vec![]);
    trust(&mut app);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(wiring(&app.project), wiring(&base));
    assert!(!app.canvas.marked());
    trust(&mut app);
    frame(&mut app, &ctx, vec![key(Key::Y, Modifiers::CTRL)]);
    assert_eq!(app.project, changed);
    assert!(!app.trusts(), "redo brings back what the assistant wrote");
}

#[test]
fn wiring_waits_during_a_build_and_shows_new_problems() {
    let (_fixture, mut app, ctx) = button_circuit();
    let main = app.project.main();
    // The LED gets far too much current.
    app.receive_agent(&resistor("r1", "10").to_string()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let text = loop {
        let text = shown(&mut app, &ctx);
        if text.contains("problem") || Instant::now() > deadline {
            break text;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(text.contains("problem"), "{text}");
    app.receive_agent(&switch(&main).to_string()).unwrap();
    assert!(shown(&mut app, &ctx).contains("Undo all"));
}

#[test]
fn a_refused_reply_changes_nothing() {
    let (_fixture, mut app, ctx) = button_circuit();
    let base = app.project.clone();
    let mut reply = switch(&app.project.main());
    reply["connect"] = json!([{"a":"uno.D2","b":"toggle.Z"}]);
    assert!(app.receive_agent(&reply.to_string()).is_err());
    assert!(app.project == base && !app.canvas.marked() && app.trusts());
    assert!(!shown(&mut app, &ctx).contains("Undo all"));
}

#[test]
fn a_pasted_reply_applies_and_can_be_undone() {
    let (_fixture, mut app, ctx) = button_circuit();
    let base = app.project.clone();
    app.dialog = Some(Dialog::PasteReply(Default::default()));
    assert!(shown(&mut app, &ctx).contains("Paste AI reply"));
    let paste = |app: &mut App, text: String| {
        let Some(Dialog::PasteReply(paste)) = &mut app.dialog else { panic!("closed") };
        paste.reply = text;
    };
    paste(&mut app, "{".into());
    dialog_click(&mut app, &ctx, "Apply");
    assert!(app.dialog.is_some() && app.project == base, "a broken reply stays to be corrected");
    paste(&mut app, resistor("r1", "470").to_string());
    dialog_click(&mut app, &ctx, "Apply");
    assert!(app.dialog.is_none() && ohms(&app, "r1") == 470 && app.canvas.marked());
    assert!(shown(&mut app, &ctx).contains("The pasted reply changed your project."));
    app.undo();
    assert_eq!(app.project, base);
}
