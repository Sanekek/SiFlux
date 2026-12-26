use super::*;

#[test]
fn inspector_filters_the_design_and_marks_replay_separately() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    let original = app.project.clone();
    sidebar_click(&mut app, &ctx, "Pin inspector");
    let pins = |app: &mut App| {
        text_shapes(frame(app, &ctx, vec![]))
            .filter(|(_, r, clip)| r.left() < 350. && clip.intersects(*r))
            .map(|(s, ..)| s)
            .collect::<Vec<_>>()
    };
    let list = pins(&mut app);
    assert!(list.iter().any(|l| l == "Design"));
    assert!(!list.iter().any(|l| matches!(l.as_str(), "HIGH" | "LOW" | "Undriven")));
    let digital: Vec<_> = list
        .iter()
        .filter(|s| s.strip_prefix('D').is_some_and(|n| n.parse::<u8>().is_ok()))
        .map(String::as_str)
        .collect();
    assert_eq!(digital, ["D2", "D3", "D8", "D5", "D12", "D13"]);
    dialog_click(&mut app, &ctx, "Outputs");
    assert!(!pins(&mut app).iter().any(|l| l == "D2"));
    dialog_click(&mut app, &ctx, "Find pin or part…");
    frame(&mut app, &ctx, vec![Event::Text("GrEeN".into())]);
    let filtered = pins(&mut app);
    assert!(filtered.iter().any(|l| l == "D12") && !filtered.iter().any(|l| l == "D13"), "{filtered:?}");
    dialog_click(&mut app, &ctx, "D12");
    let details = dialog_labels(&mut app, &ctx);
    assert!(details.contains("OUTPUT · active-high") && details.contains("r2.2 (Resistor"), "{details}");
    assert!(app.canvas.clear_inspection());
    app.monitor.replay(false).unwrap();
    let replay = dialog_labels(&mut app, &ctx);
    assert!(replay.contains("Replay · Open trace") && replay.contains("Design"));
    assert_eq!(app.project, original);
}

#[test]
fn a_click_in_the_circuit_never_opens_the_inspector() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    let label = |app: &mut App| {
        app.canvas.settle_routes();
        let side = if app.panes.layout.left { 350. } else { 0. };
        let mut texts = text_shapes(frame(app, &ctx, vec![]));
        texts.find(|(s, r, _)| s == "b" && r.left() > side).unwrap().1.center()
    };
    for running in [false, true] {
        app.monitor.sample.ready = running;
        frame(&mut app, &ctx, vec![]);
        // Closed, and with another panel in its place. A run opens it once, at its start.
        for (open, section) in [(false, 1), (true, 2)] {
            (app.panes.layout.left, app.panes.section) = (open, section);
            let name = label(&mut app);
            let pin = |pin: &str| app.canvas.test_pins[pin];
            let step = (pin("r1.2").x - pin("r1.1").x) / 80.;
            let wire = pin("r1.2").lerp(pin("red.A"), 0.5);
            // A ground symbol is beside its pin, and one for 5 V stands above it.
            let ground = pin("red.K") + vec2(18., 12.) * step;
            let power = pin("uno.5V") + vec2(-15., -16.) * step;
            for at in [name, wire, ground, power] {
                click(&mut app, &ctx, at);
                frame(&mut app, &ctx, vec![]);
                assert_eq!(app.panes.layout.left, open, "{at} while running: {running}");
                assert_ne!((open, app.panes.section), (true, 1), "{at} while running: {running}");
            }
        }
    }
    // Where it is open, a click still shows the part there.
    app.monitor.sample.ready = false;
    frame(&mut app, &ctx, vec![]);
    (app.panes.layout.left, app.panes.section) = (true, 1);
    frame(&mut app, &ctx, vec![]);
    let at = label(&mut app);
    click(&mut app, &ctx, at);
    assert!(dialog_labels(&mut app, &ctx).contains("INPUT_PULLUP"));
}

#[test]
fn live_inspector_switches_views_and_preserves_contact_state_on_inspection() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    let original = app.project.clone();
    app.panes.layout.left = false;
    app.monitor.sample = embedded_lab::desktop::Sample {
        ready: true,
        outputs: 1 << 13,
        levels: (1 << 13) | (1 << 3),
        adc_mv: None,
    };
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Live") && text.contains("Undriven") && text.contains("Lit"), "{text}");
    assert_eq!(app.panes.section, 1);
    app.canvas.settle_routes();
    let label =
        text_shapes(frame(&mut app, &ctx, vec![])).find(|(s, r, _)| s == "b" && r.left() > 380.).unwrap().1;
    click(&mut app, &ctx, label.center());
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("INPUT_PULLUP") && text.contains("Open"), "{text}");
    assert!(!app.monitor.contacts.closed(3));
    dialog_click(&mut app, &ctx, "Open");
    assert!(app.monitor.contacts.closed(3));
    assert!(dialog_labels(&mut app, &ctx).contains("Closed"));
    tool_click(&mut app, &ctx, "Pause");
    assert!(dialog_labels(&mut app, &ctx).contains("Paused"));
    app.monitor.source = Some((original.clone(), named("nano")));
    assert!(dialog_labels(&mut app, &ctx).contains("Previous snapshot"));
    app.monitor.sample = Default::default();
    frame(&mut app, &ctx, vec![]);
    assert!(!app.panes.layout.left);
    assert_eq!(app.panes.section, 0);
    assert_eq!(app.project, original);
}

#[test]
fn narrow_pin_panel_keeps_values_and_live_controls_in_bounds() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    app.panes.layout.left_width = Some(180.);
    app.monitor.sample =
        embedded_lab::desktop::Sample { ready: true, adc_mv: Some([2500; 16]), levels: 0, outputs: 0 };
    for width in [840., 920.] {
        let mut render = || {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 550.))),
                    ..Default::default()
                },
                |ctx| app.layout(ctx),
            )
        };
        render();
        let shapes: Vec<_> = text_shapes(render()).collect();
        for title in ["Pin inspector", "A0", "2.50 V"] {
            let (_, r, clip) =
                shapes.iter().find(|(s, ..)| s == title).unwrap_or_else(|| panic!("Missing {title}"));
            assert!(clip.expand(1.).contains_rect(*r), "{title} {r:?} clipped at {clip:?}");
        }
        let mut right = 0.;
        for name in ["Pause", "Restart", "Reset view"] {
            let tool = ctx.read_response(Id::new(("circuit-tool", name))).unwrap();
            assert!(tool.rect.left() >= right && tool.interact_rect == tool.rect, "{name} at {width}: {tool:?}");
            right = tool.rect.right();
        }
    }
}

#[test]
fn analyzer_tab_shows_a_recorded_check() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(false).unwrap();
    dialog_click(&mut app, &ctx, "Logic analyzer");
    let shown = dialog_labels(&mut app, &ctx);
    for text in ["Recorded check", "Whole run", "D13"] {
        assert!(shown.lines().any(|line| line == text), "{text} missing from {shown}");
    }
    // The pointer reads the pulse below it, on the time axis.
    let lane = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(s, _, _)| s == "D13")
        .max_by_key(|(_, r, _)| r.top() as i32)
        .unwrap()
        .1;
    frame(&mut app, &ctx, vec![Event::PointerMoved(lane.center() + vec2(300., 0.))]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("D13 HIGH 250 ms · every 500 ms · 2 Hz"), "{shown}");
}

#[test]
fn signal_exports_are_private_exclusive_and_reject_links() {
    use crate::run::analyzer::Export;
    let (fixture, mut app, _) = desktop();
    app.monitor.replay(false).unwrap();
    let save = || {
        app.book.export_trace(Export::Csv, app.monitor.analyzer.export_job(Export::Csv)).unwrap().join().unwrap()
    };
    let dir = fixture.root().join("Signal captures");
    symlink(&fixture.0, &dir).unwrap();
    assert!(save().starts_with("Export failed"));
    assert!(!fixture.0.join("trace-01.csv").exists());
    remove_link(&dir);
    assert!(save().ends_with("trace-01.csv"));
    let first = dir.join("trace-01.csv");
    assert_private(&first);
    assert!(fs::read_to_string(&first).unwrap().contains("input SHA256"));
    fs::write(&first, b"original").unwrap();
    assert!(save().ends_with("trace-02.csv"));
    assert_eq!(fs::read(first).unwrap(), b"original");
    for n in 3..=16 {
        fs::write(dir.join(format!("trace-{n:02}.csv")), b"").unwrap();
    }
    assert!(save().ends_with("trace-17.csv"), "exports keep numbering past 16");
}

#[test]
fn inspector_tucks_plumbing_until_searched_or_expanded() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    sidebar_click(&mut app, &ctx, "Pin inspector");
    let sidebar = |app: &mut App| {
        text_shapes(frame(app, &ctx, vec![]))
            .filter(|(_, r, clip)| r.left() < 350. && clip.intersects(*r))
            .map(|(s, ..)| s)
            .collect::<Vec<_>>()
    };
    let shown = sidebar(&mut app);
    assert!(shown.iter().any(|s| s.contains("POWER & INTERNAL NETS")), "{shown:?}");
    assert!(!shown.iter().any(|s| s == "5V"), "power rails stay tucked until opened or searched: {shown:?}");
    // Searching reveals tucked-away rails immediately.
    dialog_click(&mut app, &ctx, "Find pin or part…");
    frame(&mut app, &ctx, vec![Event::Text("5V".into())]);
    assert!(sidebar(&mut app).iter().any(|s| s == "5V"));
    assert!(app.canvas.clear_inspection());
    assert!(!sidebar(&mut app).iter().any(|s| s == "5V"));
    dialog_click(&mut app, &ctx, "+ POWER & INTERNAL NETS");
    assert!(sidebar(&mut app).iter().any(|s| s == "5V"));
}

#[test]
fn live_inspector_latches_buttons_inline_without_expanding() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.monitor.sample = embedded_lab::desktop::Sample { ready: true, outputs: 1 << 13, levels: 0, adc_mv: None };
    frame(&mut app, &ctx, vec![]);
    assert!(!app.monitor.contacts.closed(2));
    dialog_click(&mut app, &ctx, "Latch");
    assert!(app.monitor.contacts.closed(2));
    dialog_click(&mut app, &ctx, "Pressed");
    assert!(!app.monitor.contacts.closed(2));
}

#[test]
fn inspector_opens_matching_captures_and_suppresses_stale_pin_links() {
    use embedded_lab::desktop::{
        Sample,
        capture::{Capture, Channel, Point, Signal},
    };
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.monitor.source = Some((app.project.clone(), app.board()));
    app.monitor.analyzer.append(Capture {
        channels: vec![Channel { pin: "D2".into(), part: "b".into(), signal: Signal::Input(2) }],
        points: vec![Point { tick: 0, sample: Sample { ready: true, ..Default::default() }, gap: false }],
        host: true,
        hz: 1_000_000,
        ..Default::default()
    });
    sidebar_click(&mut app, &ctx, "Pin inspector");
    assert!(dialog_labels(&mut app, &ctx).contains("Logic"));
    dialog_click(&mut app, &ctx, "D2");
    dialog_click(&mut app, &ctx, "Analyzer");
    assert!(app.monitor.show && app.monitor.tab == 3);
    let labels = dialog_labels(&mut app, &ctx);
    assert!(
        labels.contains("Changes between samples may be missing") && !labels.contains("No changes"),
        "{labels}"
    );
    app.monitor.source = Some((app.project.clone(), named("nano")));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(!labels.contains("Previous snapshot") && !labels.contains("Analyzer"));
}

#[test]
#[ignore = "benchmark: release mode"]
fn analyzer_full_recording_benchmark() {
    use embedded_lab::desktop::{
        Sample,
        capture::{Capture, Channel, Point, Signal},
    };
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.panes.section = 1;
    app.panes.layout.output_height = Some(452.);
    app.monitor.show = true;
    app.monitor.tab = 3;
    let channel = |pin: String, signal| Channel { pin, part: String::new(), signal };
    let digital = (2..8).map(|n| channel(format!("D{n}"), Signal::Output(n)));
    let analog = (0..2).map(|n| channel(format!("A{n}"), Signal::Analog(n)));
    let mut channels = digital.chain(analog);
    // More changes than the analyzer keeps, all of them within the 10 seconds on screen.
    const POINTS: usize = 150_000;
    let mut points = (0..POINTS + 112).map(|i| {
        let mut adc = [0; 16];
        adc[0] = (i % 5001) as u16;
        adc[1] = 5000 - adc[0];
        let sample = Sample { ready: true, outputs: 0xfc, levels: (i as u128 & 63) << 2, adc_mv: Some(adc) };
        Point { tick: i as u64 * 1_000, gap: false, sample }
    });
    app.monitor.analyzer.append(Capture {
        channels: channels.by_ref().collect(),
        backend: "Synthetic benchmark".into(),
        hz: 16_000_000,
        points: points.by_ref().take(POINTS).collect(),
        ..Default::default()
    });
    let mut timings = vec![];
    for i in 0..112 {
        let start = Instant::now();
        app.monitor.analyzer.append(Capture { points: points.by_ref().take(1).collect(), ..Default::default() });
        let out = frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(520. + (i * 3) as f32, 600.))]);
        if i == 10 {
            let labels = labels(out);
            assert!(labels.contains("A1") && labels.contains("Stopped"), "{labels}");
            continue;
        }
        std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
        if i >= 12 {
            timings.push(start.elapsed().as_micros());
        }
    }
    timings.sort_unstable();
    eprintln!("Full analyzer · 100 frames · median {} µs · p95 {} µs", timings[49], timings[94]);
}
