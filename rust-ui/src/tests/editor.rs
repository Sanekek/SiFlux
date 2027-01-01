use super::*;

const PLAIN: Modifiers = Modifiers::NONE;

/// A sketch with this code. `|` marks the caret, `‹` and `›` a selection.
fn code(marked: &str) -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    let from = marked.find(['|', '‹']).unwrap();
    let to = marked.find('›').map_or(from, |at| at - '‹'.len_utf8());
    app.project.files.insert(app.active.clone(), marked.replace(['|', '‹', '›'], ""));
    frame(&mut app, &ctx, vec![]);
    app.editor.select(from..to, true);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    (fixture, app, ctx)
}

fn text(app: &App) -> &str {
    &app.project.files[&app.active]
}

/// The code with its carets and selections.
fn marked(app: &App) -> String {
    let mut text = text(app).to_owned();
    for caret in app.editor.page_of(&app.active).unwrap().carets.all().iter().rev() {
        let range = caret.range();
        if range.is_empty() {
            text.insert(range.start, '|');
        } else {
            text.insert(range.end, '›');
            text.insert(range.start, '‹');
        }
    }
    text
}

fn press(app: &mut App, ctx: &Context, name: Key, modifiers: Modifiers) {
    frame(app, ctx, vec![key(name, modifiers)]);
}

/// Every letter comes in its own frame, as it does from a keyboard.
fn typing(app: &mut App, ctx: &Context, text: &str) {
    for c in text.chars() {
        let event = match c {
            '\n' => key(Key::Enter, PLAIN),
            '\t' => key(Key::Tab, PLAIN),
            c => Event::Text(c.into()),
        };
        frame(app, ctx, vec![event]);
    }
}

/// Where a character of the code is on screen.
fn place(app: &mut App, ctx: &Context, line: usize, column: usize) -> Pos2 {
    frame(app, ctx, vec![]);
    let origin = ctx.read_response(Id::new(("source", app.editor.session, app.active.as_str()))).unwrap().rect.min;
    let font = FontId::monospace(app.editor.font_size);
    let (height, width) = ctx.fonts_mut(|f| (f.row_height(&font).round(), f.glyph_width(&font, '0')));
    let row = app.editor.page_of(&app.active).unwrap().row(line);
    origin + vec2((column as f32 + 0.1) * width, (row as f32 + 0.5) * height)
}

fn mouse(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}

fn click_with(app: &mut App, ctx: &Context, pos: Pos2, modifiers: Modifiers) {
    let input = |events| RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
        events,
        modifiers,
        ..Default::default()
    };
    for event in [Event::PointerMoved(pos), mouse(pos, true, modifiers), mouse(pos, false, modifiers)] {
        let _ = ctx.run(input(vec![event]), |ctx| app.layout(ctx));
    }
}

/// Time that passes without the user doing anything.
fn wait(app: &mut App, ctx: &Context, seconds: f64) {
    let time = ctx.input(|i| i.time) + seconds;
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.))),
        time: Some(time),
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.layout(ctx));
}

#[test]
fn enter_keeps_the_indentation_and_line_endings() {
    let (_fixture, mut app, ctx) = code("void loop() {|}\r\n// µ\r\n");
    typing(&mut app, &ctx, "\nif (a) {\nb();\n");
    assert_eq!(marked(&app), "void loop() {\r\n  if (a) {\r\n    b();\r\n    |\r\n  }\r\n}\r\n// µ\r\n");
    // A paste takes the line endings of the file.
    frame(&mut app, &ctx, vec![Event::Paste("c();\nd();".into())]);
    assert!(text(&app).contains("    c();\r\nd();\r\n  }"));
    assert_eq!(text(&app).matches('\n').count(), text(&app).matches("\r\n").count());
}

#[test]
fn tab_indents_the_selected_lines_and_never_deletes_them() {
    let (_fixture, mut app, ctx) = code("‹a();\n  é();\n›b();");
    press(&mut app, &ctx, Key::Tab, PLAIN);
    assert_eq!(marked(&app), "‹  a();\n    é();\n›b();");
    press(&mut app, &ctx, Key::Tab, Modifiers::SHIFT);
    press(&mut app, &ctx, Key::Tab, Modifiers::SHIFT);
    assert_eq!(marked(&app), "‹a();\né();\n›b();");
    let focus = Id::new(("source", app.editor.session, app.active.as_str()));
    assert!(ctx.memory(|m| m.has_focus(focus)), "Tab does not leave the code");
    app.editor.tab_width = 4;
    press(&mut app, &ctx, Key::Tab, PLAIN);
    assert_eq!(text(&app), "    a();\n    é();\nb();");
}

#[test]
fn brackets_close_and_comments_toggle() {
    let (_fixture, mut app, ctx) = code("|\n");
    typing(&mut app, &ctx, "f(\"a\", '(')");
    assert_eq!(marked(&app), "f(\"a\", '(')|\n");
    typing(&mut app, &ctx, "; // don't (");
    assert_eq!(marked(&app), "f(\"a\", '('); // don't (|\n", "comments are only text");
    press(&mut app, &ctx, Key::Slash, Modifiers::COMMAND);
    assert_eq!(text(&app), "// f(\"a\", '('); // don't (\n");
    press(&mut app, &ctx, Key::Slash, Modifiers::COMMAND);
    assert_eq!(text(&app), "f(\"a\", '('); // don't (\n");
    // Other files have no brackets to close.
    app.active = "AGENTS.md".into();
    app.editor.select(0..0, true);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    typing(&mut app, &ctx, "(");
    assert!(text(&app).starts_with("(#"), "{}", text(&app));
}

#[test]
fn undo_covers_typing_and_edits_from_elsewhere() {
    let (_fixture, mut app, ctx) = code("a\nb|\nc\n");
    typing(&mut app, &ctx, "1 23");
    assert_eq!(text(&app), "a\nb1 23\nc\n");
    // The assistant or another program changes the text above the caret.
    let main = app.active.clone();
    app.project.files.insert(main, "new\na\nb1 23\nc\n".into());
    frame(&mut app, &ctx, vec![]);
    assert_eq!((marked(&app).as_str(), app.editor.line), ("new\na\nb1 23|\nc\n", 2), "the caret stays");
    for expected in ["a\nb1 23|\nc\n", "a\nb1 |\nc\n", "a\nb|\nc\n", "a\nb|\nc\n"] {
        press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
        assert_eq!(marked(&app), expected);
    }
    press(&mut app, &ctx, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    press(&mut app, &ctx, Key::Y, Modifiers::COMMAND);
    press(&mut app, &ctx, Key::Y, Modifiers::COMMAND);
    assert_eq!(text(&app), "new\na\nb1 23\nc\n");
    // The menu does the same without the keyboard.
    dialog_click(&mut app, &ctx, "Edit");
    dialog_click(&mut app, &ctx, "Undo");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(text(&app), "a\nb1 23\nc\n");
}

#[test]
fn lines_move_copy_and_go() {
    let (_fixture, mut app, ctx) = code("one\nt|wo\nthree");
    press(&mut app, &ctx, Key::ArrowUp, Modifiers::ALT);
    assert_eq!(marked(&app), "t|wo\none\nthree");
    press(&mut app, &ctx, Key::ArrowDown, Modifiers::ALT);
    press(&mut app, &ctx, Key::ArrowDown, Modifiers::ALT);
    assert_eq!(marked(&app), "one\nthree\nt|wo");
    press(&mut app, &ctx, Key::ArrowDown, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(marked(&app), "one\nthree\ntwo\nt|wo");
    press(&mut app, &ctx, Key::K, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(text(&app), "one\nthree\ntwo");
    // Without a selection, whole lines are copied and pasted as lines.
    app.editor.select(1..1, true);
    frame(&mut app, &ctx, vec![]);
    let copied = |app: &mut App, event| {
        let out = frame(app, &ctx, vec![event]).platform_output.commands;
        out.into_iter()
            .find_map(|c| if let OutputCommand::CopyText(text) = c { Some(text) } else { None })
            .unwrap()
    };
    let line = copied(&mut app, Event::Cut);
    assert_eq!((line.as_str(), text(&app)), ("one\n", "three\ntwo"));
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, PLAIN), key(Key::ArrowRight, PLAIN)]);
    frame(&mut app, &ctx, vec![Event::Paste(line)]);
    assert_eq!(marked(&app), "one\nth|ree\ntwo");
    press(&mut app, &ctx, Key::Enter, Modifiers::COMMAND);
    assert_eq!(marked(&app), "one\nthree\n|\ntwo");
}

#[test]
fn several_carets_type_at_once() {
    let (_fixture, mut app, ctx) = code("led = l|ed + led2;\nµ(led);");
    press(&mut app, &ctx, Key::D, Modifiers::COMMAND);
    assert_eq!(marked(&app), "led = ‹led› + led2;\nµ(led);");
    press(&mut app, &ctx, Key::D, Modifiers::COMMAND);
    press(&mut app, &ctx, Key::D, Modifiers::COMMAND);
    typing(&mut app, &ctx, "x");
    assert_eq!(marked(&app), "led = x| + x|2;\nµ(x|);");
    assert!(app.editor.takes_escape(&app.active));
    press(&mut app, &ctx, Key::Escape, PLAIN);
    press(&mut app, &ctx, Key::Escape, PLAIN);
    assert_eq!(marked(&app), "led = x + x2;\nµ(x|);");
    // Alt adds a caret where the pointer is, or takes it away.
    let at = place(&mut app, &ctx, 0, 3);
    click_with(&mut app, &ctx, at, Modifiers::ALT);
    assert_eq!(marked(&app), "led| = x + x2;\nµ(x|);");
    wait(&mut app, &ctx, 2.);
    click_with(&mut app, &ctx, at, Modifiers::ALT);
    assert_eq!(marked(&app), "led = x + x2;\nµ(x|);");
    press(&mut app, &ctx, Key::ArrowUp, Modifiers::COMMAND | Modifiers::ALT);
    assert_eq!(marked(&app), "led| = x + x2;\nµ(x|);");
}

#[test]
fn a_mac_has_its_own_keys() {
    let (_fixture, mut app, ctx) = code("one two\nthree f|our\nfive six");
    ctx.set_os(eframe::egui::os::OperatingSystem::Mac);
    let command = Modifiers::COMMAND;
    for (name, modifiers, expected) in [
        (Key::ArrowLeft, Modifiers::ALT, "one two\nthree |four\nfive six"),
        (Key::ArrowRight, Modifiers::ALT, "one two\nthree four|\nfive six"),
        (Key::ArrowLeft, command, "one two\n|three four\nfive six"),
        (Key::ArrowDown, command | Modifiers::ALT, "one two\n|three four\n|five six"),
        (Key::ArrowUp, command | Modifiers::ALT, "|one two\n|three four\n|five six"),
        (Key::Escape, PLAIN, "|one two\nthree four\nfive six"),
        (Key::ArrowDown, command, "one two\nthree four\nfive six|"),
        (Key::ArrowUp, command | Modifiers::SHIFT, "‹one two\nthree four\nfive six›"),
        (Key::ArrowUp, command, "|one two\nthree four\nfive six"),
        (Key::ArrowDown, Modifiers::ALT, "three four\n|one two\nfive six"),
        (Key::Delete, command, "three four\n|\nfive six"),
    ] {
        press(&mut app, &ctx, name, modifiers);
        assert_eq!(marked(&app), expected, "{name:?} {modifiers:?}");
    }
}

#[test]
fn the_pointer_selects_characters_words_and_lines() {
    let (_fixture, mut app, ctx) = code("|int é = foo(1);\n\tbar();\nend");
    let at = place(&mut app, &ctx, 0, 9);
    click(&mut app, &ctx, at);
    assert_eq!(marked(&app), "int é = f|oo(1);\n\tbar();\nend");
    click(&mut app, &ctx, at);
    assert_eq!(marked(&app), "int é = ‹foo›(1);\n\tbar();\nend");
    click(&mut app, &ctx, at);
    assert_eq!(marked(&app), "‹int é = foo(1);\n›\tbar();\nend");
    // A tab is as wide as it looks.
    wait(&mut app, &ctx, 2.);
    let at = place(&mut app, &ctx, 1, 3);
    click(&mut app, &ctx, at);
    assert_eq!((app.editor.line, app.editor.column), (1, 2));
    // Dragging from a word goes on by words.
    wait(&mut app, &ctx, 2.);
    let (from, to) = (place(&mut app, &ctx, 0, 9), place(&mut app, &ctx, 1, 3));
    click(&mut app, &ctx, from);
    frame(&mut app, &ctx, vec![pointer(from, true)]);
    frame(&mut app, &ctx, vec![Event::PointerMoved(from + vec2(9., 0.))]);
    frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
    frame(&mut app, &ctx, vec![pointer(to, false)]);
    assert_eq!(marked(&app), "int é = ‹foo(1);\n\tbar›();\nend");
    wait(&mut app, &ctx, 2.);
    let at = place(&mut app, &ctx, 2, 1);
    click_with(&mut app, &ctx, at, Modifiers::SHIFT);
    assert_eq!(marked(&app), "int é = ‹foo(1);\n\tbar();\ne›nd");
}

#[test]
fn composed_text_is_shown_and_then_typed() {
    let (_fixture, mut app, ctx) = code("a ‹old› b");
    frame(&mut app, &ctx, vec![Event::Ime(ImeEvent::Enabled)]);
    frame(&mut app, &ctx, vec![Event::Ime(ImeEvent::Preedit("ni".into()))]);
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("a ni b"), "{labels}");
    assert_eq!(text(&app), "a  b", "only the selection is gone");
    let output = frame(&mut app, &ctx, vec![key(Key::Backspace, PLAIN)]);
    assert_eq!(text(&app), "a  b", "the keys belong to the input method");
    assert!(output.platform_output.ime.is_some());
    frame(&mut app, &ctx, vec![Event::Ime(ImeEvent::Commit("\u{4f60}".into()))]);
    frame(&mut app, &ctx, vec![Event::Ime(ImeEvent::Disabled)]);
    assert_eq!(marked(&app), "a \u{4f60}| b");
}

#[test]
fn blocks_fold_in_the_margin() {
    let (_fixture, mut app, ctx) = code("|void a() {\n  one();\n  two();\n}\nend");
    assert!(dialog_labels(&mut app, &ctx).contains("  one();"));
    let line = place(&mut app, &ctx, 0, 0);
    let folder = ctx.read_response(Id::new("folds")).unwrap().rect;
    click(&mut app, &ctx, pos2(folder.center().x, line.y));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(!labels.contains("one();") && labels.contains("void a() {") && labels.contains("end"), "{labels}");
    // The arrow keys go over it, and a search opens it.
    press(&mut app, &ctx, Key::ArrowDown, PLAIN);
    assert_eq!(app.editor.line, 3);
    app.editor.goto(3);
    frame(&mut app, &ctx, vec![]);
    assert!(dialog_labels(&mut app, &ctx).contains("two();"));
    press(&mut app, &ctx, Key::OpenBracket, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(!dialog_labels(&mut app, &ctx).contains("two();"));
    press(&mut app, &ctx, Key::CloseBracket, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(dialog_labels(&mut app, &ctx).contains("two();"));
}

#[test]
fn known_names_complete() {
    let (_fixture, mut app, ctx) = code("int ledPin = 5;\nvoid loop() {\n  |\n}");
    app.project.files.insert("motor.h".into(), "void ledger();".into());
    typing(&mut app, &ctx, "led");
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("ledPin") && labels.contains("ledger"), "{labels}");
    press(&mut app, &ctx, Key::Enter, PLAIN);
    assert!(text(&app).contains("  ledPin\n}"), "{}", text(&app));
    // A function gets its brackets, and the caret goes between them.
    typing(&mut app, &ctx, " + digR\t13)");
    assert!(marked(&app).contains("  ledPin + digitalRead(13)|\n}"), "{}", marked(&app));
    // Escape closes the list and nothing else.
    typing(&mut app, &ctx, " + pin");
    assert!(app.editor.takes_escape(&app.active));
    press(&mut app, &ctx, Key::Escape, PLAIN);
    assert!(!app.editor.takes_escape(&app.active));
    press(&mut app, &ctx, Key::Enter, PLAIN);
    assert!(text(&app).contains("+ pin\n  \n}"), "{}", text(&app));
    // The list also takes a click.
    typing(&mut app, &ctx, "ledg");
    dialog_click(&mut app, &ctx, "ledger");
    assert!(marked(&app).contains("  ledger|\n}"), "{}", marked(&app));
    typing(&mut app, &ctx, "();");
    // There is none in comments.
    typing(&mut app, &ctx, "// led");
    assert!(!app.editor.takes_escape(&app.active));
}

#[test]
fn colors_follow_the_language() {
    let (_fixture, mut app, ctx) =
        code("|uint8_t a = '\"'; /* if\n for */ switch (a) {} // \"x\n\"\\\"int\" + b;");
    app.editor.select(0..0, false);
    let shapes = frame(&mut app, &ctx, vec![]).shapes;
    let color = |part: &str| {
        shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) => {
                    let at = t.galley.job.text.find(part)?;
                    let section = t.galley.job.sections.iter().find(|s| s.byte_range.contains(&at)).unwrap();
                    Some(section.format.color)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {part}"))
    };
    let (comment, string, keyword) = (color("/* if"), color("'\"'"), color("switch"));
    assert_eq!((color(" for */"), color("// \"x")), (comment, comment));
    assert_eq!(color("int\""), string);
    let all = [comment, string, keyword, color("uint8_t"), color("+ b")];
    assert!(all.iter().enumerate().all(|(i, a)| all[..i].iter().all(|b| a != b)), "{all:?}");
}

#[test]
fn build_errors_are_marked_and_stepped_through() {
    let (_fixture, mut app, ctx) = code("|int µ = foo;\n\tbar();\nok();\n");
    app.project.files.insert("motor.h".into(), "a\nbaz x;\n".into());
    let log = "<sketch>/blink.ino:2:2: error: no bar\n<sketch>/motor.h:2:5: error: no x\n\
        <sketch>/blink.ino:1:10: error: no foo\n<sketch>/blink.ino:3:1: warning: odd\n<sketch>/gone.h:1:1: error: ?";
    app.monitor.pretend_result(&app.project, app.board(), json!({"error":"failed","log":log}));
    app.mark_build();
    let mut steps = Vec::new();
    for back in [false, false, false, false, true] {
        app.next_problem(back);
        frame(&mut app, &ctx, vec![]);
        steps.push((app.active.clone(), app.editor.line, app.editor.column, app.notice.clone()));
    }
    let main = app.project.main();
    let expected = [
        (&*main, 0, 8, "1 of 3 · no foo"),
        (&*main, 1, 1, "2 of 3 · no bar"),
        ("motor.h", 1, 4, "3 of 3 · no x"),
        (&*main, 0, 8, "1 of 3 · no foo"),
        ("motor.h", 1, 4, "3 of 3 · no x"),
    ];
    assert_eq!(steps, expected.map(|(tab, line, column, text)| (tab.into(), line, column, text.into())));
    // The message shows where the code is wrong.
    app.active = main.clone();
    let at = place(&mut app, &ctx, 0, 9);
    frame(&mut app, &ctx, vec![Event::PointerMoved(at)]);
    wait(&mut app, &ctx, 1.);
    wait(&mut app, &ctx, 1.);
    assert!(dialog_labels(&mut app, &ctx).contains("no foo"));
    // A fixed line has no mark any more. Without errors, the warnings are next.
    app.editor.select(9..12, true);
    frame(&mut app, &ctx, vec![]);
    typing(&mut app, &ctx, "1");
    app.next_problem(false);
    assert!(app.notice.starts_with("1 of 2 · no bar"), "{}", app.notice);
    app.monitor.pretend_result(
        &app.project,
        app.board(),
        json!({"compiler_output":"<sketch>/blink.ino:3:1: warning: odd"}),
    );
    app.mark_build();
    app.next_problem(false);
    assert_eq!(app.notice, "1 of 1 · odd");
    app.monitor.pretend_result(&app.project, app.board(), json!({"compiler_output":""}));
    app.mark_build();
    app.next_problem(false);
    assert!(app.notice.contains("No errors"));
}

#[test]
fn build_errors_are_marked_in_the_column_that_the_compiler_of_the_board_means() {
    for (board, column) in [("uno", 2), ("mega2560", 2), ("esp32", 9), ("nodemcu-32s", 9), ("lolin32", 9)] {
        let (_fixture, mut app, ctx) = code("|int a;\n\tbar();\n");
        let log = format!("<sketch>/blink.ino:2:{column}: error: no bar");
        app.monitor.pretend_result(&app.project, named(board), json!({"error":"failed","log":log}));
        app.mark_build();
        app.next_problem(false);
        frame(&mut app, &ctx, vec![]);
        assert_eq!((app.editor.line, app.editor.column), (1, 1), "{board}");
    }
}

#[test]
fn replace_changes_every_file_and_can_be_undone() {
    let (_fixture, mut app, ctx) = code("|led(LED);\r\nled2();\r\n");
    app.project.files.insert("motor.h".into(), "// led\n".into());
    let replace = crate::shortcuts::Shortcut::Replace.standard();
    press(&mut app, &ctx, replace.key, replace.modifiers);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("led".into())]);
    dialog_click(&mut app, &ctx, "Word");
    let field = ctx.read_response(Id::new("editor-replace")).unwrap().rect.center();
    click(&mut app, &ctx, field);
    frame(&mut app, &ctx, vec![Event::Text("lamp".into())]);
    // One after the other.
    press(&mut app, &ctx, Key::Enter, PLAIN);
    assert_eq!(text(&app), "lamp(LED);\r\nled2();\r\n");
    press(&mut app, &ctx, Key::Enter, PLAIN);
    assert_eq!(text(&app), "lamp(lamp);\r\nled2();\r\n");
    assert_eq!(app.notice, "Replaced 1 match in 1 file");
    app.editor.press(Key::Z, Modifiers::COMMAND);
    app.editor.press(Key::Z, Modifiers::COMMAND);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(text(&app), "led(LED);\r\nled2();\r\n");
    dialog_click(&mut app, &ctx, "All");
    assert_eq!((text(&app), app.project.files["motor.h"].as_str()), ("lamp(lamp);\r\nled2();\r\n", "// lamp\n"));
    assert_eq!(app.notice, "Replaced 3 matches in 2 files");
    assert!(dialog_labels(&mut app, &ctx).contains("Nothing found"));
}

/// How long a frame takes in which a letter is typed into a long file.
#[test]
#[ignore = "benchmark: release mode"]
fn typing_benchmark() {
    for lines in [1_000, 3_000, 10_000] {
        let block = "void f() {\n  int count = analogRead(A0); // read\n  Serial.println(\"value\");\n}\n\n";
        let (_fixture, mut app, ctx) = code(&format!("|{}", block.repeat(lines / 5)));
        app.editor.goto(lines / 2);
        frame(&mut app, &ctx, vec![]);
        let mut times: Vec<_> = "digitalWrite int x = count "
            .chars()
            .cycle()
            .take(120)
            .map(|c| {
                let start = Instant::now();
                frame(&mut app, &ctx, vec![Event::Text(c.into())]);
                start.elapsed()
            })
            .collect();
        times.sort();
        println!("{lines} lines: median {:.1?}, 95 % below {:.1?}", times[60], times[114]);
    }
}
