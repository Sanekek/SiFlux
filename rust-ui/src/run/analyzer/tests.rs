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
