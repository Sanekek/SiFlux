use super::*;

#[test]
fn new_file_focus_validation_and_keyboard_actions() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.notice = "Unrelated setup notice".into();
    // The plus beside the title of the files.
    frame(&mut app, &ctx, vec![]);
    let plus = ctx.read_response(Id::new("new-file")).unwrap().rect;
    assert!(plus.bottom() < 82. && plus.left() > 300., "{plus}");
    click(&mut app, &ctx, plus.center());
    let title = dialog_labels(&mut app, &ctx);
    assert!(title.contains("New file") && !title.contains(".cpp or AGENTS.md"));
    let output = frame(&mut app, &ctx, vec![]);
    for label in ["Cancel", "Create"] {
        let center = text_shapes(output.clone()).find(|(s, ..)| s == label).unwrap().1.center();
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Rect(r) if r.rect.contains(center) && r.rect.width() < 100. && r.stroke == theme::BUTTON_BORDER
        )), "Missing button outline for {label}");
    }
    assert!(title.matches("Unrelated setup notice").count() <= 1, "{title}");
    frame(&mut app, &ctx, vec![Event::Text("motor".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(dialog_labels(&mut app, &ctx).contains("Add an ending, like .h or .cpp"));
    assert!(!app.project.files.contains_key("motor"));
    frame(&mut app, &ctx, vec![Event::Text(".h".into())]);
    assert!(!dialog_labels(&mut app, &ctx).contains("Add an ending"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.active, "motor.h");
    assert!(app.project.files.contains_key("motor.h"));
    app.dialog = Some(Dialog::new_file());
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("motor.h".into())]);
    dialog_click(&mut app, &ctx, "Create");
    assert!(dialog_labels(&mut app, &ctx).contains("motor.h already exists. Choose another name."));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
}

#[test]
fn code_search_walks_the_whole_sketch() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.wiring = false;
    let main = app.active.clone();
    app.project.files =
        [(main.clone(), "first\nneedle\nNeedle".into()), ("extra.h".into(), "a\nb\nint needles;".into())].into();
    app.project.files.insert("other.h".into(), "needle".into());
    app.panes.tabs = vec![main.clone()];
    let code = |app: &App| Id::new(("source", app.editor.session, &app.active));
    let has = |id| ctx.memory(|m| m.has_focus(id));
    let field = Id::new("editor-find");
    let press = |app: &mut App, name, modifiers| {
        frame(app, &ctx, vec![key(name, modifiers)]);
        frame(app, &ctx, vec![]);
        frame(app, &ctx, vec![]);
    };
    let place = |app: &App| (app.active.clone(), app.editor.line);
    frame(&mut app, &ctx, vec![]);
    press(&mut app, Key::F, Modifiers::COMMAND);
    assert!(dialog_labels(&mut app, &ctx).contains("Searches the whole sketch"));
    // Typing shows the first match and keeps the keyboard.
    frame(&mut app, &ctx, vec![Event::Text("needle".into())]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(place(&app), (main.clone(), 1));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("1 of 4") && labels.contains("int needles;"), "{labels}");
    // Enter goes through the files. Files that were only passed share a tab.
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(place(&app), (main.clone(), 2));
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(place(&app), ("extra.h".into(), 2));
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.panes.tabs, [main.clone(), "other.h".into()]);
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!((place(&app), has(field)), ((main.clone(), 1), true), "it starts over");
    assert_eq!(app.panes.tabs, [main.clone(), "other.h".into()]);
    press(&mut app, Key::Enter, Modifiers::SHIFT);
    assert_eq!(app.active, "other.h");
    // Escape puts the cursor on the match and does not end a run. F3 goes on from there.
    assert!(app.editor.search.takes_escape());
    press(&mut app, Key::Escape, Modifiers::NONE);
    assert!(has(code(&app)) && !app.editor.search.takes_escape());
    assert!(!dialog_labels(&mut app, &ctx).contains("4 of 4"));
    press(&mut app, Key::F3, Modifiers::NONE);
    assert_eq!((place(&app), has(code(&app))), ((main.clone(), 1), true));
    press(&mut app, Key::F3, Modifiers::NONE);
    assert_eq!(place(&app), (main.clone(), 2));
    press(&mut app, Key::F3, Modifiers::SHIFT);
    assert_eq!(place(&app), (main.clone(), 1));
    assert_eq!(app.project.files[&main], "first\nneedle\nNeedle", "no key reached the code");
    // Ctrl+F takes the selected text, here the match itself. Options narrow the list.
    press(&mut app, Key::F3, Modifiers::NONE);
    press(&mut app, Key::F, Modifiers::COMMAND);
    assert!(dialog_labels(&mut app, &ctx).contains("2 of 4"));
    dialog_click(&mut app, &ctx, "Word");
    frame(&mut app, &ctx, vec![]);
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("of 3") && !labels.contains("int needles;") && has(field), "{labels}");
    dialog_click(&mut app, &ctx, "Aa");
    frame(&mut app, &ctx, vec![]);
    assert!(dialog_labels(&mut app, &ctx).contains("of 1"), "only Needle was selected");
    dialog_click(&mut app, &ctx, "Aa");
    dialog_click(&mut app, &ctx, "Word");
    frame(&mut app, &ctx, vec![]);
    // A click on a match opens it and leaves the search.
    dialog_click(&mut app, &ctx, "int needles;");
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!((place(&app), has(code(&app))), (("extra.h".into(), 2), true));
    assert!(app.panes.tabs.contains(&app.active) && !app.editor.search.takes_escape());
    // Nothing found says so, also after the field is closed.
    press(&mut app, Key::F, Modifiers::COMMAND);
    frame(&mut app, &ctx, vec![Event::Text("missing".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("Nothing found"));
    press(&mut app, Key::Escape, Modifiers::NONE);
    press(&mut app, Key::F3, Modifiers::NONE);
    assert!(app.notice.contains("No match"));
    // The wiring has no code search.
    press(&mut app, Key::F, Modifiers::COMMAND);
    app.wiring = true;
    frame(&mut app, &ctx, vec![]);
    assert!(!app.editor.search.takes_escape());
}

#[test]
fn the_side_panel_changes_only_when_asked() {
    use crate::shell::view_switch::View;
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    frame(&mut app, &ctx, vec![]);
    app.canvas.settle_routes();
    for section in [2, crate::shell::LIBRARIES] {
        (app.panes.layout.left, app.panes.section) = (true, section);
        frame(&mut app, &ctx, vec![]);
        let pins = &app.canvas.test_pins;
        let part = pins["r1.1"].lerp(pins["r1.2"], 0.5);
        click(&mut app, &ctx, part);
        frame(&mut app, &ctx, vec![]);
        assert!(app.canvas.enabled(crate::canvas::Command::Copy), "the part is selected");
        for view in [View::Code, View::Both, View::Wiring] {
            app.open_view(view);
            frame(&mut app, &ctx, vec![]);
            assert_eq!((app.panes.layout.left, app.panes.section), (true, section));
        }
        app.cycle(false);
        assert_eq!(app.panes.section, section);
        app.open_view(View::Wiring);
    }
    // The parts open beside the code too, and say where they can be used.
    sidebar_click(&mut app, &ctx, "Parts");
    app.open_view(View::Code);
    assert!(dialog_labels(&mut app, &ctx).contains("Switch to Wiring to add parts."));
    app.project.graph = None;
    assert!(dialog_labels(&mut app, &ctx).contains("Add wiring to sketch"));
}

#[test]
fn desktop_controls_change_views_and_require_approval() {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    app.replace(Project::new("Sketch"), false).unwrap();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(90., 148.));
    assert_eq!(app.active, "AGENTS.md");
    click(&mut app, &ctx, pos2(90., 122.));
    assert_eq!(app.active, "Untitled.ino");
    click(&mut app, &ctx, pos2(520., 108.));
    frame(&mut app, &ctx, vec![Event::Text("/* test */".into())]);
    assert!(app.project.files[&app.active].contains("/* test */"));
    let due = app.draft_due.unwrap();
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.draft_due, Some(due));
    app.draft_due = Some(Instant::now());
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.book.draft().unwrap().as_ref(), Some(&app.project));
    click(&mut app, &ctx, pos2(530., 613.));
    assert_eq!(app.monitor.tab, 2);
    click(&mut app, &ctx, pos2(1270., 22.));
    assert!(matches!(app.dialog, Some(Dialog::Build(..))));
    assert!(!app.monitor.busy());
}

#[test]
fn rejected_text_does_not_change_the_file_or_schedule_recovery() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(520., 108.));
    frame(&mut app, &ctx, vec![Event::Paste("bad\0text".into())]);
    assert!(app.editor.notice.contains("NUL"));
    assert!(!app.dirty() && app.draft_due.is_none());
}

#[test]
fn code_and_wiring_switch_from_the_top_row_and_the_keyboard() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|style| style.animation_time = 0.);
    // The system also sends the digit as text. It must not end up in the code.
    let press = |app: &mut App, digit, text: &str, modifiers| {
        let events = vec![key(digit, modifiers), Event::Text(text.into())];
        let mut left = 0;
        let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
            app.shortcuts(ctx);
            left = ctx.input(|i| i.events.len());
        });
        left
    };
    let modifier = crate::shell::view_switch::MODIFIER;
    let slot = |name| ctx.read_response(Id::new(("view", name))).map(|res| res.rect);
    // Without wiring there is nothing to switch, and the keys say how to get some.
    frame(&mut app, &ctx, vec![]);
    press(&mut app, Key::Num2, "2", modifier);
    assert!(slot("Code").is_none() && !app.wiring && app.notice.contains("Add wiring to sketch"));
    app.new_project("RGB");
    frame(&mut app, &ctx, vec![]);
    let (code, wiring) = (slot("Code").unwrap(), slot("Wiring").unwrap());
    assert!(app.wiring && code.right() <= wiring.left() && code.top() < 60.);
    click(&mut app, &ctx, code.center());
    assert!(!app.wiring && app.panes.section == 0, "the side panel stays");
    let shown = frame(&mut app, &ctx, vec![]);
    let tab = text_shapes(shown).filter(|(text, ..)| *text == app.active).map(|(_, rect, _)| rect.left());
    assert!(tab.fold(f32::MIN, f32::max) > wiring.right(), "file tabs start after the switch");
    assert_eq!((slot("Code"), slot("Wiring")), (Some(code), Some(wiring)), "it stays under the pointer");
    click(&mut app, &ctx, code.center());
    assert!(!app.wiring, "the shown view stays");
    assert_eq!(press(&mut app, Key::Num2, "2", modifier), 0);
    assert!(app.wiring && app.panes.section == 0);
    assert_eq!(press(&mut app, Key::Num1, "1", modifier), 0);
    assert!(!app.wiring);
    app.panes.section = 3;
    press(&mut app, Key::Num1, "1", modifier);
    assert_eq!(app.panes.section, 3, "asking for the shown view changes nothing");
    for other in [Modifiers::NONE, Modifiers::ALT | Modifiers::CTRL, modifier | Modifiers::SHIFT] {
        assert_eq!(press(&mut app, Key::Num2, "2", other), 2, "{other:?} still types");
        assert!(!app.wiring);
    }
    // It is still there when every tab is closed.
    app.close_tab();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, slot("Wiring").unwrap().center());
    assert!(app.wiring);
}

#[test]
fn a_pin_lights_up_in_code_and_wiring() {
    use crate::shell::view_switch::View;
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|style| style.animation_time = 0.);
    app.panes.layout.right = false;
    app.new_project("RGB");
    let main = app.active.clone();
    let code = "const int LED = 13;\nvoid setup() {\n  pinMode(LED, OUTPUT);\n  pinMode(12, OUTPUT);\n}\n";
    app.project.files.insert(main.clone(), code.into());
    app.edited_here();
    frame(&mut app, &ctx, vec![]);
    app.open_view(View::Both);
    app.wiring = false;
    let settle = |app: &mut App| {
        app.canvas.settle_routes();
        for _ in 0..4 {
            frame(app, &ctx, vec![]);
        }
    };
    settle(&mut app);
    let lit = |app: &mut App| {
        let ranges = app.lit_pins(&main);
        ranges.into_iter().map(|range| app.project.text(&main).unwrap()[range].to_owned()).collect::<Vec<_>>()
    };
    let go = |app: &mut App, text: &str| {
        let at = app.project.text(&main).unwrap().find(text).unwrap();
        app.open_range(main.clone(), at..at);
        settle(app);
    };

    // From the code: the signal goes through the resistor to the lamp, not on to ground.
    go(&mut app, "LED, OUTPUT");
    assert_eq!(app.canvas.called, ["D13"]);
    assert_eq!(app.canvas.lit_parts(), ["r1", "red"]);
    assert_eq!(lit(&mut app), ["LED", "13", "LED"]);
    go(&mut app, "12, OUTPUT");
    assert_eq!(app.canvas.lit_parts(), ["green", "r2"]);
    assert_eq!(lit(&mut app), ["12"]);
    go(&mut app, "OUTPUT);\n  pin");
    assert!(app.canvas.called.is_empty() && app.canvas.lit_parts().is_empty() && lit(&mut app).is_empty());

    // From the wiring: a part, a pin of the board and a supply.
    let over = |app: &mut App, pin: &str| {
        let at = app.canvas.test_pins[pin];
        frame(app, &ctx, vec![Event::PointerMoved(at)]);
        settle(app);
    };
    over(&mut app, "red.A");
    assert_eq!(lit(&mut app), ["LED", "13", "LED"]);
    over(&mut app, "uno.D12");
    assert_eq!(lit(&mut app), ["12"]);
    over(&mut app, "uno.GND");
    assert!(lit(&mut app).is_empty());

    // The same with a mistake in the code, another board pin and only one view.
    frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(2., 2.))]);
    app.project.files.insert(main.clone(), code.replace("13;", "8;").replace("setup() {", "setup( {"));
    app.edited_here();
    go(&mut app, "LED, OUTPUT");
    assert_eq!(app.canvas.called, ["D8"]);
    app.open_view(View::Code);
    settle(&mut app);
    assert!(app.canvas.called.is_empty() && lit(&mut app).is_empty());

    // A D1 mini has its printed names in sketches as well.
    let mut project = app.project.clone();
    project.board = Some(named("d1-mini"));
    project.graph = Some(json!({"version":2,"parts":{"uno":"ESP d1-mini","b":"Pushbutton"},
        "layout":{"uno":[60,40],"b":[420,60]},"wires":[["b.A","uno.GPIO5"],["b.B","uno.GND"]]}));
    project.files.insert(main.clone(), "void setup() {\n  pinMode(D1, INPUT_PULLUP);\n}\n".into());
    app.replace(project, false).unwrap();
    app.open_view(View::Both);
    go(&mut app, "D1, INPUT");
    assert_eq!(app.canvas.called, ["GPIO5"]);
    assert_eq!(app.canvas.lit_parts(), ["b"]);
    assert_eq!(lit(&mut app), ["D1"]);
}

#[test]
fn the_status_bar_describes_what_is_shown() {
    use crate::shell::view_switch::View;
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Circuit");
    let graph = app.project.graph.as_ref().unwrap();
    let size = (graph["parts"].as_object().unwrap().len() - 1, graph["wires"].as_array().unwrap().len());
    let circuit = format!("{} parts   ·   {} wires", size.0, size.1);
    for (view, wiring, code) in [(View::Code, false, true), (View::Wiring, true, false), (View::Both, true, true)]
    {
        app.open_view(view);
        frame(&mut app, &ctx, vec![]);
        let labels = dialog_labels(&mut app, &ctx);
        assert_eq!((labels.contains(&circuit), labels.contains("Ln 1, Col 1")), (wiring, code), "{labels}");
    }
}

#[test]
fn empty_editor_says_how_to_open_a_file() {
    let (fixture, mut app, ctx) = desktop();
    let go = crate::shortcuts::Shortcut::GoToFile.standard().to_string();
    app.close_tab();
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains(&format!("Click a file on the left\nor press\n{go}")), "{shown}");
    dialog_click(&mut app, &ctx, "Click a file on the left");
    assert!(app.palette.take().is_some());

    // The files are not on the left if their panel is closed, shows something else or is folded.
    let closed = |app: &mut App| {
        let shown = dialog_labels(app, &ctx);
        assert!(
            shown.contains(&format!("Press\n{go}\nto open a file")) && !shown.contains("on the left"),
            "{shown}"
        );
    };
    app.panes.layout.left = false;
    closed(&mut app);
    app.panes.files();
    app.panes.section = crate::shell::LIBRARIES;
    closed(&mut app);
    app.panes.files();
    app.panes.layout.collapsed = true;
    closed(&mut app);

    // The user can choose other keys, or none.
    for (keys, expected) in [("Ctrl+J", "Press\nCtrl+J\nto open a file"), ("", "Click here to open a file")] {
        fs::write(fixture.root().join("shortcuts.txt"), format!("Go to a file = {keys}")).unwrap();
        let shown = dialogs::whole_frame(&mut app, &ctx, vec![Event::WindowFocused(true)]);
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
}
