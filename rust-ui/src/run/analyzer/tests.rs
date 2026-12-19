use super::*;

fn fixture() -> Capture {
    Capture {
        channels: vec![("D2".into(), Signal::Output(2)), ("A0".into(), Signal::Analog(0))],
        backend: "mock".into(),
        hz: 8_000_000,
        points: [0, 2, 5, 10, 14]
            .into_iter()
            .map(|tick| Point {
                tick,
                gap: false,
                sample: Sample {
                    ready: true,
                    outputs: 4,
                    levels: if matches!(tick, 2 | 10) { 4 } else { 0 },
                    adc_mv: Some([2500; 16]),
                },
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn recorded_clock_and_duty_are_independent_of_playback() {
    for slow in [false, true] {
        let mut monitor = Monitor::default();
        monitor.replay(slow).unwrap();
        let a = &monitor.analyzer;
        assert!(a.replay && a.available() && !a.data.truncated && !a.contains("D13"));
        let (period, high) = timing(Signal::Output(13), &a.data.points).unwrap();
        let expected = a.data.hz / if slow { 1 } else { 2 };
        assert!(period.abs_diff(expected) < expected / 100 && high.abs_diff(expected / 2) < expected / 100);
        assert!(a.export_job(Export::Csv)().unwrap().contains("replay"));
    }
}

#[test]
fn edges_respect_direction_gaps_and_batch_boundaries() {
    let mut data = fixture();
    let d = Signal::Output(2);
    assert_eq!(timing(d, &data.points), Some((8, 3)));
    assert_eq!(pulse(d, &data.points[..3]), Some((true, 3)));
    assert_eq!(pulse(d, &data.points[..4]), Some((false, 5)));
    data.points[2].gap = true;
    assert_eq!(timing(d, &data.points), None);
    assert!(!edge(d, &data.points[1], &data.points[2], false));
    data.points[2].gap = false;
    data.points[2].sample.outputs = 0;
    assert_eq!(timing(d, &data.points), None);
    let mut a = Analyzer::default();
    let mut data = fixture();
    let tail = data.points.split_off(2);
    a.append(data);
    a.trigger = Some(false);
    a.append(Capture { points: tail, ..Default::default() });
    assert_eq!(a.cursors, [Some(5), None]);
    assert_eq!(a.hit, Some(5));
    assert_eq!(a.trigger, None);
    a.zoom(0.5, 0.);
    assert_eq!(a.window, Some((0, 7)));
    a.pan(2.);
    assert_eq!(a.window, Some((7, 14)));
    a.resume();
    a.prioritize("uno", &["uno/A0".into(), "mega/D2".into()].into());
    assert_eq!(a.lanes, [1]);
    a.select("D2");
    assert_eq!(a.lanes, [1, 0]);
    assert!(a.open && a.focus == 0);
}

#[test]
fn exports_preserve_adc_units_missing_values_and_time_base() {
    let mut a = Analyzer::default();
    let mut data = fixture();
    data.points[0].sample.outputs = 0;
    data.truncated = true;
    a.append(data);
    let csv = a.export_job(Export::Csv)().unwrap();
    assert!(csv.contains("incomplete") && csv.contains("tick,gap,D2,A0_mV\n0,0,,2500\n2,0,1,2500"));
    let vcd = a.export_job(Export::Vcd)().unwrap();
    assert!(vcd.ends_with("#1750000\n0s0\nb0000100111000100 s1\n"));
    assert!(vcd.contains("#0\nxs0\nb0000100111000100 s1\n#250000\n1s0"));
    a.window = Some((3, 7));
    assert!(a.export_job(Export::Csv)().unwrap().contains("held from tick 2"));
    a.data.host = true;
    a.data.hz = 1_000_000;
    a.data.points[2].gap = true;
    let csv = a.export_job(Export::Csv)().unwrap();
    assert!(csv.contains("host polls") && csv.ends_with("5,1,0,2500\n"));
    a.window = Some((3, 4));
    assert!(a.export_job(Export::Vcd)().is_err());
    a.window = None;
    assert!(a.export_job(Export::Vcd)().unwrap().contains("#2000001\n$comment capture gap $end\nxs0\nbx s1"));
}

#[test]
fn host_samples_and_failed_captures_never_show_calculated_timing() {
    let ctx = Context::default();
    let mut a = Analyzer::default();
    a.append(fixture());
    a.cursors = [Some(2), Some(10)];
    let render = |a: &mut Analyzer| {
        let frame = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| a.show(ui, false));
        });
        frame
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(render(&mut a).contains("1000000.000 Hz"));
    a.data.host = true;
    let text = render(&mut a);
    assert!(text.contains("Host samples") && !text.contains(" Hz"));
    a.data.host = false;
    a.failed = true;
    assert!(!render(&mut a).contains(" Hz"));
    a.failed = false;
    a.data.truncated = true;
    let text = render(&mut a);
    assert!(text.contains("Incomplete capture") && !text.contains(" Hz"));
}

// Exercise the production compiler, worker, collector and analyzer in one run.
// The two PORTD bits change on the same instruction boundary. At 16 MHz
// the loop is 1600 cycles with a 400-cycle D7 pulse and a one-cycle D5 pulse.
#[test]
#[ignore = "requires explicit approval for the Uno timing fixture and current offline simavr worker"]
fn uno_capture_timing() {
    use std::collections::BTreeMap;
    let mut graph: Value = serde_json::from_str(include_str!("../../../../fixtures/analog.json")).unwrap();
    graph["parts"]["R"] = json!("Resistor");
    graph["parts"]["L"] = json!("LED");
    graph["layout"]["R"] = json!([590, 310]);
    graph["layout"]["L"] = json!([750, 310]);
    graph["wires"].as_array_mut().unwrap().extend([
        json!(["uno.D5", "R.1"]),
        json!(["R.2", "L.A"]),
        json!(["L.K", "uno.GND"]),
    ]);
    let source = r#"void setup() {
        cli();
        DDRD = 0xa0;
        asm volatile(
            "1: out 11, %0\n"
            "out 11, %1\n"
            ".rept 398\n nop\n .endr\n"
            "out 11, __zero_reg__\n"
            ".rept 1197\n nop\n .endr\n"
            "rjmp 1b\n" :: "r" ((byte)0xa0), "r" ((byte)0x80));
    }
    void loop() {}"#;
    let args = json!({"source":source,"tabs":{},"simulate":true,"circuit":graph}).to_string();
    let op = Operation::default();
    let mut a = Analyzer::default();
    op.adc_controls(&BTreeMap::from([("RV1".into(), 500)]));
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| op.run(args.as_bytes()));
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut changed = false;
        while !worker.is_finished() && Instant::now() < deadline {
            if let Some(batch) = op.take_capture() {
                a.append(batch);
                if !changed && a.data.points.last().is_some_and(|p| p.tick >= 320_000) {
                    op.adc_controls(&BTreeMap::from([("RV1".into(), 1000)]));
                    changed = true;
                }
                if a.data.points.last().is_some_and(|p| p.tick >= 1_600_000) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        op.panel(1);
        let result = worker.join().unwrap();
        assert!(result["error"].is_null(), "{result}");
        if let Some(batch) = op.take_capture() {
            a.append(batch);
        }
    });
    assert!(a.available() && !a.data.host && !a.data.truncated);
    assert_eq!(a.data.hz, 16_000_000);
    let pts = &a.data.points;
    assert!(pts.last().unwrap().tick >= 1_600_000);
    assert!(pts.windows(2).all(|w| w[0].tick < w[1].tick && !w[1].gap));
    for (pin, high) in [(7, 400), (5, 1)] {
        let s = Signal::Output(pin);
        assert_eq!(timing(s, pts), Some((1600, high)));
        let edges: Vec<_> = pts
            .windows(2)
            .filter(|w| edge(s, &w[0], &w[1], true) || edge(s, &w[0], &w[1], false))
            .map(|w| w[1].tick)
            .collect();
        assert!(edges.len() > 1800);
        for w in edges.windows(3).step_by(2) {
            assert_eq!((w[1] - w[0], w[2] - w[0]), (high, 1600));
        }
        eprintln!("D{pin} · {} edges · HIGH {high} cycles · period 1600 cycles", edges.len());
    }
    for mv in [2500, 5000] {
        assert!(pts.iter().any(|p| value(Signal::Analog(0), p) == Some(mv)));
    }
    assert!(a.export_job(Export::Csv)().unwrap().contains("D5,D7,A0_mV"));
    assert!(a.export_job(Export::Vcd)().unwrap().contains("$timescale 1ps"));
}

#[test]
fn held_capture_freezes_visible_samples_and_export_until_follow() {
    let mut a = Analyzer::default();
    let mut data = fixture();
    let tail = data.points.split_off(3);
    a.append(data);
    let ctx = Context::default();
    let button = |a: &mut Analyzer, label: &str| {
        let render = |a: &mut Analyzer, events| {
            ctx.run(RawInput { events, ..Default::default() }, |ctx| {
                CentralPanel::default().show(ctx, |ui| a.show(ui, true));
            })
        };
        render(a, vec![]);
        let pos = render(a, vec![])
            .shapes
            .into_iter()
            .find_map(|s| match s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .unwrap();
        for event in crate::tests::click_events(pos) {
            render(a, vec![event]);
        }
    };
    button(&mut a, "Hold");
    let frozen = a.export_job(Export::Csv)().unwrap();
    a.append(Capture { points: tail, ..Default::default() });
    assert_eq!(a.count(), 3);
    assert_eq!(a.export_job(Export::Csv)().unwrap(), frozen);
    button(&mut a, "Follow");
    assert_eq!(a.count(), 5);
    assert!(a.export_job(Export::Csv)().unwrap().contains("14,0,0,2500"));
}

#[test]
fn last_edge_trigger_marker_fits_inside_waveform() {
    let mut a = Analyzer::default();
    a.append(fixture());
    a.find_edge(3, false);
    assert_eq!(a.hit, Some(14));
    let ctx = Context::default();
    let frame = ctx.run(
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(820., 300.))), ..Default::default() },
        |ctx| {
            CentralPanel::default().show(ctx, |ui| a.show(ui, false));
        },
    );
    let mut labels = 0;
    for s in frame.shapes {
        if let Shape::Text(t) = s.shape
            && t.galley.text() == "A"
            && t.pos.y > 60.
        {
            assert!(s.clip_rect.contains_rect(Rect::from_min_size(t.pos, t.galley.size())));
            labels += 1;
        }
    }
    assert_eq!(labels, 2);
}
