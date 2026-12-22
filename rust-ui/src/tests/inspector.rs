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
    dialog_click(&mut app, &ctx, "Find pin or component");
    frame(&mut app, &ctx, vec![Event::Text("GrEeN".into())]);
    let filtered = pins(&mut app);
    assert!(filtered.iter().any(|l| l == "D12") && !filtered.iter().any(|l| l == "D13"), "{filtered:?}");
    dialog_click(&mut app, &ctx, "D12");
    let details = dialog_labels(&mut app, &ctx);
    assert!(details.contains("OUTPUT · active-high") && details.contains("r2.2 · Resistor"), "{details}");
    assert!(app.canvas.clear_inspection());
    app.monitor.replay(false).unwrap();
    let replay = dialog_labels(&mut app, &ctx);
    assert!(replay.contains("Replay · Open trace") && replay.contains("Design"));
    assert_eq!(app.project, original);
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
    assert!(text.contains("Live") && text.contains("Undriven") && text.contains("HIGH"), "{text}");
    assert_eq!(app.panes.section, 1);
    app.canvas.settle_routes();
    let label =
        text_shapes(frame(&mut app, &ctx, vec![])).find(|(s, r, _)| s == "b" && r.left() > 380.).unwrap().1;
    click(&mut app, &ctx, label.center());
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("INPUT_PULLUP") && text.contains("Close"), "{text}");
    assert!(!app.monitor.contacts.closed(3));
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.monitor.contacts.closed(3));
    dialog_click(&mut app, &ctx, "Pause");
    assert!(dialog_labels(&mut app, &ctx).contains("Paused"));
    app.monitor.source = Some((original.clone(), "different".into()));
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
    for (width, reset) in [(840., "Fit"), (920., "Reset view")] {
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
        for title in ["Pin inspector", "2.500 V", "50.0%", "Wiper", "Pause", "Restart", reset, "≈ 511/1023"] {
            let (_, r, clip) =
                shapes.iter().find(|(s, ..)| s == title).unwrap_or_else(|| panic!("Missing {title}"));
            assert!(clip.expand(1.).contains_rect(*r), "{title} {r:?} clipped at {clip:?}");
        }
    }
}

#[test]
fn analyzer_tab_finds_a_replay_edge_and_measures_between_cursors() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(false).unwrap();
    dialog_click(&mut app, &ctx, "Logic analyzer");
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("REPLAY") && labels.contains("2.000 Hz") && labels.contains("HIGH"), "{labels}");
    dialog_click(&mut app, &ctx, "Rise");
    assert!(dialog_labels(&mut app, &ctx).contains("Triggered"));
    let lane = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter(|(s, _, _)| s == "D13")
        .max_by_key(|(_, r, _)| r.top() as i32)
        .unwrap()
        .1;
    click(&mut app, &ctx, lane.center() + vec2(180., 0.));
    assert!(dialog_labels(&mut app, &ctx).contains("Δ "));
    dialog_click(&mut app, &ctx, "Clear");
    assert!(!dialog_labels(&mut app, &ctx).contains("Triggered"));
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
    fs::remove_file(&dir).unwrap();
    assert!(save().ends_with("trace-01.csv"));
    let first = dir.join("trace-01.csv");
    assert_eq!(fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o600);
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
fn inspector_watch_is_board_scoped_and_persistent() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    sidebar_click(&mut app, &ctx, "Pin inspector");
    let pin = text_shapes(frame(&mut app, &ctx, vec![])).find(|(s, r, _)| s == "D2" && r.left() < 350.).unwrap().1;
    let star = pos2(app.panes.layout.left_width.unwrap() - 26., pin.center().y);
    click(&mut app, &ctx, star);
    assert!(app.panes.layout.pins.watch.contains("uno/D2"), "{:?}", app.panes.layout.pins.watch);
    dialog_click(&mut app, &ctx, "Watch");
    let pins: Vec<_> =
        text_shapes(frame(&mut app, &ctx, vec![])).filter(|(_, r, _)| r.left() < 350.).map(|(s, ..)| s).collect();
    assert!(pins.iter().any(|s| s == "D2") && !pins.iter().any(|s| s == "D3"));
    app.save_preferences().unwrap();
    app.panes.layout.pins.watch.clear();
    app.restore_preferences().unwrap();
    assert!(app.panes.layout.pins.watch.contains("uno/D2"));
}

#[test]
fn inspector_opens_matching_captures_and_suppresses_stale_pin_links() {
    use embedded_lab::desktop::{
        Sample,
        capture::{Capture, Point, Signal},
    };
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.monitor.source = Some((app.project.clone(), app.board.clone()));
    app.monitor.analyzer.append(Capture {
        channels: vec![("D2".into(), Signal::Input(2))],
        points: vec![Point { tick: 0, sample: Sample { ready: true, ..Default::default() }, gap: false }],
        host: true,
        hz: 1_000_000,
        ..Default::default()
    });
    sidebar_click(&mut app, &ctx, "Pin inspector");
    dialog_click(&mut app, &ctx, "D2");
    dialog_click(&mut app, &ctx, "Show in logic analyzer");
    assert!(app.monitor.show && app.monitor.tab == 3);
    assert!(dialog_labels(&mut app, &ctx).contains("Host samples"));
    app.monitor.source = Some((app.project.clone(), "different".into()));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("Previous snapshot") && !labels.contains("Show in logic analyzer"));
}

#[test]
#[ignore = "benchmark: release mode"]
fn analyzer_full_buffer_benchmark() {
    use embedded_lab::desktop::{
        Sample,
        capture::{Capture, LIMIT, Point, Signal},
    };
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    app.panes.section = 1;
    app.panes.layout.output_height = Some(452.);
    app.monitor.show = true;
    app.monitor.tab = 3;
    let mut channels: Vec<_> = (2..8).map(|n| (format!("D{n}"), Signal::Output(n))).collect();
    channels.extend([("A0".into(), Signal::Analog(0)), ("A1".into(), Signal::Analog(1))]);
    let mut data = Capture {
        channels,
        backend: "Synthetic benchmark".into(),
        hz: 16_000_000,
        points: (0..LIMIT)
            .map(|i| {
                let mut adc = [0; 16];
                adc[0] = (i % 5001) as u16;
                adc[1] = 5000 - adc[0];
                Point {
                    tick: i as u64 * 100,
                    gap: false,
                    sample: Sample {
                        ready: true,
                        outputs: 0xfc,
                        levels: (i as u128 & 63) << 2,
                        adc_mv: Some(adc),
                    },
                }
            })
            .collect(),
        ..Default::default()
    };
    let mut tail = data.points.split_off(LIMIT - 112).into_iter();
    app.monitor.analyzer.append(data);
    for mode in ["Growing", "Full"] {
        let mut timings = vec![];
        for i in 0..112 {
            if let Some(point) = tail.next() {
                app.monitor.analyzer.append(Capture { points: vec![point], ..Default::default() });
            }
            let start = Instant::now();
            let out = frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(520. + (i * 3) as f32, 600.))]);
            if i == 10 {
                let labels = labels(out);
                assert!(labels.contains("A1") && labels.contains("Signals  8"), "{labels}");
                continue;
            }
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
            if i >= 12 {
                timings.push(start.elapsed().as_micros());
            }
        }
        timings.sort_unstable();
        eprintln!("{mode} analyzer · 100 frames · median {} µs · p95 {} µs", timings[49], timings[94]);
    }
}

#[test]
fn narrow_analyzer_keeps_controls_and_scale_visible_with_both_sidebars() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.replay(false).unwrap();
    app.monitor.tab = 3;
    app.panes.section = 1;
    app.panes.layout.left_width = Some(302.);
    app.panes.layout.right_width = Some(319.);
    app.panes.layout.output_height = Some(272.);
    let mut render = || {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 550.))),
                ..Default::default()
            },
            |ctx| app.layout(ctx),
        )
    };
    render();
    let shapes: Vec<_> = text_shapes(render()).collect();
    for name in ["Logic analyzer", "Signals  1", "Rise", "Fall", "CSV", "VCD", "REPLAY", "0.000 s", "4.000 s"] {
        let (_, r, clip) = shapes.iter().find(|(s, _, _)| s == name).unwrap_or_else(|| panic!("missing {name}"));
        assert!(clip.expand(1.).contains_rect(*r), "{name} {r:?} outside {clip:?}");
    }
    assert!(!shapes.iter().any(|(s, ..)| s.contains("null") || s.contains("within_bounds")));
}

#[test]
fn wiring_view_keeps_analyzer_button_text_visible() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    assert!(app.wiring);
    app.monitor.replay(false).unwrap();
    app.monitor.tab = 3;
    frame(&mut app, &ctx, vec![]);
    let frame = frame(&mut app, &ctx, vec![]);
    let csv = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "CSV" => Some(t.override_text_color.unwrap_or(t.fallback_color)),
            _ => None,
        })
        .unwrap();
    assert!(csv.r() > 120 && csv.g() > 120 && csv.b() > 120, "CSV text {csv:?}");
}
