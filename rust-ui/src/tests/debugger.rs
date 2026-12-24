use super::*;
use embedded_lab::desktop::debug::{Command, Frame, Position, Reason, State, Stop, Variable};
use std::sync::Arc;

const CODE: &str =
    "int count = 0;\n\nvoid setup() {\n  pinMode(13, OUTPUT);\n}\n\nvoid loop() {\n  count++;\n  delay(500);\n}\n";

fn at(line: u32) -> Position {
    ("blink.ino".into(), line)
}

fn variable(name: &str, value: &str, children: Vec<Variable>) -> Variable {
    Variable { name: name.into(), kind: "int".into(), value: Some(value.into()), children }
}

fn sketch() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| {
        s.animation_time = 0.;
        s.interaction.tooltip_delay = 0.;
        s.interaction.show_tooltips_only_when_still = false;
    });
    app.project.files.insert("Untitled.ino".into(), CODE.into());
    app.project.files.insert("motor.cpp".into(), "int twice(int n) {\n  return 2 * n;\n}\n".into());
    (fixture, app, ctx)
}

/// The middle of a line number.
fn number(app: &mut App, ctx: &Context, line: usize) -> Pos2 {
    let output = frame(app, ctx, vec![]);
    let margin = ctx.read_response(Id::new("breakpoints")).unwrap().rect;
    text_shapes(output)
        .find_map(|(text, rect, _)| {
            (text == line.to_string() && margin.contains(rect.center())).then(|| rect.center())
        })
        .unwrap_or_else(|| panic!("no line {line}"))
}

fn press(app: &mut App, ctx: &Context, event: Event) {
    let _ = ctx.run(RawInput { events: vec![event], ..Default::default() }, |ctx| app.shortcuts(ctx));
}

/// The lines with a breakpoint in the open tab.
fn lines(app: &App) -> Vec<usize> {
    let file = crate::debugger::file(&app.project, &app.active).unwrap();
    (1..30).filter(|line| app.debugger.breakpoint(&file, *line).is_some()).collect()
}

fn stop(reason: Reason, line: u32, count: i32) -> State {
    let point = variable("point", "{x: 1}", vec![variable("x", "1", vec![])]);
    let frame = |function: &str, position, variables| Frame { function: function.into(), position, variables };
    let frames = vec![
        frame("delay", None, vec![]),
        frame("twice", Some(("motor.cpp".into(), 2)), vec![variable("n", &count.to_string(), vec![])]),
        frame("loop", Some(at(line)), vec![variable("half", "3", vec![]), point]),
        frame("main", None, vec![]),
    ];
    let frames = if line == 9 { frames } else { frames[2..].to_vec() };
    State {
        version: count as u64 + 1,
        stop: Some(Stop { reason, frames, seconds: 1.25 }),
        globals: vec![variable("count", &count.to_string(), vec![])],
        breakpoints: Default::default(),
    }
}

#[test]
fn breakpoints_follow_the_code_and_the_project() {
    let (_fixture, mut app, ctx) = sketch();
    let line = number(&mut app, &ctx, 8);
    click(&mut app, &ctx, line);
    assert_eq!(lines(&app), [8]);
    // F9 is the same for the line of the cursor.
    let cursor = |app: &mut App| {
        app.editor.goto(4);
        frame(app, &ctx, vec![]);
        frame(app, &ctx, vec![]);
    };
    cursor(&mut app);
    press(&mut app, &ctx, key(Key::F9, Modifiers::NONE));
    assert_eq!(lines(&app), [4, 8]);
    cursor(&mut app);
    frame(&mut app, &ctx, vec![Event::Text("// new\n".into())]);
    assert!(app.project.files["Untitled.ino"].contains("{\n// new\n  pinMode"));
    assert_eq!(lines(&app), [5, 9]);
    // Another name of the project, and an edit by the assistant.
    app.save(Some("Traffic")).unwrap();
    assert_eq!((app.active.as_str(), lines(&app)), ("Traffic.ino", vec![5, 9]));
    let mut next = app.project.clone();
    let code = next.files["Traffic.ino"].replace("int count", "#include <Servo.h>\nint count");
    next.files.insert("Traffic.ino".into(), code);
    app.install(next).unwrap();
    assert_eq!(lines(&app), [6, 10]);
    let line = number(&mut app, &ctx, 6);
    click(&mut app, &ctx, line);
    assert_eq!(lines(&app), [10]);
    app.replace(Project::new("Sketch"), false).unwrap();
    assert!(lines(&app).is_empty());
}

#[test]
fn only_code_has_breakpoints() {
    let (_fixture, mut app, ctx) = sketch();
    app.active = "AGENTS.md".into();
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, key(Key::F9, Modifiers::NONE));
    assert!(ctx.read_response(Id::new("breakpoints")).is_none());
    app.active = "Untitled.ino".into();
    assert!(lines(&app).is_empty());
}

#[test]
fn runs_with_breakpoints_or_a_first_step_use_the_debugger() {
    let (_fixture, mut app, ctx) = sketch();
    let launch = |app: &mut App, key_: Key| {
        app.dialog = None;
        app.notice.clear();
        press(app, &ctx, key(key_, Modifiers::NONE));
        match app.dialog.take() {
            Some(Dialog::Build(snapshot, _)) => {
                let bytes: Value = serde_json::from_slice(&snapshot.bytes).unwrap();
                assert_eq!(bytes["debug"], snapshot.debug.is_some());
                Some(snapshot.debug)
            }
            // The compiler is not installed here, which comes before the question of trust.
            Some(Dialog::Setup(_)) => app.project.snapshot_live(app.board(), None).ok().map(|_| None),
            _ => None,
        }
    };
    if launch(&mut app, Key::F5).is_none() {
        panic!("F5 did not start a run: {}", app.notice);
    }
    app.toggle_breakpoint("blink.ino", 8);
    app.toggle_breakpoint("gone.cpp", 1);
    // Where the engine can debug, it accepts the request.
    let snapshot = app.project.snapshot_live(
        app.board(),
        Some(crate::debugger::Launch { breakpoints: [at(8)].into(), first: Some(Command::Over) }),
    );
    assert_eq!(snapshot.unwrap().requirement, embedded_lab::desktop::Requirement::Avr);
    app.select_board(named("esp32")).unwrap();
    app.notice.clear();
    press(&mut app, &ctx, key(Key::F10, Modifiers::NONE));
    assert!(app.dialog.is_none() && app.notice.contains("AVR boards"), "{}", app.notice);
    app.toggle_breakpoint("blink.ino", 9);
    assert!(app.notice.contains("AVR boards"), "{}", app.notice);
}

#[test]
fn a_stop_shows_the_line_the_variables_and_what_changed() {
    let (_fixture, mut app, ctx) = sketch();
    app.toggle_breakpoint("blink.ino", 8);
    app.monitor.pretend_to_debug();
    app.debug_changed(app.monitor.debug_state());
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Debugger") && text.contains("Running") && text.contains("Pause to see"), "{text}");

    app.active = "motor.cpp".into();
    app.debug_changed(Some(Arc::new(stop(Reason::Breakpoint, 8, 1))));
    assert_eq!((app.active.as_str(), app.debugger.line("blink.ino")), ("Untitled.ino", Some((8, true))));
    let text = dialog_labels(&mut app, &ctx);
    for expected in
        ["Breakpoint at Untitled.ino:8", "1.250000 s", "half = 3", "count = 1", "point = {x: 1}", "main"]
    {
        assert!(text.contains(expected), "{expected} is missing in {text}");
    }
    assert!(!text.contains("x = 1"));
    dialog_click(&mut app, &ctx, "point = {x: 1}");
    assert!(dialog_labels(&mut app, &ctx).contains("x = 1"));
    assert_eq!(app.debugger.value("half").unwrap(), "half = 3\nint");
    assert_eq!(app.debugger.value("nothing"), None);

    // One round later inside of delay(), which another file calls.
    let colors = |app: &mut App, name: &str| {
        frame(app, &ctx, vec![]);
        let shapes = frame(app, &ctx, vec![]).shapes;
        let text = shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text().starts_with(name) => Some(t.galley.job.sections.clone()),
            _ => None,
        });
        text.unwrap_or_else(|| panic!("{name} is missing")).last().unwrap().format.color
    };
    assert_ne!(colors(&mut app, "count = "), theme::AMBER);
    app.step(Command::Over);
    app.debug_changed(Some(Arc::new(stop(Reason::Pause, 9, 2))));
    assert_eq!((app.active.as_str(), app.debugger.line("motor.cpp")), ("motor.cpp", Some((2, true))));
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Paused at motor.cpp:2, inside delay()") && text.contains("n = 2"), "{text}");
    assert_eq!(colors(&mut app, "count = "), theme::AMBER);
    // The function that called it.
    dialog_click(&mut app, &ctx, "loop  Untitled.ino:9");
    assert_eq!((app.active.as_str(), app.debugger.line("blink.ino")), ("Untitled.ino", Some((9, false))));
    assert!(dialog_labels(&mut app, &ctx).contains("half = 3"));

    app.debug_changed(Some(Arc::new(stop(Reason::Crash("The stack grew into the variables".into()), 8, 3))));
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Crashed at Untitled.ino:8. The stack grew into the variables."), "{text}");
    // Escape ends the run like the button does, so that its result stays.
    press(&mut app, &ctx, key(Key::Escape, Modifiers::NONE));
    assert!(app.monitor.contacts.stop);
    app.debug_changed(None);
    assert_eq!((app.debugger.is_stopped(), app.debugger.line("blink.ino")), (false, None));
    assert_eq!(lines(&app), [8]);
}

#[test]
fn a_step_keeps_the_circuit_open_but_a_breakpoint_shows_the_code() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.monitor.pretend_to_debug();
    app.debug_changed(app.monitor.debug_state());
    frame(&mut app, &ctx, vec![]);
    assert!(app.wiring);
    app.debug_changed(Some(Arc::new(stop(Reason::Breakpoint, 8, 1))));
    assert!(!app.wiring);
    app.wiring = true;
    app.step(Command::Over);
    app.debug_changed(Some(Arc::new(stop(Reason::Step, 9, 2))));
    assert!(app.wiring && app.debugger.is_stopped());
    app.debug_changed(Some(Arc::new(stop(Reason::Breakpoint, 8, 3))));
    assert!(!app.wiring);
}

#[test]
fn a_breakpoint_moves_to_the_line_where_the_sketch_can_stop() {
    let (_fixture, mut app, ctx) = sketch();
    for line in [2, 9, 11] {
        app.toggle_breakpoint("blink.ino", line);
    }
    app.monitor.pretend_to_debug();
    let state = |version, breakpoints: &[(u32, Option<u32>)]| State {
        version,
        breakpoints: breakpoints.iter().map(|&(line, place)| (at(line), place)).collect(),
        ..Default::default()
    };
    app.debug_changed(Some(Arc::new(state(1, &[(2, Some(4)), (9, Some(9)), (11, None)]))));
    assert_eq!(lines(&app), [4, 9, 11]);
    app.debug_changed(Some(Arc::new(state(2, &[(4, Some(4)), (9, Some(9)), (11, None)]))));
    let reachable = |app: &App, line| app.debugger.breakpoint("blink.ino", line);
    assert_eq!((reachable(&app, 4), reachable(&app, 11)), (Some(true), Some(false)));
    let line = number(&mut app, &ctx, 11);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![Event::PointerMoved(line)]);
    }
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("cannot stop here"), "{text}");
}

/// The whole way: the editor, a real build, the simulator and back.
#[test]
#[ignore = "simulator avr: debugger in the desktop"]
fn a_sketch_stops_steps_and_resumes_in_the_window() {
    assert!(std::env::var_os("SIFLUX_TOOLS").is_some());
    let (_fixture, mut app, ctx) = sketch();
    let until = Instant::now() + Duration::from_secs(60);
    let wait = |app: &mut App, what: &str, done: &dyn Fn(&App) -> bool| {
        while !done(app) {
            assert!(app.monitor.busy() && Instant::now() < until, "{what}: {}", app.monitor.data);
            app.monitor.poll(&ctx);
            app.debug_changed(app.monitor.debug_state());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    app.toggle_breakpoint("blink.ino", 7);
    let launch = crate::debugger::Launch { breakpoints: [at(7)].into(), first: Some(Command::Over) };
    let snapshot = app.project.snapshot_live(named("uno"), Some(launch)).unwrap();
    app.start_build(&ctx, snapshot);
    let line = |app: &App| app.debugger.line("blink.ino").map(|(line, _)| line);
    wait(&mut app, "setup", &|app| line(app) == Some(4));
    assert!(app.monitor.contacts.paused);
    // The head of a function has no code of its own.
    assert_eq!(lines(&app), [8]);
    app.step(Command::Over);
    wait(&mut app, "the pin", &|app| app.monitor.sample.outputs >> 13 & 1 == 1 && line(app) == Some(5));
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("D13 LOW") && text.contains("count = 0"), "{text}");
    app.monitor.contacts.paused = false;
    wait(&mut app, "the breakpoint", &|app| line(app) == Some(8));
    app.toggle_breakpoint("blink.ino", 8);
    app.monitor.contacts.paused = false;
    wait(&mut app, "running", &|app| !app.debugger.is_stopped());
    app.monitor.contacts.paused = true;
    wait(&mut app, "the pause", &|app| line(app) == Some(9));
    app.monitor.contacts.stop = true;
    while app.monitor.busy() {
        assert!(Instant::now() < until);
        app.monitor.poll(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    app.debug_changed(app.monitor.debug_state());
    assert!(app.monitor.result["error"].is_null() && !app.debugger.is_stopped(), "{}", app.monitor.data);
}
