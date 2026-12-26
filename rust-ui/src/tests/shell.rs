use super::*;

#[test]
fn headless_layout_all_views() {
    let (_fixture, mut app, ctx) = desktop();
    let examples = ["Sketch", "Circuit", "Blink", "RGB", "Analog", "Light", "Matrix", "OLED", "LCD"];
    for name in examples
        .into_iter()
        .chain(crate::project::GPIO_EXAMPLES.iter().map(|&(kind, _)| kind))
        .chain(crate::project::ESP_ANALOG_EXAMPLES.iter().map(|&(kind, _)| kind))
    {
        app.replace(Project::new(name), false).unwrap();
        for size in [vec2(1024., 640.), vec2(1366., 850.)] {
            let input =
                RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
            let output = ctx.run(input, |ctx| app.layout(ctx));
            assert!(output.shapes.len() > 40);
            assert!(!app.monitor.busy());
        }
    }
}

#[test]
fn editor_tabs_switch_close_and_create_files() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.wiring = false;
    let original = app.active.clone();
    app.project.files.insert("extra.h".into(), String::new());
    app.panes.tabs = vec![original.clone(), "extra.h".into()];
    frame(&mut app, &ctx, vec![]);
    let center = |id| ctx.read_response(id).unwrap().rect.center();
    let extra = Id::new(("file-tab", "extra.h"));
    click(&mut app, &ctx, center(extra));
    assert_eq!(app.active, "extra.h");
    click(&mut app, &ctx, center(extra.with("close")));
    assert_eq!(app.active, original);
    assert!(app.project.files.contains_key("extra.h"));
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, center(Id::new("new-file-tab")));
    assert!(matches!(app.dialog, Some(Dialog::FileName { original: None, .. })));
}

#[test]
fn new_file_focus_validation_and_keyboard_actions() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.notice = "Unrelated setup notice".into();
    app.dialog = Some(Dialog::new_file());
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
    assert!(dialog_labels(&mut app, &ctx).contains("Expected .h"));
    assert!(!app.project.files.contains_key("motor"));
    frame(&mut app, &ctx, vec![Event::Text(".h".into())]);
    assert!(!dialog_labels(&mut app, &ctx).contains("Expected .h"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.active, "motor.h");
    assert!(app.project.files.contains_key("motor.h"));
    app.dialog = Some(Dialog::new_file());
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("motor.h".into())]);
    dialog_click(&mut app, &ctx, "Create");
    assert!(dialog_labels(&mut app, &ctx).contains("File exists"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
}

#[test]
fn code_search_is_an_icon_until_it_is_used() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.wiring = false;
    let (icon, field) = (Id::new("find-in-sketch"), Id::new("editor-find"));
    let place = |id| ctx.read_response(id).map(|res| res.rect);
    let focused = || ctx.memory(|m| m.has_focus(field));
    let settle = |app: &mut App| (0..2).for_each(|_| drop(frame(app, &ctx, vec![])));
    settle(&mut app);
    assert!(place(field).is_none());
    let rest = place(icon).unwrap();
    assert!(rest.width() <= 30.);
    // It opens to the left at once, and takes the keyboard.
    click(&mut app, &ctx, rest.center());
    frame(&mut app, &ctx, vec![]);
    let wide = place(field).unwrap();
    assert!(focused() && wide.width() > 180. && wide.right() <= rest.right());
    frame(&mut app, &ctx, vec![Event::Text("no".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("no"));
    assert_eq!(place(field), Some(wide));
    // Leaving puts the icon back where it was.
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    settle(&mut app);
    assert_eq!((place(field), place(icon)), (None, Some(rest)));
    // "Go to line" uses the same place, and the search is back after it.
    frame(&mut app, &ctx, vec![key(Key::G, Modifiers::CTRL)]);
    settle(&mut app);
    assert!(focused() && dialog_labels(&mut app, &ctx).contains("Go to line…"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    settle(&mut app);
    frame(&mut app, &ctx, vec![key(Key::F, Modifiers::CTRL)]);
    settle(&mut app);
    assert!(focused() && !dialog_labels(&mut app, &ctx).contains("Go to line…"));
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
    press(&mut app, Key::F, Modifiers::CTRL);
    assert!(dialog_labels(&mut app, &ctx).contains("Searches the whole sketch"));
    // Typing shows the first match and keeps the keyboard.
    frame(&mut app, &ctx, vec![Event::Text("needle".into())]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(place(&app), (main.clone(), 1));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("1 of 4") && labels.contains("int needles;"), "{labels}");
    // Enter goes through the files. A file that was only passed leaves no tab.
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(place(&app), (main.clone(), 2));
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(place(&app), ("extra.h".into(), 2));
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.panes.tabs, [main.clone(), "other.h".into()]);
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!((place(&app), has(field)), ((main.clone(), 1), true), "it starts over");
    assert_eq!(app.panes.tabs, std::slice::from_ref(&main));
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
    press(&mut app, Key::F, Modifiers::CTRL);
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
    press(&mut app, Key::F, Modifiers::CTRL);
    frame(&mut app, &ctx, vec![Event::Text("missing".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("Nothing found"));
    press(&mut app, Key::Escape, Modifiers::NONE);
    press(&mut app, Key::F3, Modifiers::NONE);
    assert!(app.notice.contains("No match"));
    // The wiring has no code search.
    press(&mut app, Key::F, Modifiers::CTRL);
    app.wiring = true;
    frame(&mut app, &ctx, vec![]);
    assert!(!app.editor.search.takes_escape());
}

#[test]
fn sidebar_icons_toggle_and_keep_their_positions_in_source_view() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    sidebar_click(&mut app, &ctx, "Files");
    assert!(dialog_labels(&mut app, &ctx).contains("+ New file"));
    let width = app.panes.layout.left_width;
    let files = || ctx.read_response(Id::new(("sidebar", "Files"))).unwrap().rect;
    let position = files();
    sidebar_click(&mut app, &ctx, "Files");
    let closed = dialog_labels(&mut app, &ctx);
    assert!(!app.panes.layout.left && !closed.contains("+ New file") && !closed.contains("Side panel"));
    assert_eq!(files(), position);
    sidebar_click(&mut app, &ctx, "Files");
    assert!(dialog_labels(&mut app, &ctx).contains("+ New file"));
    assert_eq!(app.panes.layout.left_width, width);
    sidebar_click(&mut app, &ctx, "Parts");
    assert!(dialog_labels(&mut app, &ctx).lines().any(|s| s == "Parts"));
    // In the code, the same panel stays open and says where parts can be used.
    app.wiring = false;
    assert!(dialog_labels(&mut app, &ctx).contains("Switch to Wiring to add parts."));
    assert_eq!(files(), position);
    sidebar_click(&mut app, &ctx, "Parts");
    assert!(!app.panes.layout.left);
    sidebar_click(&mut app, &ctx, "Parts");
    app.project.graph = None;
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Only for the circuit") && text.contains("Add wiring to sketch"), "{text}");
    sidebar_click(&mut app, &ctx, "Pin inspector");
    assert!(dialog_labels(&mut app, &ctx).contains("Pin inspector"));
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
}

#[test]
fn desktop_controls_change_views_and_require_approval() {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(90., 158.));
    assert_eq!(app.active, "AGENTS.md");
    click(&mut app, &ctx, pos2(90., 128.));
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
fn panel_dividers_fade_on_hover_and_leave() {
    let (_fixture, mut app, ctx) = desktop();
    frame(&mut app, &ctx, vec![]);
    for name in ["side", "chat", "output"] {
        let at = ctx.read_response(Id::new(name).with("__resize")).unwrap().rect.center();
        let color = |output: FullOutput| {
            output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    Shape::Rect(r) if r.rect.distance_to_pos(at) < 1. && r.rect.size().min_elem() == 2. => {
                        Some(r.fill.r())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let first = color(frame(&mut app, &ctx, vec![Event::PointerMoved(at)]));
        for _ in 0..10 {
            frame(&mut app, &ctx, vec![]);
        }
        let bright = color(frame(&mut app, &ctx, vec![]));
        let leaving = color(frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(600., 200.))]));
        for _ in 0..10 {
            frame(&mut app, &ctx, vec![]);
        }
        let idle = color(frame(&mut app, &ctx, vec![]));
        assert!(
            bright < theme::MUTED.r() && idle < first && first < bright && idle < leaving && leaving < bright,
            "{name}: {idle} {first} {bright} {leaving}"
        );
    }
}

#[test]
fn dev_menu_is_in_the_top_bar_only_in_dev_mode() {
    let (_fixture, mut app, ctx) = desktop();
    let top_bar = |app: &mut App, ctx: &Context| {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 822.))),
                ..Default::default()
            },
            |ctx| app.layout(ctx),
        );
        text_shapes(out).collect::<Vec<_>>()
    };
    assert!(!top_bar(&mut app, &ctx).iter().any(|(text, ..)| text == "Dev"));
    app.dev = true;
    let labels = top_bar(&mut app, &ctx);
    let menu = |name: &str| labels.iter().find(|(text, ..)| text == name).map(|(_, rect, clip)| (*rect, *clip));
    for name in ["Build", "Run", "F5"] {
        let (rect, clip) = menu(name).unwrap();
        assert!(clip.contains_rect(rect), "{name} clipped at minimum width");
    }
    // Run and Upload share the primary slot; the destination picks which one shows.
    assert!(menu("Sim").is_some() && menu("Upload").is_none());
    app.on_board = true;
    let board = top_bar(&mut app, &ctx);
    for name in ["Upload", "Build", "Port"] {
        let (_, rect, clip) = board.iter().find(|(text, ..)| text == name).unwrap();
        assert!(clip.contains_rect(*rect), "{name} clipped at minimum width");
    }
    assert!(!board.iter().any(|(text, ..)| text == "Run"));
    app.on_board = false;
    let (dev, clip) = menu("Dev").unwrap();
    let (help, _) = menu("Help").unwrap();
    assert!(
        clip.contains_rect(dev) && clip.contains_rect(help),
        "Dev {dev:?}, Help {help:?}, clip {clip:?}, all {labels:?}"
    );
    assert!(help.left() < dev.left());
    app.request_restart();
    assert!(app.restart);
}

#[test]
fn about_shows_the_owner_and_the_license() {
    let (_fixture, mut app, ctx) = desktop();
    for ai_disabled in [false, true] {
        app.ai_disabled = ai_disabled;
        dialog_click(&mut app, &ctx, "Help");
        dialog_click(&mut app, &ctx, "About SiFlux");
        let text = dialog_labels(&mut app, &ctx);
        for expected in
            ["Copyright (C) 2026 Shtaruolis Oleksandr", "GNU GPL, version 3 or later", "without any warranty"]
        {
            assert!(text.contains(expected), "{expected} missing from {text}");
        }
        assert_eq!(text.contains("selected assistant"), !ai_disabled);
        dialog_click(&mut app, &ctx, "OK");
        assert!(app.dialog.is_none());
    }
}

fn check_preview(title: &str, expected: &[&str]) {
    let scenario = *preview::SCENARIOS.iter().find(|s| s.title == title).unwrap();
    let (_fixture, mut app, ctx) = desktop();
    let before = app.project.clone();
    app.open_preview(scenario);
    assert!(matches!(app.dialog, Some(Dialog::Preview(_))));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains(&format!("Dev preview · {title}")));
    for text in expected {
        assert!(labels.contains(text), "{text} missing from {labels}");
    }
    assert_eq!(app.project, before);
    assert!(app.draft_due.is_none() && !app.monitor.busy() && !app.agent.busy());
}

#[test]
fn dev_preview_circuit_diff_is_read_only() {
    check_preview(
        "Circuit diff",
        &[
            "Sample data · nothing is applied, saved, built or sent",
            "330 Ω → 470 Ω",
            "−  r2.2 ↔ uno.D12",
            "+  r2.2 ↔ uno.D11",
            "2 added",
            "1 removed",
            "Preview · sample changes",
        ],
    );
}

#[test]
fn dev_previews_cover_output_chat_and_source() {
    check_preview(
        "Build failure",
        &["Failed · sample diagnostics", "error", "'D12' was not declared in this scope"],
    );
    check_preview("D13 trace", &["D13 trace", "D13  ·", "Measured interval"]);
    check_preview(
        "Chat reply",
        &["Codex conversation", "Make a D3 button", "Codex", "Applied to editor · unsaved"],
    );
    check_preview(
        "Source diff",
        &["Proposed sketch change", "-   delay(500);", "+   if (millis() - last >= HALF_PERIOD_MS) {"],
    );
}

#[test]
fn dev_preview_serial_burst_streams_quickly() {
    check_preview("Serial burst", &["Serial monitor", "115200", "bytes ·"]);
}

#[test]
fn dev_preview_serial_plot_names_its_curves() {
    check_preview("Serial plot", &["Plotter", "Stopped", "10 s", "Lanes", "temp", "target", "outside", "1:14"]);
}

#[test]
fn dev_preview_logic_analyzer_names_its_signals() {
    check_preview(
        "Logic analyzer",
        &["Logic analyzer", "Whole run", "led1", "led4", "sw1", "No changes", "D9 HIGH", "10 s", "1:20"],
    );
}

#[test]
fn restart_target_is_an_existing_executable() {
    let path = app::launch_path().unwrap();
    assert!(path.is_absolute() && path.is_file());
}

#[test]
fn a_light_system_theme_does_not_fade_the_text() {
    let (_fixture, mut app, ctx) = desktop();
    for system_theme in [Some(Theme::Light), Some(Theme::Dark), None] {
        let input = RawInput { system_theme, ..Default::default() };
        let _ = ctx.run(input, |ctx| app.layout(ctx));
        let visuals = &ctx.style().visuals;
        assert!(visuals.dark_mode && visuals.panel_fill == theme::PANEL, "{system_theme:?}");
        assert_eq!(visuals.text_color(), theme::INK, "{system_theme:?}");
    }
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
fn code_and_wiring_stand_side_by_side() {
    use crate::shell::view_switch::View;
    let (_fixture, mut app, ctx) = desktop();
    app.panes.layout.right = false;
    ctx.style_mut(|style| style.animation_time = 0.);
    let slot = |name| ctx.read_response(Id::new(("view", name))).map(|res| res.rect);
    app.new_project("RGB");
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    click(&mut app, &ctx, slot("Code and wiring").unwrap().center());
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(app.view() == View::Both && app.code_shown() && app.wiring_shown());
    let pin = app.canvas.test_pins["uno.GND"];
    let code = ctx.read_response(Id::new(("source", app.editor.session, app.active.as_str()))).unwrap().rect;
    let divider = ctx.read_response(Id::new("wiring-side").with("__resize")).unwrap().rect.center().x;
    assert!(code.left() < divider && divider < pin.x, "{code} {divider} {pin}");
    assert!((app.panes.layout.wiring_width.unwrap() - app.panes.middle / 2.).abs() < 1., "half each at first");

    // The side that is pressed gets the keys.
    let inside = pos2(code.left() + 40., code.top() + 60.);
    click(&mut app, &ctx, inside);
    assert!(!app.wiring && ctx.wants_keyboard_input());
    let text = app.project.text(&app.active).unwrap().clone();
    frame(&mut app, &ctx, vec![Event::Text("x".into())]);
    assert_eq!(app.project.text(&app.active).unwrap().len(), text.len() + 1);
    let empty = pos2(divider + 30., code.top() + 90.);
    click(&mut app, &ctx, empty);
    assert!(app.wiring && !ctx.wants_keyboard_input());
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::CTRL)]);
    assert_eq!(app.project.text(&app.active).unwrap().len(), text.len() + 1, "the wiring got the key");

    // Opening code keeps both. A file, an error or a breakpoint does not hide the wiring.
    app.open_line(app.active.clone(), 2);
    frame(&mut app, &ctx, vec![]);
    assert!(app.view() == View::Both && !app.wiring);

    // A narrow window keeps the side in use, and both come back with the room.
    let narrow = |app: &mut App, width: f32| {
        for _ in 0..3 {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 760.)));
            let _ = ctx.run(RawInput { screen_rect, ..Default::default() }, |ctx| app.layout(ctx));
        }
    };
    app.panes.layout.left = true;
    narrow(&mut app, 640.);
    assert_eq!(app.view(), View::Code);
    // The side panel makes room when both are asked for, and comes back after them.
    app.open_view(View::Both);
    narrow(&mut app, 640.);
    assert!(app.view() == View::Both && !app.panes.layout.left);
    app.open_view(View::Code);
    assert!(app.panes.layout.left);
    narrow(&mut app, 560.);
    app.panes.layout.left = false;
    narrow(&mut app, 560.);
    app.open_view(View::Both);
    assert!(app.view() == View::Code && app.notice.contains("wider"), "{}", app.notice);
    narrow(&mut app, 1240.);
    assert_eq!(app.view(), View::Both);
    let saved = serde_json::to_value(&app.panes.layout).unwrap();
    assert!(saved["both"] == true && saved["wiring_width"].is_number());

    app.open_view(View::Wiring);
    assert_eq!(app.view(), View::Wiring);
    app.open_view(View::Both);
    app.open_view(View::Code);
    assert_eq!(app.view(), View::Code);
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
