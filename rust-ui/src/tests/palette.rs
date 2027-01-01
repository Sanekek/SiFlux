//! The field to get to files and commands, and the review of an assistant's edits.
use super::*;
use crate::shell::{palette::Palette, view_switch::View};

fn open(app: &mut App, ctx: &Context, commands: bool, typed: &str) -> String {
    app.palette = Some(Palette::new(commands));
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![Event::Text(typed.into())]);
    labels(frame(app, ctx, vec![]))
}

fn press(app: &mut App, ctx: &Context, name: Key) {
    frame(app, ctx, vec![key(name, Modifiers::NONE)]);
}

#[test]
fn a_few_letters_open_a_file() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    for name in ["motor_driver.cpp", "motor.h", "notes µ.md"] {
        app.project.files.insert(name.into(), "// text\n".into());
    }
    let main = app.active.clone();
    app.wiring = false;
    app.panes.layout.left = false;
    let shown = open(&mut app, &ctx, false, "mdr");
    assert!(shown.contains("motor_driver.cpp") && !shown.contains("notes µ.md"), "{shown}");
    press(&mut app, &ctx, Key::Enter);
    assert!(app.palette.is_none() && app.active == "motor_driver.cpp");
    frame(&mut app, &ctx, vec![Event::Text("x".into())]);
    assert_eq!(app.project.text("motor_driver.cpp").unwrap(), "x// text\n", "the file has the keyboard");

    // Without letters, Enter goes to the other open tab. Back goes where the caret was.
    app.palette = Some(Palette::new(false));
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::Enter);
    assert_eq!(app.active, main);
    frame(&mut app, &ctx, vec![]);
    app.go_along(true);
    assert_eq!(app.active, "motor_driver.cpp");

    // The wiring is a file as well. Arrows go around.
    open(&mut app, &ctx, false, "circuit");
    press(&mut app, &ctx, Key::Enter);
    assert!(app.wiring);
    open(&mut app, &ctx, false, "motor");
    for name in [Key::ArrowUp, Key::ArrowUp, Key::Enter] {
        press(&mut app, &ctx, name);
    }
    assert!(!app.wiring && app.active.starts_with("motor"));

    let shown = open(&mut app, &ctx, false, "zzz");
    assert!(shown.contains("No such file"));
    press(&mut app, &ctx, Key::Enter);
    assert!(app.palette.is_some(), "nothing to open");
    press(&mut app, &ctx, Key::Escape);
    assert!(app.palette.is_none());
}

#[test]
fn every_menu_entry_is_a_command() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    frame(&mut app, &ctx, vec![]);
    let shown = open(&mut app, &ctx, true, "code and wir");
    assert!(shown.contains("Code and wiring") && shown.contains("View"), "{shown}");
    press(&mut app, &ctx, Key::Enter);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(app.palette.is_none() && app.view() == View::Both);

    // A > in the list of files asks for commands. What cannot run now is left out.
    app.wiring = false;
    let shown = open(&mut app, &ctx, false, ">step out");
    assert!(shown.contains("No such command"), "{shown}");
    press(&mut app, &ctx, Key::Escape);
    open(&mut app, &ctx, false, ">comment");
    let before = app.project.text(&app.active).unwrap().clone();
    press(&mut app, &ctx, Key::Enter);
    frame(&mut app, &ctx, vec![]);
    assert_ne!(*app.project.text(&app.active).unwrap(), before, "it runs in the code");

    // Commands that open something, and a press outside.
    open(&mut app, &ctx, true, "preferences");
    press(&mut app, &ctx, Key::Enter);
    assert!(matches!(app.dialog, Some(Dialog::Preferences(_))));
    app.dialog = None;
    open(&mut app, &ctx, true, "");
    click(&mut app, &ctx, pos2(30., 700.));
    assert!(app.palette.is_none());

    // The keys open both kinds.
    for (modifiers, hint) in
        [(Modifiers::COMMAND, "Go to a file"), (Modifiers::COMMAND | Modifiers::SHIFT, "Find a command")]
    {
        let events = vec![key(Key::P, modifiers)];
        let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| app.shortcuts(ctx));
        frame(&mut app, &ctx, vec![]);
        let shown = labels(frame(&mut app, &ctx, vec![]));
        assert!(shown.contains(hint), "{shown}");
        app.palette = None;
    }
}

#[test]
fn submenu_commands_are_visible_and_run_from_the_palette() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    let run = |app: &mut App, ctx: &Context, typed: &str, label: &str, place: &str| {
        let shown = open(app, ctx, true, typed);
        assert!(shown.contains(label) && shown.contains(place), "{typed}: {shown}");
        press(app, ctx, Key::Enter);
        frame(app, ctx, vec![]);
    };

    // Two levels down: File -> Examples -> Basics / ESP32 Analog.
    run(&mut app, &ctx, "Blink example", "Blink example", "File");
    assert!(app.project.files.contains_key("timing.h"), "Blink example runs");
    run(&mut app, &ctx, "ESP32 potentiometer divider", "ESP32 potentiometer divider", "File");
    assert_eq!(app.project.graph.as_ref().unwrap()["parts"]["RV1"], "Potentiometer");

    // One level down: View -> Panels and Edit -> Code.
    app.panes.layout.left = false;
    app.panes.section = 0;
    run(&mut app, &ctx, "Pin inspector", "Pin inspector", "View");
    assert!(app.panes.layout.left && app.panes.section == 1);

    app.wiring = false;
    let main = app.active.clone();
    app.project.files.insert(main.clone(), "void setup() {}\n".into());
    frame(&mut app, &ctx, vec![]);
    let before = app.project.text(&main).unwrap().clone();
    run(&mut app, &ctx, "Toggle comment", "Toggle comment", "Edit");
    let after = app.project.text(&main).unwrap().clone();
    assert_ne!(after, before, "Toggle comment runs in the editor");
    assert!(after.contains("//"), "{after}");
}

#[test]
fn clicking_nested_submenus_runs_the_command_and_closes_the_chain() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    let click_text = |app: &mut App, ctx: &Context, label: &str| {
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, _)| (text == label).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing {label}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
    };

    click_text(&mut app, &ctx, "File");
    click_text(&mut app, &ctx, "Examples");
    click_text(&mut app, &ctx, "Basics");
    click_text(&mut app, &ctx, "Blink example");
    assert!(app.project.files.contains_key("timing.h"));
    assert!(!Popup::is_any_open(&ctx), "the whole menu chain closes");

    app.new_project("Sketch");
    app.panes.layout.left = false;
    app.panes.section = 0;
    click_text(&mut app, &ctx, "View");
    click_text(&mut app, &ctx, "Panels");
    click_text(&mut app, &ctx, "Pin inspector");
    assert!(app.panes.layout.left && app.panes.section == 1);
    assert!(!Popup::is_any_open(&ctx), "the menu closes after a one-level submenu item");
}

#[test]
fn hover_switches_sibling_submenus_and_disabled_clicks_keep_the_menu_open() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    let text_pos = |app: &mut App, ctx: &Context, label: &str| {
        frame(app, ctx, vec![]);
        text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, _)| (text == label).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing {label}"))
    };
    let click_text = |app: &mut App, ctx: &Context, label: &str| {
        let pos = text_pos(app, ctx, label);
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
    };
    let hover_text = |app: &mut App, ctx: &Context, label: &str| {
        let pos = text_pos(app, ctx, label);
        frame(app, ctx, vec![Event::PointerMoved(pos)]);
        frame(app, ctx, vec![]);
        labels(frame(app, ctx, vec![]))
    };

    click_text(&mut app, &ctx, "File");
    click_text(&mut app, &ctx, "Examples");
    click_text(&mut app, &ctx, "Basics");
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Blink example"), "{shown}");
    let shown = hover_text(&mut app, &ctx, "Displays");
    assert!(shown.contains("LED matrix example"), "the hovered sibling opens: {shown}");
    assert!(!shown.contains("Blink example"), "the previous sibling closes: {shown}");

    // Click outside to close the chain, then open Project -> Debug.
    click(&mut app, &ctx, pos2(1300., 780.));
    frame(&mut app, &ctx, vec![]);
    assert!(!Popup::is_any_open(&ctx), "clicking outside closes the menu");
    click_text(&mut app, &ctx, "Project");
    click_text(&mut app, &ctx, "Debug");
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Step out"), "{shown}");
    click_text(&mut app, &ctx, "Step out");
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(
        Popup::is_any_open(&ctx) && shown.contains("Step out"),
        "a disabled click keeps the submenu open: {shown}"
    );
}

#[test]
fn library_examples_open_from_file_menu_without_cluttering_command_palette() {
    let (_fixture, mut app, ctx) = desktop();
    let files = std::collections::BTreeMap::from([
        ("library.properties".to_owned(), "name=Servo\nversion=1.2.2\n".to_owned()),
        ("src/Servo.h".to_owned(), "#pragma once\n".to_owned()),
        ("examples/Sweep/Sweep.ino".to_owned(), "void setup() {}\nvoid loop() {}\n".to_owned()),
        ("examples/Knob/Knob.ino".to_owned(), "void setup() {}\nvoid loop() {}\n".to_owned()),
    ]);
    let library = crate::libraries::imported("Servo", files, 0).unwrap().library;
    app.project.add_library(library).unwrap();
    frame(&mut app, &ctx, vec![]);

    // Library examples stay out of Ctrl+Shift+P (Ctrl+P already finds library files).
    let commands = open(&mut app, &ctx, true, "Sweep");
    assert!(commands.contains("No such command"), "{commands}");
    press(&mut app, &ctx, Key::Escape);

    let click_text = |app: &mut App, ctx: &Context, label: &str| {
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, _)| (text == label).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing {label}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
    };

    click_text(&mut app, &ctx, "File");
    click_text(&mut app, &ctx, "Examples");
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("From libraries") && shown.contains("Servo"), "{shown}");
    click_text(&mut app, &ctx, "Servo");
    click_text(&mut app, &ctx, "Sweep");
    assert!(!app.wiring);
    assert_eq!(app.active, crate::libraries::key("Servo", "examples/Sweep/Sweep.ino"));
    assert!(!Popup::is_any_open(&ctx));
}

fn reply(app: &mut App, files: &[(&str, &str)]) {
    let files: Vec<_> = files.iter().map(|(name, text)| json!({"name": name, "text": text})).collect();
    let mut reply = answer();
    reply["files"] = files.into();
    app.receive_agent(&reply.to_string()).unwrap();
}

#[test]
fn each_change_of_an_assistant_is_kept_or_undone_alone() {
    let (_fixture, mut app, ctx) = desktop();
    let main = app.active.clone();
    app.project.files.insert(main.clone(), "int a;\nint b;\nvoid setup() {}\nvoid loop() {}\nint z;\n".into());
    app.project.files.insert("more.h".into(), "// more\n".into());
    app.edited_here();
    frame(&mut app, &ctx, vec![]);
    reply(
        &mut app,
        &[(&main, "int a = 1;\nint b;\nvoid setup() {}\nvoid loop() {}\nint z = 2;\n"), ("more.h", "// less\n")],
    );
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("2 changes to review · 1 other file"), "{shown}");
    // Both versions of a line are there, with buttons for each place.
    for text in ["int a;", "int a = 1;", "Keep", "Undo", "Keep all", "Undo all", "Next"] {
        assert!(shown.contains(text), "{text}: {shown}");
    }

    // Typing elsewhere is not part of it.
    let at = app.project.text(&main).unwrap().find("void loop").unwrap();
    app.open_range(main.clone(), at..at);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("/".into())]);
    assert_eq!(app.under_review(), [(main.clone(), 2), ("more.h".to_owned(), 1)]);

    let button = |app: &mut App, name: &str, nth: usize| {
        let shown = frame(app, &ctx, vec![]);
        text_shapes(shown).filter(|(text, ..)| text == name).nth(nth).unwrap().1.center()
    };
    let keep = button(&mut app, "Keep", 0);
    click(&mut app, &ctx, keep);
    assert_eq!(app.under_review()[0].1, 1);
    let undo = button(&mut app, "Undo", 0);
    app.vouch();
    click(&mut app, &ctx, undo);
    let text = "int a = 1;\nint b;\nvoid setup() {}\n/void loop() {}\nint z;\n";
    assert_eq!(app.project.text(&main).unwrap(), text);

    // The next change is in another file. The bar leads there and undoes all that is left.
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Changes to review in 1 other file") && shown.contains("Undo all"), "{shown}");
    let next = button(&mut app, "Next", 0);
    click(&mut app, &ctx, next);
    assert_eq!(app.active, "more.h");
    let all = button(&mut app, "Undo all", 0);
    click(&mut app, &ctx, all);
    assert_eq!(app.project.text("more.h").unwrap(), "// more\n");
    assert!(app.under_review().is_empty());
    assert!(!labels(frame(&mut app, &ctx, vec![])).contains("to review"));
}

#[test]
fn undoing_a_whole_reply_ends_its_review() {
    let (_fixture, mut app, ctx) = desktop();
    let main = app.active.clone();
    let old = app.project.clone();
    reply(&mut app, &[(&main, "// other\n")]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.under_review().len(), 1);
    app.install(old).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert!(app.under_review().is_empty());
    // Keeping everything changes no text, so the reply can still be undone.
    reply(&mut app, &[(&main, "// other\n")]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.editor.decide(&main, true).is_none());
    assert!(app.under_review().is_empty() && app.undo_review.as_ref().unwrap().1 == app.project);
}
