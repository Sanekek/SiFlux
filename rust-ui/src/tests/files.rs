use super::*;

fn file_menu(app: &mut App, ctx: &Context, y: f32) -> String {
    right_click(app, ctx, pos2(90., y))
}

#[test]
fn circuit_context_menus_edit_only_the_clicked_target() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("RGB"), false).unwrap();
    frame(&mut app, &ctx, vec![]);
    let original = app.project.graph.clone().unwrap();
    let pin = app.canvas.test_pins["uno.GND"];
    let menu = right_click(&mut app, &ctx, pin);
    assert!(menu.contains("Disconnect all from GND") && !menu.contains("Ctrl+X"), "{menu}");
    assert_eq!(app.project.graph.as_ref(), Some(&original));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.project.graph.as_ref(), Some(&original));
    right_click(&mut app, &ctx, pin);
    dialog_click(&mut app, &ctx, "Disconnect all from GND");
    let mut expected = original.clone();
    expected["wires"].as_array_mut().unwrap().retain(|w| w[0] != "uno.GND" && w[1] != "uno.GND");
    assert_ne!(original, expected);
    assert_eq!(app.project.graph.as_ref(), Some(&expected));
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(app.project.graph.as_ref(), Some(&original));

    let part = app.canvas.test_pins["pull.1"].lerp(app.canvas.test_pins["pull.2"], 0.5);
    let menu = right_click(&mut app, &ctx, part);
    for label in ["Cut", "Copy", "Paste", "Rotate", "Delete", "Undo", "Redo", "Select all"] {
        assert!(menu.lines().any(|s| s == label), "missing {label} in {menu}");
    }
    dialog_click(&mut app, &ctx, "Copy");
    right_click(&mut app, &ctx, part);
    dialog_click(&mut app, &ctx, "Paste");
    assert_eq!(
        app.project.graph.as_ref().unwrap()["parts"].as_object().unwrap().len(),
        original["parts"].as_object().unwrap().len() + 1
    );
}

#[test]
fn background_menu_follows_the_current_circuit_selection() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("RGB"), false).unwrap();
    frame(&mut app, &ctx, vec![]);
    let pins = &app.canvas.test_pins;
    let part = pins["pull.1"].lerp(pins["pull.2"], 0.5);
    let background = part + vec2(0., 48.);
    let menu = right_click(&mut app, &ctx, background);
    assert!(menu.contains("Ctrl+V") && !menu.contains("Ctrl+X"), "{menu}");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    click(&mut app, &ctx, part);
    for group in [false, true] {
        if group {
            frame(&mut app, &ctx, vec![key(Key::A, Modifiers::CTRL)]);
        }
        let menu = right_click(&mut app, &ctx, background);
        for label in ["Cut", "Copy", "Paste", "Rotate", "Delete", "Undo", "Redo", "Select all"] {
            assert!(menu.lines().any(|s| s == label), "missing {label} in {menu}");
        }
        dialog_click(&mut app, &ctx, "Rotate");
        let graph = app.project.graph.as_ref().unwrap();
        assert_eq!(graph["rotations"]["pull"], if group { 180 } else { 90 });
        assert_eq!(graph["rotations"]["a"] == 90, group);
    }
}

#[test]
fn files_menu_targets_the_clicked_row() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "original".into());
    app.active = "AGENTS.md".into();
    frame(&mut app, &ctx, vec![]);
    let menu = file_menu(&mut app, &ctx, 188.);
    assert!(menu.contains("Rename…") && menu.lines().any(|s| s == "Delete"), "{menu}");
    dialog_click(&mut app, &ctx, "Rename…");
    let Some(Dialog::FileName { original: Some(old), name, .. }) = &mut app.dialog else {
        panic!("missing rename")
    };
    assert_eq!(old, "extra.h");
    name.text = "new.h".into();
    dialog_click(&mut app, &ctx, "Rename");
    assert_eq!(app.project.files["new.h"], "original");
    assert!(!app.project.files.contains_key("extra.h"));
    assert_eq!(app.active, "AGENTS.md");
    file_menu(&mut app, &ctx, 188.);
    dialog_click(&mut app, &ctx, "Delete");
    assert!(app.dialog.is_none() && !app.project.files.contains_key("new.h"));
    assert_eq!(app.active, "AGENTS.md");
    assert!(app.draft_due.is_some());
}

#[test]
fn files_menu_protects_special_files_and_opens_without_selecting_on_right_click() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    for y in [128., 158.] {
        let menu = file_menu(&mut app, &ctx, y);
        assert!(menu.contains("Copy Relative Path") && menu.contains("New file…"));
        assert!(!menu.contains("Rename…") && !menu.contains("Delete"));
        assert_eq!(app.active, "Untitled.ino");
        dialog_click(&mut app, &ctx, "Open");
    }
    assert_eq!(app.active, "AGENTS.md");
    file_menu(&mut app, &ctx, 98.);
    dialog_click(&mut app, &ctx, "Collapse");
    assert!(app.panes.layout.collapsed);
    file_menu(&mut app, &ctx, 250.);
    dialog_click(&mut app, &ctx, "New file…");
    assert!(matches!(app.dialog, Some(Dialog::FileName { original: None, .. })));
}

#[test]
fn rename_rejects_collisions_and_invalid_paths_without_losing_content() {
    let mut project = Project::new("");
    project.files.insert("one.h".into(), "first".into());
    project.files.insert("two.h".into(), "second".into());
    for name in ["two.h", "TWO.h", "../escape.h", "AGENTS.md", "bad.exe", "a/b.h", "src/../b.h", "nul.h", ".h"] {
        assert!(project.with_file_name(Some("one.h"), name).is_err(), "{name}");
    }
    for name in ["one.hpp", "one.c", "second.ino", "src/deep/one.cpp", "notes.md", "README"] {
        assert_eq!(project.with_file_name(Some("one.h"), name).unwrap().files[name], "first");
    }
    assert!(project.with_file_name(Some("Untitled.ino"), "other.ino").is_err(), "the sketch needs its main file");
    assert_eq!(project.files["one.h"], "first");
    assert_eq!(project.files["two.h"], "second");
}

fn select_file(app: &mut App, ctx: &Context, y: f32, modifiers: Modifiers) {
    frame(app, ctx, vec![]);
    let pos = pos2(90., y);
    for pressed in [true, false] {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
            modifiers,
            events: vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.layout(ctx));
    }
}

fn copied_names(app: &mut App, ctx: &Context, y: f32) -> String {
    let menu = file_menu(app, ctx, y);
    assert!(!menu.contains("Delete"), "{menu}");
    clipboard_click(app, ctx, "Copy Relative Path")
}

#[test]
fn files_copy_paths_and_paste_snapshot_without_overwriting() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "original".into());
    app.save(Some("Example")).unwrap();
    frame(&mut app, &ctx, vec![]);
    file_menu(&mut app, &ctx, 188.);
    assert_eq!(
        clipboard_click(&mut app, &ctx, "Copy Path"),
        app.book.location().unwrap().join("Example").join("extra.h").to_str().unwrap()
    );
    file_menu(&mut app, &ctx, 188.);
    assert_eq!(clipboard_click(&mut app, &ctx, "Copy"), "original");
    app.project.files.insert("extra.h".into(), "edited".into());
    file_menu(&mut app, &ctx, 250.);
    dialog_click(&mut app, &ctx, "Paste As…");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.lines().any(|s| s == "extra_copy.h"), "{shown}");
    // Only the name is selected, and typing keeps the ending.
    frame(&mut app, &ctx, vec![Event::Text("EXTRA".into())]);
    dialog_click(&mut app, &ctx, "Paste");
    assert_eq!(app.project.files["extra.h"], "edited");
    assert!(dialog_labels(&mut app, &ctx).contains("EXTRA.h already exists. Choose another name."));
    let Some(Dialog::PasteCopy(name, _)) = &mut app.dialog else { panic!("missing paste") };
    name.text = "duplicate.h".into();
    dialog_click(&mut app, &ctx, "Paste");
    assert_eq!(app.active, "duplicate.h");
    assert_eq!(app.project.files["duplicate.h"], "original");
    assert!(app.project.with_copy("../escape.h", "").is_err());
    assert!(app.project.with_copy("EXTRA.h", "").is_err());
}

#[test]
fn files_cut_waits_for_confirmed_destination() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "original".into());
    frame(&mut app, &ctx, vec![]);
    file_menu(&mut app, &ctx, 188.);
    dialog_click(&mut app, &ctx, "Cut");
    file_menu(&mut app, &ctx, 98.);
    dialog_click(&mut app, &ctx, "Paste As…");
    assert_eq!(app.project.files["extra.h"], "original");
    let Some(Dialog::FileName { original: Some(old), name, .. }) = &mut app.dialog else { panic!("missing move") };
    assert_eq!(old, "extra.h");
    name.text = "moved.h".into();
    dialog_click(&mut app, &ctx, "Rename");
    assert_eq!(app.project.files["moved.h"], "original");
    assert!(!app.project.files.contains_key("extra.h"));
    assert!(app.file_clipboard.is_none());
}

#[test]
fn files_ctrl_toggles_and_shift_extends_in_tree_order_without_switching_views() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), String::new());
    app.attach().unwrap();
    app.panes.files();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(90., 128.));
    select_file(&mut app, &ctx, 218., Modifiers::CTRL);
    assert!(!app.wiring);
    assert_eq!(copied_names(&mut app, &ctx, 128.), "Untitled.ino\ncircuit.json");
    select_file(&mut app, &ctx, 158., Modifiers::SHIFT);
    assert_eq!(copied_names(&mut app, &ctx, 188.), "AGENTS.md\nextra.h\ncircuit.json");
    select_file(&mut app, &ctx, 188., Modifiers::CTRL);
    assert_eq!(copied_names(&mut app, &ctx, 158.), "AGENTS.md\ncircuit.json");
    select_file(&mut app, &ctx, 128., Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(copied_names(&mut app, &ctx, 128.), "Untitled.ino\nAGENTS.md\nextra.h\ncircuit.json");
    assert_eq!(app.active, "Untitled.ino");
    click(&mut app, &ctx, pos2(90., 218.));
    assert!(app.wiring);
    assert_eq!(app.panes.section, 2);
    assert!(file_menu(&mut app, &ctx, 218.).contains("Copy Relative Path\n"));
}

#[test]
fn copies_get_a_free_name() {
    let mut project = Project::new("");
    for (name, copy) in [
        ("sensors.h", "sensors_copy.h"),
        ("Sensors.H", "Sensors_copy2.H"),
        ("src/v1.2/pump.cpp", "src/v1.2/pump_copy.cpp"),
        ("README", "README_copy"),
    ] {
        assert_eq!(project.name_for_copy(name), if name == "Sensors.H" { copy } else { name });
        project.files.insert(name.to_lowercase(), String::new());
        assert_eq!(project.name_for_copy(name), copy);
        project.files.insert(copy.into(), String::new());
    }
}

#[test]
fn a_removed_file_comes_back_where_it_was() {
    let (_fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "original µ".into());
    app.save(Some("Example")).unwrap();
    app.panes.tabs = vec!["Example.ino".into(), "extra.h".into(), "AGENTS.md".into()];
    app.active = "extra.h".into();
    let (project, tabs) = (app.project.clone(), app.panes.tabs.clone());
    app.remove_file("extra.h");
    assert!(app.dirty() && app.active == "Example.ino" && app.panes.tabs == ["Example.ino", "AGENTS.md"]);
    assert!(dialog_labels(&mut app, &ctx).contains("Removed extra.h."));
    dialog_click(&mut app, &ctx, "Undo");
    assert!(app.project == project && !app.dirty());
    assert!(app.active == "extra.h" && app.panes.tabs == tabs);
    let shown = |app: &mut App| dialog_labels(app, &ctx).lines().any(|s| s == "Undo");
    assert!(!shown(&mut app));

    // Another message takes its place, also the one that it is saved.
    app.remove_file("extra.h");
    assert!(shown(&mut app));
    app.ask_save(false);
    assert!(!shown(&mut app) && !app.dirty());

    // What has the name now stays.
    app.project = project.clone();
    app.active = "extra.h".into();
    app.remove_file("extra.h");
    app.project.files.insert("EXTRA.h".into(), "new".into());
    dialog_click(&mut app, &ctx, "Undo");
    assert_eq!(app.notice, "Restored extra_copy.h.");
    assert!(app.active == "extra_copy.h" && app.panes.tabs.contains(&app.active));
    assert!(app.project.files["EXTRA.h"] == "new" && app.project.files["extra_copy.h"] == "original µ");

    // If it does not fit any more, it can be brought back later.
    app.project = project.clone();
    app.remove_file("extra.h");
    let fits = app.project.clone();
    app.project.files.insert("bad name?.h".into(), String::new());
    dialog_click(&mut app, &ctx, "Undo");
    assert!(shown(&mut app) && !app.project.files.contains_key("extra.h"), "{}", app.notice);
    app.project = fits;
    dialog_click(&mut app, &ctx, "Undo");
    assert_eq!(app.project.files["extra.h"], "original µ");

    // Another project never gets it, and the main file stays.
    app.project = project;
    app.remove_file("extra.h");
    app.replace(Project::new("Sketch"), false).unwrap();
    assert!(app.undo.is_none());
    app.remove_file("Untitled.ino");
    assert!(app.project.files.contains_key("Untitled.ino"));
}

#[test]
fn refused_file_names_say_why_in_a_few_words() {
    let project = Project::new("Blink");
    for (name, expected) in [
        ("motor", "Add an ending, like .h or .cpp"),
        ("motor.", "Add an ending, like .h or .cpp"),
        ("src/motor", "Add an ending, like .h or .cpp"),
        ("photo.png", "SiFlux can’t edit .png files"),
        ("src/photo µ.png", "SiFlux can’t edit .png files"),
        ("lib/motor.h", "Folders must be inside src/"),
        ("lib/motor", "Folders must be inside src/"),
        // These endings work, only not like this.
        ("motor.CPP", "Use .cpp, not .CPP"),
        ("motor.h ", "Remove the space at the end"),
        (".h", "Names can’t start with a dot"),
        ("src/notes.md", "Put .md files outside src/"),
        ("src/second.ino", "Put .ino files outside src/"),
        ("circuit.json", "SiFlux needs circuit.json itself"),
    ] {
        assert_eq!(project.with_file_name(None, name).unwrap_err().to_string(), expected, "{name}");
        // Without a window that shows the name, the message has it.
        let mut other = project.clone();
        other.files.insert(name.into(), String::new());
        assert_eq!(other.check().unwrap_err().to_string(), format!("{name}: {expected}"));
    }
    for name in ["motor.h", "src/deep/motor.cpp", "notes.md", "NOTES.TXT", "README"] {
        assert!(project.with_file_name(None, name).is_ok(), "{name}");
    }
}
