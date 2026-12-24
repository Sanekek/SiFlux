use super::*;
use crate::run::{ANALYZER, PLOTTER};

#[test]
fn serial_search_copy_and_clear_preserve_measurement() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(true).unwrap();
    app.monitor.tab = 2;
    let result = app.monitor.result.clone();
    let press = |app: &mut App, label: &str| {
        let pos = text_shapes(frame(app, &ctx, vec![]))
            .find_map(|(text, rect, _)| (text == label).then(|| rect.center()))
            .unwrap_or_else(|| panic!("Missing {label}"));
        click(app, &ctx, pos);
    };
    frame(&mut app, &ctx, vec![]);
    let icon = |name: &str| ctx.read_response(Id::new(("serial", false, name))).unwrap().rect.center();
    click(&mut app, &ctx, icon("Autoscroll"));
    click(&mut app, &ctx, icon("Timestamps"));
    press(&mut app, "Search output…");
    let output = frame(&mut app, &ctx, vec![Event::Text("pass".into())]);
    assert!(labels(output).contains("PASS 2 Hz"));
    assert_eq!(clipboard_at(&mut app, &ctx, icon("Copy output")), "[~0.000 s] PASS 2 Hz\r\n");
    press(&mut app, "×");
    // Clearing the filter keeps focus in the field for the next search.
    let output = frame(&mut app, &ctx, vec![Event::Text("xyz".into())]);
    assert!(labels(output).contains("No matching lines"));
    press(&mut app, "×");
    click(&mut app, &ctx, icon("Clear output"));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Output cleared"));
    assert_eq!(app.monitor.result, result);
}

#[test]
fn serial_baud_presets_custom_input_and_restore() {
    let (fixture, mut app, ctx) = desktop();
    app.monitor.show = true;
    app.monitor.tab = 2;
    app.monitor.baud = 9600;
    let press = |app: &mut App, label: &str| {
        frame(app, &ctx, vec![]);
        let pos = text_shapes(frame(app, &ctx, vec![]))
            .find_map(|(text, rect, clip)| (text == label && clip.contains(rect.center())).then(|| rect.center()))
            .unwrap_or_else(|| panic!("Missing {label}"));
        click(app, &ctx, pos);
    };
    press(&mut app, "9600 baud");
    let position = |app: &mut App, name: &str| {
        text_shapes(frame(app, &ctx, vec![])).find_map(|(s, rect, _)| (s == name).then(|| rect.center())).unwrap()
    };
    let custom = position(&mut app, "Custom baud");
    let apply = position(&mut app, "Apply");
    let preset = position(&mut app, "74880");
    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(preset),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., -100.), modifiers: Modifiers::NONE },
        ],
    );
    for _ in 0..10 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(position(&mut app, "74880").y < preset.y);
    assert_eq!(position(&mut app, "Custom baud"), custom);
    assert_eq!(position(&mut app, "Apply"), apply);
    press(&mut app, "74880");
    assert_eq!(app.monitor.baud, 74880);
    press(&mut app, "74880 baud");
    press(&mut app, "Custom baud");
    frame(&mut app, &ctx, vec![Event::Text("0".into())]);
    press(&mut app, "Apply");
    assert_eq!(app.monitor.baud, 74880);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    press(&mut app, "74880 baud");
    press(&mut app, "0");
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND), Event::Text("123456".into())]);
    press(&mut app, "Apply");
    assert_eq!(app.monitor.baud, 123456);
    app.save_preferences().unwrap();
    drop(app);
    assert_eq!(fixture.app().monitor.baud, 123456);
}

#[test]
fn serial_icons_explain_actions_on_hover_even_when_disabled() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| {
        s.interaction.tooltip_delay = 0.;
        s.interaction.show_tooltips_only_when_still = false;
    });
    for populated in [true, false] {
        app.monitor.replay(populated).unwrap();
        app.monitor.tab = 2;
        frame(&mut app, &ctx, vec![Event::PointerGone]);
        for name in ["Autoscroll", "Timestamps", "Copy output", "Clear output"] {
            let icon = ctx.read_response(Id::new(("serial", false, name))).unwrap();
            let disabled = !populated && matches!(name, "Copy output" | "Clear output");
            assert_eq!(icon.enabled(), !disabled);
            frame(&mut app, &ctx, vec![Event::PointerMoved(icon.rect.center())]);
            for _ in 0..10 {
                frame(&mut app, &ctx, vec![]);
            }
            let shown = labels(frame(&mut app, &ctx, vec![]));
            assert!(shown.contains(name), "Missing {name} in {shown}");
            assert_eq!(shown.contains("No output available."), disabled);
        }
    }
}

#[test]
fn simulator_setup_prompts_preserve_projects_and_match_protocol() {
    use embedded_lab::desktop::Requirement;
    let (fixture, mut app, ctx) = desktop();
    let root = fixture.0.join("Uno");
    let original = app.project.clone();
    let status = setup::Status::inspect(Ok(root.clone()));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    let initial = dialog_labels(&mut app, &ctx);
    assert!(initial.contains("Compiler setup") && initial.contains("Install compiler"));
    assert!(!initial.contains("Replay 1 Hz") && !initial.contains("SIFLUX_TOOLS"));
    dialog_click(&mut app, &ctx, "Local files");
    let local = dialog_labels(&mut app, &ctx);
    assert!(
        local.contains("Browse…") && local.contains("Copy download list") && !local.contains("SiFlux downloads")
    );
    dialog_click(&mut app, &ctx, "Install compiler");
    assert!(!dialog_labels(&mut app, &ctx).contains("Enter an absolute folder path"));
    dialog_click(&mut app, &ctx, "Copy download list");
    assert!(dialog_labels(&mut app, &ctx).contains("List copied"));
    dialog_click(&mut app, &ctx, "Setup details");
    assert!(dialog_labels(&mut app, &ctx).contains("Tool folder"));
    dialog_click(&mut app, &ctx, "Setup details");
    dialog_click(&mut app, &ctx, "Select a folder or paste its path");
    frame(&mut app, &ctx, vec![Event::Text("relative".into())]);
    dialog_click(&mut app, &ctx, "Install compiler");
    assert!(dialog_labels(&mut app, &ctx).contains("Enter an absolute folder path"));
    dialog_click(&mut app, &ctx, "Online");
    let online = dialog_labels(&mut app, &ctx);
    assert!(online.contains("Install compiler") && !online.contains("Browse…"));
    dialog_click(&mut app, &ctx, "Local files");
    assert!(dialog_labels(&mut app, &ctx).contains("relative"));
    dialog_click(&mut app, &ctx, "Close");
    assert!(!root.exists());
    create_dir(&root).unwrap();
    fs::create_dir(root.join("data")).unwrap();
    fs::write(embedded_lab::desktop::tool(&root, "arduino-cli"), []).unwrap();
    fs::write(root.join("data/package_index.json"), []).unwrap();
    let status = setup::Status::inspect(Ok(root.clone()));
    assert!(!status.ready(Family::Avr));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    let damaged = dialog_labels(&mut app, &ctx);
    assert!(damaged.contains("ready is missing") && !damaged.contains("Install compiler"), "{damaged}");
    dialog_click(&mut app, &ctx, "Close");
    fs::write(root.join("ready"), []).unwrap();
    let status = setup::Status::inspect(Ok(root));
    assert!(status.ready(Family::Avr));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    let ready = dialog_labels(&mut app, &ctx);
    assert!(ready.contains("Installed") && !ready.contains("Install compiler"), "{ready}");
    dialog_click(&mut app, &ctx, "Code helper");
    assert!(dialog_labels(&mut app, &ctx).contains("Add code helper"));
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none() && !app.monitor.busy());
    assert!(app.project == original);
    for kind in ["RGB", "Analog"] {
        let project = Project::new(kind);
        assert_eq!(project.snapshot(named("uno"), true, None).unwrap().requirement, Requirement::Avr);
        assert_eq!(project.snapshot(named("uno"), false, None).unwrap().requirement, Requirement::None);
    }
}

#[test]
fn features_the_simulator_lacks_are_named_in_every_tab() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.show = true;
    for tab in [0, 2] {
        app.monitor.tab = tab;
        app.monitor.unmodeled.clear();
        assert!(!dialog_labels(&mut app, &ctx).contains("Not simulated"));
        app.monitor.unmodeled = vec!["USB".into(), "External memory".into()];
        let text = dialog_labels(&mut app, &ctx);
        assert!(text.contains("Not simulated: USB; External memory. A board may behave differently."), "{text}");
    }
}

#[test]
fn live_circuit_master_volume_follows_output_pause_and_stop() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    app.monitor.sample = embedded_lab::desktop::Sample { adc_mv: None, ready: true, levels: 1 << 7, outputs: 0 };
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("Play buzzer") && text.contains("Undriven"), "{text}");
    assert_eq!(app.sound.requested_gain(), 0);
    app.monitor.sample.outputs |= 1 << 7;
    let text = dialog_labels(&mut app, &ctx);
    for s in ["A0", "RV1", "50%", "BZ1", "D7", "Sound"] {
        assert!(text.contains(s), "{s} missing in {text}");
    }
    dialog_click(&mut app, &ctx, "D7");
    assert!(dialog_labels(&mut app, &ctx).contains("Sounds when HIGH"));
    assert_eq!(app.sound.requested_gain(), 25);
    app.monitor.sample.levels &= !(1 << 7);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), 0);
    app.monitor.sample.levels |= 1 << 7;
    let control = |name| ctx.read_response(Id::new(name)).unwrap().rect.center();
    click(&mut app, &ctx, control("circuit-mute"));
    assert_eq!(app.sound.requested_gain(), 0);
    click(&mut app, &ctx, control("circuit-mute"));
    assert_eq!(app.sound.requested_gain(), 25);
    click(&mut app, &ctx, control("circuit-volume"));
    let output = frame(&mut app, &ctx, vec![]);
    let pct = text_shapes(output).find(|(label, ..)| label == "25%").unwrap().1;
    click(&mut app, &ctx, pct.left_center() - vec2(30., 0.));
    let gain = app.sound.requested_gain();
    assert!(gain > 50, "{gain}");
    click(&mut app, &ctx, control("circuit-volume"));
    tool_click(&mut app, &ctx, "Pause");
    assert_eq!(app.sound.requested_gain(), 0);
    tool_click(&mut app, &ctx, "Pause");
    assert_eq!(app.sound.requested_gain(), gain);
    app.wiring = false;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), gain);
    app.monitor.contacts.stop = true;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), 0);
}

#[test]
fn serial_monitor_idle_hint_matches_sketch_and_circuit_modes() {
    let ctx = Context::default();
    theme::setup(&ctx);
    for (wiring, expected) in [(false, "Press F5 to send messages"), (true, "Press F5 to send messages")] {
        let mut monitor = Monitor::initial(wiring);
        monitor.tab = 2;
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 220.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| monitor.output(ui, false, wiring));
            },
        );
        let texts: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t.contains(expected)), "wiring={wiring}: {texts:?}");
    }
}

#[test]
fn escape_removes_a_measurement_before_it_stops_the_run() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor = Monitor::preview_plot((0..500).map(|n| (f64::from(n) / 50., format!("number:{n}"))));
    (app.monitor.tab, app.monitor.show) = (0, false);
    app.monitor.pretend_to_debug();
    app.monitor.open_plotter();
    frame(&mut app, &ctx, vec![]);
    let name = text_shapes(frame(&mut app, &ctx, vec![]))
        .find_map(|(text, rect, _)| (text == "number").then(|| rect.center()))
        .unwrap();
    let (from, to) = (name - vec2(300., 0.), name - vec2(200., 0.));
    for events in [
        vec![Event::PointerMoved(from)],
        vec![pointer(from, true)],
        vec![Event::PointerMoved(to)],
        vec![pointer(to, false)],
    ] {
        let modifiers = Modifiers::SHIFT;
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1362., 822.)));
        let _ = ctx.run(RawInput { screen_rect, modifiers, events, ..Default::default() }, |ctx| app.layout(ctx));
    }
    let measured = |app: &mut App| labels(frame(app, &ctx, vec![])).contains(" Hz");
    assert!(measured(&mut app));
    let escape = |app: &mut App| {
        let events = vec![key(Key::Escape, Modifiers::NONE)];
        let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
            app.shortcuts(ctx);
            app.layout(ctx);
        });
    };
    escape(&mut app);
    assert!(!measured(&mut app) && !app.monitor.contacts.stop);
    escape(&mut app);
    assert!(app.monitor.contacts.stop);
}

#[test]
fn escape_ends_the_waiting_of_the_analyzer_before_it_stops_the_run() {
    use embedded_lab::desktop::{
        Sample,
        capture::{Capture, Channel, Point, Signal},
    };
    let (_fixture, mut app, ctx) = desktop();
    let point = |n: u64| {
        let sample = Sample { ready: true, outputs: 4, levels: u128::from(n % 2) << 2, adc_mv: None };
        Point { tick: n * 100, sample, gap: false }
    };
    app.monitor = Monitor::preview_signals(Capture {
        channels: vec![Channel { pin: "D2".into(), part: "lamp".into(), signal: Signal::Output(2) }],
        hz: 1000,
        points: (0..50).map(point).collect(),
        ..Default::default()
    });
    app.monitor.pretend_to_debug();
    dialog_click(&mut app, &ctx, "lamp");
    dialog_click(&mut app, &ctx, "Pause at next rise");
    let waits = |app: &mut App| labels(frame(app, &ctx, vec![])).contains("Waiting for lamp to rise");
    assert!(waits(&mut app));
    // Also after a click somewhere else.
    click(&mut app, &ctx, pos2(700., 200.));
    for (stops, still) in [(false, false), (true, false)] {
        let events = vec![key(Key::Escape, Modifiers::NONE)];
        let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
            app.shortcuts(ctx);
            app.layout(ctx);
        });
        assert_eq!((app.monitor.contacts.stop, waits(&mut app)), (stops, still));
    }
}

#[test]
fn the_plotter_sends_messages_like_the_serial_monitor() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor = Monitor::preview_plot((0..500).map(|n| (f64::from(n) / 50., format!("number:{n}"))));
    let place = |name: &str| ctx.read_response(Id::new(("serial", true, name))).unwrap().rect;
    let idle = labels(frame(&mut app, &ctx, vec![]));
    assert!(idle.contains("Press F5 to send messages"), "{idle}");
    app.monitor.pretend_to_debug();
    frame(&mut app, &ctx, vec![]);
    // The field stays where it is when the person changes the tab, and so does the draft.
    click(&mut app, &ctx, place("Message").center());
    let typed = labels(frame(&mut app, &ctx, vec![Event::Text("speed 5".into())]));
    assert!(typed.contains("speed 5") && typed.contains("Live"), "{typed}");
    // The Enter button appears beside it.
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let field = place("Message");
    // The keys of the plot are letters here.
    assert!(!labels(frame(&mut app, &ctx, vec![key(Key::Space, Modifiers::NONE)])).contains("Paused"));
    app.monitor.tab = 2;
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("speed 5"));
    assert_eq!(place("Message"), field);
    // Escape closes the menu and leaves the field first.
    let ending = text_shapes(frame(&mut app, &ctx, vec![])).find(|(text, ..)| text == "\\n").unwrap().1;
    click(&mut app, &ctx, ending.center());
    let menu = |app: &mut App| labels(frame(app, &ctx, vec![])).contains("Carriage return");
    assert!(menu(&mut app));
    let events = vec![key(Key::Escape, Modifiers::NONE)];
    let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
        app.shortcuts(ctx);
        app.layout(ctx);
    });
    assert!(!menu(&mut app) && !app.monitor.contacts.stop);
    for (tab, stops) in [(2, false), (crate::run::PLOTTER, false), (crate::run::PLOTTER, true)] {
        app.monitor.tab = tab;
        frame(&mut app, &ctx, vec![]);
        if !stops {
            click(&mut app, &ctx, field.center());
        }
        let events = vec![key(Key::Escape, Modifiers::NONE)];
        let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
            app.shortcuts(ctx);
            app.layout(ctx);
        });
        assert_eq!(app.monitor.contacts.stop, stops);
    }
}

#[test]
fn a_new_connection_keeps_the_plotter_open() {
    let mut monitor = Monitor::initial(false);
    for (before, after) in [(0, 2), (2, 2), (crate::run::PLOTTER, crate::run::PLOTTER)] {
        (monitor.show, monitor.tab) = (false, before);
        monitor.open_serial();
        assert_eq!((monitor.show, monitor.tab), (true, after));
    }
}

#[test]
fn only_the_build_output_names_a_previous_snapshot() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(false).unwrap();
    app.monitor.source = Some((app.project.clone(), named("nano")));
    assert!(app.stale());
    for (tab, shown) in [(0, true), (1, false), (2, false), (ANALYZER, false), (PLOTTER, false)] {
        app.monitor.tab = tab;
        let text = dialog_labels(&mut app, &ctx);
        assert_eq!(text.contains("Previous snapshot"), shown, "{tab}: {text}");
    }
}

#[test]
fn the_tabs_leave_the_same_room_around_their_names() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.monitor.replay(false).unwrap();
    // Wide enough for the full names.
    (app.panes.layout.left, app.panes.layout.right) = (false, false);
    frame(&mut app, &ctx, vec![]);
    let texts: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![])).collect();
    let names = ["Build output", "Serial monitor", "Plotter", "Circuit", "D13 trace", "Logic analyzer"];
    let places = names.map(|name| texts.iter().find(|(s, ..)| s == name).expect(name).1);
    for (pair, name) in places.windows(2).zip(names) {
        let gap = pair[1].left() - pair[0].right();
        assert!((30. ..40.).contains(&gap), "{gap} after {name}");
    }
}

#[test]
fn the_build_output_is_copied_with_an_icon() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor = Monitor::preview_build("blink.ino:3:1: error: 'x' was not declared".into());
    frame(&mut app, &ctx, vec![]);
    let texts: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![])).collect();
    assert!(!texts.iter().any(|(s, ..)| s == "Copy"));
    let manifest = texts.iter().find(|(s, ..)| s == "Manifest").unwrap().1;
    let icon = manifest.right_center() + vec2(38., 0.);
    assert!(clipboard_at(&mut app, &ctx, icon).contains("'x' was not declared"));
    assert!(dialog_labels(&mut app, &ctx).contains('✔'));
}
