use super::*;
use crate::run::*;

/// A pin that the sketch drives from tick 0 to 14, and a steady voltage.
fn fixture() -> Capture {
    let channel = |pin: &str, part: &str, signal| Channel { pin: pin.into(), part: part.into(), signal };
    let point = |tick| Point {
        tick,
        gap: false,
        sample: Sample {
            ready: true,
            outputs: 4,
            levels: if matches!(tick, 2 | 10) { 4 } else { 0 },
            adc_mv: Some([2500; 16]),
        },
    };
    Capture {
        channels: vec![channel("A0", "RV1", Signal::Analog(0)), channel("D2", "", Signal::Output(2))],
        backend: "mock".into(),
        hz: 8_000_000,
        points: [0, 2, 5, 10, 14].map(point).to_vec(),
        ..Default::default()
    }
}

fn recorded(data: Capture) -> Analyzer {
    let mut a = Analyzer::default();
    a.append(data);
    a
}

/// Time and value of every change.
fn changes(track: &Track) -> Vec<(u64, Option<u16>)> {
    track.changes.iter().map(|change| (change.tick, change.value)).collect()
}

fn pulse(value: Option<u16>, from: Option<u64>, to: Option<u64>, period: Option<u64>) -> Pulse {
    Pulse { value, from, to, period }
}

#[test]
fn a_check_keeps_the_clock_of_the_board_at_every_playback_speed() {
    for slow in [false, true] {
        let mut monitor = Monitor::default();
        monitor.replay(slow).unwrap();
        let a = &monitor.analyzer;
        assert!(a.replay && a.available() && !a.partial && !a.contains("D13"));
        assert_eq!(a.shown(), [0]);
        let period = a.hz / if slow { 1 } else { 2 };
        let pulse = a.tracks[0].pulse(3);
        let close = |ticks: u64, expected: u64| ticks.abs_diff(expected) < expected / 100;
        assert!(close(pulse.period.unwrap(), period), "{pulse:?}");
        assert!(close(pulse.to.unwrap() - pulse.from.unwrap(), period / 2), "{pulse:?}");
        assert!(a.export_job(Export::Csv)().unwrap().contains("| recorded check |"));
    }
}

#[test]
fn signals_keep_their_changes_across_batches_and_know_what_is_missing() {
    let mut data = fixture();
    let tail = data.points.split_off(2);
    let mut a = recorded(data);
    a.append(Capture { points: tail, ..Default::default() });
    assert_eq!(changes(&a.tracks[0]), [(0, Some(2500))]);
    let d2 = &a.tracks[1];
    assert_eq!(changes(d2), [(0, Some(0)), (2, Some(1)), (5, Some(0)), (10, Some(1)), (14, Some(0))]);
    assert_eq!(d2.pulse(0), pulse(Some(0), None, Some(2), None));
    assert_eq!(d2.pulse(1), pulse(Some(1), Some(2), Some(5), Some(8)));
    assert_eq!(
        d2.pulse(3),
        pulse(Some(1), Some(10), Some(14), Some(9)),
        "the last pulse counts from the one before"
    );
    assert_eq!(d2.pulse(4), pulse(Some(0), Some(14), None, None));
    assert_eq!([0, 4, 5, 13].map(|tick| d2.value(tick)), [Some(0), Some(1), Some(0), Some(1)]);

    // Nobody knows what happened in a gap, or while the pin was an input.
    let mut data = fixture();
    data.points[2].gap = true;
    data.points[4].sample.outputs = 0;
    let a = recorded(data);
    let d2 = &a.tracks[1];
    assert_eq!(changes(d2)[1..], [(2, Some(1)), (3, None), (5, Some(0)), (10, Some(1)), (14, None)]);
    assert_eq!(d2.pulse(1), pulse(Some(1), Some(2), None, None));
    assert_eq!(d2.pulse(3), pulse(Some(0), None, Some(10), None));
    assert_eq!(d2.pulse(4), pulse(Some(1), Some(10), None, None));
}

#[test]
fn the_busiest_signal_loses_its_oldest_changes_first() {
    let mut data = fixture();
    data.channels[0] = Channel { pin: "D3".into(), part: "lamp".into(), signal: Signal::Output(3) };
    let template = data.points[0].sample;
    data.points = (0..1000_u64)
        .map(|n| {
            let levels = u128::from(n % 2) << 3 | u128::from(n / 250 % 2) << 2;
            Point { tick: n * 10, gap: false, sample: Sample { outputs: 12, levels, ..template } }
        })
        .collect();
    let mut a = recorded(data);
    a.trim(320);
    let [fast, slow] = &a.tracks[..] else { panic!("two signals") };
    assert_eq!(changes(slow), [(0, Some(0)), (2500, Some(1)), (5000, Some(0)), (7500, Some(1))]);
    assert!((296..=316).contains(&fast.changes.len()), "{}", fast.changes.len());
    // Its last pulses are complete, and what came before is unknown instead of LOW.
    let last = fast.changes.len() - 1;
    assert_eq!(fast.pulse(last - 1), pulse(Some(0), Some(9980), Some(9990), Some(20)));
    assert_eq!(fast.pulse(0).from, None);
    assert_eq!(fast.value(100), None);
    assert!(a.export_job(Export::Csv)().unwrap().contains("\n0,,0\n"));
}

#[test]
fn many_busy_signals_lose_as_much_as_each_other() {
    let signal = |n: u8| Channel { pin: format!("D{n}"), part: String::new(), signal: Signal::Output(n) };
    let template = fixture().points[0].sample;
    let points = (0..1000_u64).map(|n| {
        let sample = Sample { outputs: !0, levels: u128::from(n % 2) * u128::MAX, ..template };
        Point { tick: n * 10, gap: false, sample }
    });
    let mut a =
        recorded(Capture { channels: (0..40).map(signal).collect(), points: points.collect(), ..fixture() });
    a.trim(1600);
    let kept: Vec<_> = a.tracks.iter().map(|track| track.changes.len()).collect();
    assert!(kept.iter().sum::<usize>() <= 1600 && kept.iter().all(|kept| (20..=80).contains(kept)), "{kept:?}");
    assert!(a.tracks.iter().all(|track| track.value(a.now) == Some(1)));
}

#[test]
fn signals_that_never_changed_wait_until_someone_asks_for_them() {
    let mut a = recorded(fixture());
    assert_eq!(a.shown(), [1]);
    a.select("A0");
    assert!(a.open && a.shown() == [0, 1]);
    a.set_shown(1, false);
    assert_eq!(a.shown(), [0]);
    // The next run looks the same.
    a.restart();
    assert!(!a.available());
    a.append(fixture());
    assert_eq!(a.shown(), [0]);
    a.prioritize("uno", &["uno/D2".into(), "mega/A0".into()].into());
    assert_eq!(a.tracks[0].channel.pin, "D2");
    assert_eq!(a.shown(), [1]);
    // Back to what the analyzer would show leaves no choice behind.
    a.set_shown(0, true);
    a.set_shown(1, false);
    assert!(a.choice.is_empty());
}

#[test]
fn exports_name_units_missing_values_and_the_time_base() {
    let mut data = fixture();
    data.points[0].sample.outputs = 0;
    let mut a = recorded(data);
    a.view.fit();
    a.select("A0");
    let csv = a.export_job(Export::Csv)().unwrap();
    assert!(csv.contains("| virtual time |") && csv.contains("ticks 0..14 | display window"), "{csv}");
    assert!(csv.ends_with("\ntick,A0_mV,D2\n0,2500,\n2,2500,1\n5,2500,0\n10,2500,1\n14,2500,0\n"), "{csv}");
    let vcd = a.export_job(Export::Vcd)().unwrap();
    assert!(vcd.contains("$var wire 16 s0 A0_mV $end\n$var wire 1 s1 D2 $end\n"), "{vcd}");
    assert!(vcd.contains("\n#0\nb0000100111000100 s0\nxs1\n#250000\n1s1\n#625000\n0s1\n"), "{vcd}");
    assert!(vcd.ends_with("\n#1750000\n0s1\n"), "{vcd}");

    a.failed = true;
    assert!(a.export_job(Export::Csv)().unwrap().contains("| incomplete |"));

    let mut data = fixture();
    (data.host, data.hz) = (true, 1_000_000);
    data.points[2].gap = true;
    let mut a = recorded(data);
    let csv = a.export_job(Export::Csv)().unwrap();
    assert!(csv.contains("host polls") && csv.contains("\n2,1\n3,\n5,0\n"), "{csv}");
    assert!(a.export_job(Export::Vcd)().unwrap().contains("#3000000\nxs0\n#5000000\n0s0"));
    a.set_shown(1, false);
    let error = a.export_job(Export::Csv)().unwrap_err().to_string();
    assert_eq!(error, "Show a signal in the logic analyzer first");
}

// Exercise the production compiler, simulator, recorder and analyzer in one run.
// The two PORTD bits change on the same instruction boundary. At 16 MHz
// the loop is 1600 cycles with a 400-cycle D7 pulse and a one-cycle D5 pulse.
#[test]
#[ignore = "simulator avr: capture timing"]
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
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut changed = false;
        while !worker.is_finished() && Instant::now() < deadline {
            if let Some(batch) = op.take_capture() {
                a.append(batch);
                if !changed && a.now >= 320_000 {
                    op.adc_controls(&BTreeMap::from([("RV1".into(), 1000)]));
                    changed = true;
                }
                if a.now >= 1_600_000 {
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
    assert!(a.available() && !a.host && a.hz == 16_000_000 && a.now >= 1_600_000);
    let track = |a: &Analyzer, pin: &str| a.tracks.iter().position(|track| track.channel.pin == pin).unwrap();
    for (pin, high) in [("D7", 400), ("D5", 1)] {
        let track = &a.tracks[track(&a, pin)];
        assert!(track.changes.iter().skip(1).all(|change| change.value.is_some()), "nothing is missing");
        let edges: Vec<_> = (0..track.changes.len()).filter_map(|i| track.edge(i)).collect();
        assert!(edges.len() > 1800);
        for edges in edges.windows(3).step_by(2) {
            assert_eq!((edges[1] - edges[0], edges[2] - edges[0]), (high, 1600));
        }
        let last = track.changes.iter().rposition(|change| change.value == Some(1)).unwrap() - 2;
        let pulse = track.pulse(last);
        assert_eq!((pulse.to.unwrap() - pulse.from.unwrap(), pulse.period), (high, Some(1600)));
        eprintln!("{pin} · {} edges · HIGH {high} cycles · period 1600 cycles", edges.len());
    }
    let voltages = &a.tracks[track(&a, "A0")];
    for mv in [2500, 5000] {
        assert!(voltages.changes.iter().any(|change| change.value == Some(mv)));
    }
    a.view.fit();
    assert!(a.export_job(Export::Csv)().unwrap().contains("\ntick,A0_mV,D5,D7\n"));
    assert!(a.export_job(Export::Vcd)().unwrap().contains("$timescale 1ps"));
}
