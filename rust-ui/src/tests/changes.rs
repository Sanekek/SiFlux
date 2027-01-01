//! Changes of assistants: they apply at once, the user sees each one and can take it back.
use super::*;
use crate::editor::Typed;

/// The circuit of a button with a resistor, open and trusted.
fn button_circuit() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = desktop();
    let mut base = Project::new("Circuit");
    base.graph = Some(json!({
        "version": 2,
        "parts": {
            "uno": "Uno Rev3",
            "sw": "Pushbutton",
            "r2": "Resistor",
            "r1": "Resistor",
            "led": "LED"
        },
        "properties": {"r2": {"ohms": 10000}, "r1": {"ohms": 330}, "led": {"color": "red"}},
        "layout": {
            "uno": [60, 124],
            "sw": [360, 154],
            "r2": [360, 36],
            "r1": [360, 286],
            "led": [604, 286]
        },
        "wires": [
            ["uno.D2", "sw.A"],
            ["sw.B", "uno.GND"],
            ["uno.5V", "r2.1"],
            ["r2.2", "sw.A"],
            ["uno.D13", "r1.1"],
            ["r1.2", "led.A"],
            ["led.K", "uno.GND"]
        ]
    }));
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
    app.book.trust(&app.project).unwrap();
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
    assert!(app.agent.build.is_some() && !app.monitor.busy(), "nothing starts before the reply is complete");
    assert!(app.trusts(), "the user trusts the project, whoever of the two writes it");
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
fn undoing_does_not_bring_back_what_nobody_trusted() {
    let undo_hunks = |app: &mut App| app.decide_changes(false);
    let undo_step = |app: &mut App| {
        let main = app.project.main();
        let text = app.project.files[&main].clone();
        let page = app.editor.page(&main, &text);
        let own = page.undo(true).unwrap();
        let removed = page.removed();
        let text = page.text.clone();
        app.typed(&main, Typed { text, own, removed });
    };
    let ways: [&dyn Fn(&mut App); 3] = [&App::undo_edit, &undo_hunks, &undo_step];
    for undo in ways {
        for outside in [true, false] {
            let (_fixture, mut app, _ctx) = button_circuit();
            let main = app.project.main();
            if outside {
                app.project.files.insert(main.clone(), "// from elsewhere\n".into());
                app.edited();
            }
            let old = app.project.files[&main].clone();
            let mut reply = answer();
            reply["files"] = json!([{"name":main,"text":"// new\n"}]);
            app.receive_agent(&reply.to_string()).unwrap();
            trust(&mut app);
            undo(&mut app);
            assert_eq!(app.project.files[&main], old);
            assert_eq!(app.trusts(), !outside);
        }
    }
}

#[test]
fn keep_all_and_undo_all_cover_code_and_wiring_from_both_views() {
    let (_fixture, mut app, ctx) = button_circuit();
    app.project.files.insert("more.h".into(), "// more\n".into());
    app.edited_here();
    let (base, main) = (app.project.clone(), app.project.main());
    let mut reply = switch(&main);
    reply["files"].as_array_mut().unwrap().push(json!({"name":"more.h","text":"// less\n"}));
    for from_code in [false, true] {
        for keep in [true, false] {
            frame(&mut app, &ctx, vec![]);
            trust(&mut app);
            app.receive_agent(&reply.to_string()).unwrap();
            let changed = app.project.clone();
            assert!(app.wiring);
            if from_code {
                // Also from a file that has no changes itself.
                dialog_click(&mut app, &ctx, "Next");
                assert!(!app.wiring && shown(&mut app, &ctx).contains("the wiring"));
                app.active = "AGENTS.md".into();
            }
            dialog_click(&mut app, &ctx, if keep { "Keep all" } else { "Undo all" });
            assert!(!app.canvas.marked() && app.under_review().is_empty());
            assert_eq!(app.project.files, if keep { &changed } else { &base }.files);
            assert_eq!(wiring(&app.project), wiring(if keep { &changed } else { &base }));
            assert!(app.trusts());
            app.replace(base.clone(), true).unwrap();
        }
    }
    // The wiring waits for the end of a run, so nothing is half undone.
    app.receive_agent(&reply.to_string()).unwrap();
    dialog_click(&mut app, &ctx, "Next");
    let changed = app.project.clone();
    app.monitor.pretend_to_debug();
    dialog_click(&mut app, &ctx, "Undo all");
    assert!(app.project == changed && app.canvas.marked());
}

#[test]
fn next_goes_from_the_wiring_through_the_code_and_back() {
    let (_fixture, mut app, ctx) = button_circuit();
    let main = app.project.main();
    app.receive_agent(&switch(&main).to_string()).unwrap();
    dialog_click(&mut app, &ctx, "Next");
    assert!(!app.wiring && app.active == main);
    dialog_click(&mut app, &ctx, "Next");
    assert!(app.wiring);
    dialog_click(&mut app, &ctx, "Undo all");
    tool_click(&mut app, &ctx, "Undo");
    assert_eq!(ohms(&app, "r1"), 470, "undoing can be undone");
}

#[test]
fn keys_undo_and_redo_wiring_of_assistants() {
    let (_fixture, mut app, ctx) = button_circuit();
    let base = app.project.clone();
    app.receive_agent(&resistor("r1", "470").to_string()).unwrap();
    let changed = app.project.clone();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(wiring(&app.project), wiring(&base));
    assert!(!app.canvas.marked());
    frame(&mut app, &ctx, vec![key(Key::Y, Modifiers::COMMAND)]);
    assert_eq!(app.project, changed);
    assert!(app.trusts());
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
fn undo_all_keeps_newer_text_of_files_that_are_not_shown() {
    let (_fixture, mut app, ctx) = button_circuit();
    let main = app.project.main();
    for name in [&main, "more.h"] {
        app.project.files.insert(name.into(), "int a;\nint b;\n".into());
    }
    app.edited_here();
    let mut reply = switch(&main);
    reply["files"] = json!([{"name":main,"text":"int c;\nint b;\n"},{"name":"more.h","text":"int c;\nint b;\n"}]);
    app.receive_agent(&reply.to_string()).unwrap();
    // Other parts of SiFlux and other programs write to the files while the wiring is in view.
    for name in [&main, "more.h"] {
        app.project.files.get_mut(name).unwrap().push_str("int mine;\n");
    }
    app.edited();
    dialog_click(&mut app, &ctx, "Undo all");
    for name in [&main, "more.h"] {
        assert_eq!(app.project.files[name], "int a;\nint b;\nint mine;\n");
    }
}

#[test]
fn undoing_the_last_reply_leaves_nothing_to_review() {
    let (_fixture, mut app, ctx) = button_circuit();
    app.project.files.insert("more.h".into(), "// more\n".into());
    let mut reply = answer();
    reply["files"] = json!([{"name":"more.h","text":"// less\n"}]);
    app.receive_agent(&reply.to_string()).unwrap();
    // The wiring did not change, but its view says that the code did.
    assert!(app.wiring && shown(&mut app, &ctx).contains("Changes to review · 1 file"));
    app.undo_edit();
    assert!(app.under_review().is_empty());
    assert!(!shown(&mut app, &ctx).contains("to review"));
}

#[test]
fn another_board_or_a_change_on_disk_keeps_the_marks() {
    let label = |app: &App| app.project.graph.as_ref().unwrap()["parts"].clone();
    let (_fixture, mut app, ctx) = button_circuit();
    app.receive_agent(&resistor("r1", "470").to_string()).unwrap();
    app.select_board(named("nano")).unwrap();
    assert!(app.canvas.marked());
    dialog_click(&mut app, &ctx, "Undo all");
    assert_eq!((ohms(&app, "r1"), app.board().id), (json!(330), "nano"));
    assert_eq!(label(&app)["uno"], "AVR nano");

    app.receive_agent(&resistor("r1", "470").to_string()).unwrap();
    let mut disk = app.project.clone();
    disk.graph.as_mut().unwrap()["properties"]["r2"] = json!({"ohms":12000});
    app.install(disk).unwrap();
    assert!(app.canvas.marked());
    dialog_click(&mut app, &ctx, "Undo all");
    assert_eq!((ohms(&app, "r1"), ohms(&app, "r2")), (json!(330), json!(12000)));

    app.receive_agent(&resistor("r1", "470").to_string()).unwrap();
    app.replace(Project::new("Circuit"), true).unwrap();
    assert!(!app.canvas.marked(), "another project has nothing to decide");
}

#[test]
fn an_external_change_waits_for_uploads_and_is_not_undone_during_a_run() {
    let (_fixture, mut app, ctx) = button_circuit();
    let edit = app.project.review(&resistor("r1", "470").to_string(), false).unwrap();
    app.accept(edit.0, &edit.1).unwrap();
    app.say_changed("Cursor");
    assert!(app.can_undo());
    app.monitor.pretend_to_debug();
    assert!(!app.can_undo());
    assert!(!shown(&mut app, &ctx).lines().any(|line| line == "Undo"));
}

#[test]
fn creating_files_editing_agents_md_and_targeted_edits_review_and_undo_cleanly() {
    let (_fixture, mut app, ctx) = desktop();
    let base = app.project.clone();
    let main = app.project.main();

    // 1. Create new files (.h and src/*.cpp) + edit AGENTS.md + targeted edit on main sketch.
    let mut reply = answer();
    reply["files"] = json!([
        {"name": "motor.h", "text": "#pragma once\nvoid spin();\n"},
        {"name": "src/motor.cpp", "text": "#include \"../motor.h\"\nvoid spin() {}\n"}
    ]);
    reply["edits"] = json!([
        {"name": "AGENTS.md", "old": "Avoid unnecessary dependencies.", "new": "Avoid unnecessary dependencies and keep files small."},
        {"name": main, "old": "void setup()", "new": "#include \"motor.h\"\nvoid setup()"}
    ]);
    app.receive_agent(&reply.to_string()).unwrap();
    assert_eq!(app.project.files["motor.h"], "#pragma once\nvoid spin();\n");
    assert_eq!(app.project.files["src/motor.cpp"], "#include \"../motor.h\"\nvoid spin() {}\n");
    assert!(app.project.files["AGENTS.md"].contains("keep files small."));
    assert!(app.project.files[&main].contains("#include \"motor.h\""));
    assert_eq!(app.under_review().len(), 4);
    assert!(app.editor.page_of("motor.h").unwrap().created);

    // Open the newly created file, then Undo all -> removes new files cleanly and restores active tab.
    app.open_line("motor.h".into(), 1);
    assert_eq!(app.active, "motor.h");
    app.decide_changes(false);
    assert_eq!(app.project.files, base.files);
    assert!(app.under_review().is_empty());
    assert!(!app.panes.tabs.contains(&"motor.h".to_string()));
    assert_eq!(app.active, main);
    assert!(app.editor.page_of("motor.h").is_none());

    // 2. Edit -> Undo last AI change (undo_edit) also removes newly created files and closes their tabs.
    app.receive_agent(&reply.to_string()).unwrap();
    app.open_line("src/motor.cpp".into(), 1);
    assert_eq!(app.active, "src/motor.cpp");
    app.undo_edit();
    assert_eq!(app.project.files, base.files);
    assert!(app.under_review().is_empty());
    assert!(!app.panes.tabs.contains(&"src/motor.cpp".to_string()));
    assert_eq!(app.active, main);

    // 3. Ctrl+Z on a newly created file removes it cleanly; Keep all keeps it permanently.
    let mut create_one = answer();
    create_one["files"] = json!([{"name": "notes.md", "text": "# Notes\n"}]);
    app.receive_agent(&create_one.to_string()).unwrap();
    app.open_line("notes.md".into(), 1);
    {
        let page = app.editor.page("notes.md", "# Notes\n");
        let own = page.undo(true).unwrap();
        let typed = Typed { text: page.text.clone(), own, removed: page.removed() };
        assert!(typed.removed);
        app.typed("notes.md", typed);
    }
    assert!(!app.project.files.contains_key("notes.md"));
    assert_eq!(app.active, main);

    // Keep all clears `created` so emptying the kept file manually does not delete it.
    app.receive_agent(&create_one.to_string()).unwrap();
    app.decide_changes(true);
    assert!(app.project.files.contains_key("notes.md"));
    assert!(!app.editor.page_of("notes.md").unwrap().created);
    assert!(app.under_review().is_empty());

    // Typing beside a newly created file then clicking Undo all preserves user text and clears `created`,
    // so a later Ctrl+Z back to empty does not unexpectedly delete the file.
    let mut create_two = answer();
    create_two["files"] = json!([{"name": "user_kept.h", "text": "#pragma once\n"}]);
    app.receive_agent(&create_two.to_string()).unwrap();
    {
        let at = "#pragma once\n".len();
        let typed = app.editor.change(
            "user_kept.h",
            "#pragma once\n",
            vec![crate::editor::text::Splice::new(at..at, "int mine = 1;\n")],
        );
        app.typed("user_kept.h", typed);
    }
    app.decide_changes(false);
    assert_eq!(app.project.files.get("user_kept.h").map(String::as_str), Some("int mine = 1;\n"));
    assert!(!app.editor.page_of("user_kept.h").unwrap().created);
    {
        let page = app.editor.page("user_kept.h", "int mine = 1;\n");
        let own = page.undo(true).unwrap();
        let typed = Typed { text: page.text.clone(), own, removed: page.removed() };
        assert!(!typed.removed, "Ctrl+Z after leaving review must not delete the file");
        app.typed("user_kept.h", typed);
    }
    assert!(app.project.files.contains_key("user_kept.h"));

    // 4. Failed targeted edit is atomic: nothing changes when a second edit fails to match.
    let snapshot = app.project.clone();
    let mut bad = answer();
    bad["edits"] = json!([
        {"name": "notes.md", "old": "# Notes", "new": "# Changed"},
        {"name": "notes.md", "old": "does not exist", "new": "oops"}
    ]);
    assert!(app.receive_agent(&bad.to_string()).is_err());
    assert_eq!(app.project, snapshot);
    assert!(app.under_review().is_empty());

    // 5. Chat-only mode still blocks targeted edits and new files.
    app.agent.chat_only = true;
    let mut chat_edit = answer();
    chat_edit["edits"] = json!([{"name": "notes.md", "old": "# Notes", "new": "# Nope"}]);
    assert!(app.receive_agent(&chat_edit.to_string()).is_err());
    let mut chat_create = answer();
    chat_create["files"] = json!([{"name": "extra.h", "text": "// nope\n"}]);
    assert!(app.receive_agent(&chat_create.to_string()).is_err());
    assert_eq!(app.project, snapshot);
    let _ = ctx;
}
