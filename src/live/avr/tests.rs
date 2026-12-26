//! Small hand-assembled programs, so this needs no compiler and runs on every system.
use super::*;
use crate::{
    Verdict,
    desktop::capture::{Capture, Signal},
    live::clock::Clock,
};
use serde_json::json;
use siflux_avr::Chip;

const UNO: Target = Target { chip: Chip::Atmega328p, clock: Clock::Mhz16 };
const HZ: u64 = 16_000_000;

// I/O addresses of the ATmega328P.
const DDRB: u16 = 4;
const PORTB: u16 = 5;
const DDRC: u16 = 7;
const PIND: u16 = 9;
const DDRD: u16 = 10;
const PORTD: u16 = 11;
const ADCSRA: u16 = 0x7a;
const ADMUX: u16 = 0x7c;
const UCSR0A: u16 = 0xc0;
const UCSR0B: u16 = 0xc1;
const UDR0: u16 = 0xc6;

const fn sbi(io: u16, bit: u16) -> u16 {
    0x9a00 | io << 3 | bit
}
const fn cbi(io: u16, bit: u16) -> u16 {
    0x9800 | io << 3 | bit
}
/// Skip the next instruction if the bit is set.
const fn sbis(io: u16, bit: u16) -> u16 {
    0x9b00 | io << 3 | bit
}
/// Skip the next instruction if the bit is clear.
const fn sbic(io: u16, bit: u16) -> u16 {
    0x9900 | io << 3 | bit
}
/// Skip the next instruction if a bit of r16 is set.
const fn sbrs(bit: u16) -> u16 {
    0xff00 | bit
}
const fn rjmp(words: i16) -> u16 {
    0xc000 | words as u16 & 0xfff
}
/// Put a value in r16.
const fn ldi(value: u16) -> u16 {
    0xe000 | (value & 0xf0) << 4 | value & 0xf
}
/// The first word of a load or store of r16. The address follows.
const LDS: u16 = 0x9100;
const STS: u16 = 0x9300;
const STAY: u16 = rjmp(-1);
/// Count r16 down to zero, three cycles a step. Zero counts as 256.
const COUNT: [u16; 2] = [0x950a, 0xf7f1];

fn flash(parts: &[&[u16]]) -> Vec<u8> {
    parts.concat().iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The LED on pin 13 shines while D2 is low.
const FOLLOW: &[u16] = &[sbi(DDRB, 5), sbis(PIND, 2), sbi(PORTB, 5), sbic(PIND, 2), cbi(PORTB, 5), rjmp(-5)];

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn panel(value: serde_json::Value) -> Panel {
    serde_json::from_value(value).unwrap()
}

fn button_panel(active_high: bool, pull: bool) -> Panel {
    panel(
        json!({"inputs":{"sw":{"pin":2,"toggle":false,"pull":pull,"active_high":active_high}},"outputs":{"led":13}}),
    )
}

fn session<'a>(control: &'a Control, plan: &'a Panel) -> Session<'a> {
    Session { control, board: "uno", target: UNO, plan, feed: None, deadline: soon() }
}

/// Why a run stops by itself.
fn failure(plan: &Panel, code: &[u8]) -> String {
    let control = Control::default();
    let mut recorder = Recorder::new(&control, plan, "test", "uno", Some(HZ)).unwrap();
    session(&control, plan).run(code, None, &mut recorder).unwrap_err().to_string()
}

/// Sets the closed contacts, each time until the watched pins have the high levels that belong to
/// them. The run lasts long enough for mistakes that only count after a while, such as a floating
/// input. Returns what was recorded.
fn play(plan: &Panel, code: &[u8], watched: u128, steps: &[(u128, u128)]) -> Capture {
    let control = Control::default();
    control.panel.lock().unwrap().0 = steps[0].0 << 2;
    thread::scope(|scope| {
        let run = scope.spawn(|| {
            let mut recorder = Recorder::new(&control, plan, "test", "uno", Some(HZ)).unwrap();
            session(&control, plan).run(code, None, &mut recorder).map_err(|e| e.to_string())
        });
        for &(closed, high) in steps {
            control.panel.lock().unwrap().0 = closed << 2;
            wait("the levels", || {
                let sample = control.panel.lock().unwrap().1;
                run.is_finished() || sample.ready && sample.levels & watched == high
            });
        }
        wait("a fifth of a simulated second", || {
            run.is_finished()
                || control.capture.lock().unwrap().points.last().is_some_and(|point| point.tick >= HZ / 5)
        });
        control.panel.lock().unwrap().0 = 1;
        run.join().unwrap().unwrap();
    });
    control.capture.into_inner().unwrap()
}

#[test]
fn pin_maps_match_the_editor() {
    for board in crate::boards::fixed() {
        let Some(target) = Target::for_profile(board.id) else {
            assert!(crate::design::gpio_count(board.id).is_none());
            continue;
        };
        let pins: Vec<_> = Pin::list(target.pins()).collect();
        assert_eq!(Some(pins.len() as u8), crate::design::gpio_count(board.id), "{}", board.id);
        assert_eq!(
            pins.iter().map(ToString::to_string).collect::<std::collections::BTreeSet<_>>().len(),
            pins.len()
        );
        assert_eq!(pins[13], target.d13(), "{}", board.id);
        assert!(target.channels().len() >= adc_pins(board.id).len());
    }
}

#[test]
fn a_check_sees_every_edge_and_the_serial_text() {
    let quiet = flash(&[&[ldi(8), STS, UCSR0B, ldi(b'A' as u16), STS, UDR0, sbi(DDRB, 5), sbi(PORTB, 5), STAY]]);
    let seen = observe(&Control::default(), UNO, &quiet, soon()).unwrap();
    let edges: Vec<_> = seen.trace.events.iter().map(|e| (e.cycle, e.output, e.high)).collect();
    assert_eq!(edges, [(0, Some(false), false), (8, Some(true), false), (10, Some(true), true)]);
    assert_eq!((seen.trace.end_exclusive, seen.trace.truncated), (4 * HZ, false));
    assert_eq!((seen.uart.as_slice(), seen.sent), (b"A".as_slice(), 1));
    assert!(seen.unmodeled.is_empty());
    assert_eq!(crate::score(&seen.trace).verdict, Verdict::Fail);
}

#[test]
fn a_check_with_too_many_edges_is_inconclusive() {
    let fast = flash(&[&[sbi(DDRB, 5), sbi(PORTB, 5), cbi(PORTB, 5), rjmp(-3)]]);
    let seen = observe(&Control::default(), UNO, &fast, soon()).unwrap();
    assert!(seen.trace.truncated && seen.trace.events.len() == MAX_EVENTS);
    assert!(seen.trace.end_exclusive > seen.trace.events.last().unwrap().cycle && seen.trace.end_exclusive < HZ);
    assert_eq!(crate::score(&seen.trace).verdict, Verdict::Inconclusive);
}

#[test]
fn checks_stop_on_cancel_deadline_and_crash() {
    let idle = flash(&[&[STAY]]);
    let control = Control::default();
    let late = observe(&control, UNO, &idle, Instant::now()).err().unwrap();
    assert!(late.to_string().contains("deadline"), "{late}");
    control.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
    let cancelled = observe(&control, UNO, &idle, soon()).err().unwrap();
    assert!(cancelled.to_string().contains("cancelled"), "{cancelled}");
    // A sketch that runs into the empty flash behind it.
    let lost = observe(&Control::default(), UNO, &flash(&[&[ldi(0)]]), soon()).err().unwrap();
    assert!(lost.to_string().starts_with("The sketch crashed. "), "{lost}");
    assert!(observe(&Control::default(), UNO, &[], soon()).is_err());
}

#[test]
fn the_button_kit_judges_the_answer_of_the_led() {
    let schedule = circuit::example().schedule().unwrap();
    let judge = |code: &[u8]| {
        let (capture, _) = button(&Control::default(), UNO, code, &schedule, soon()).unwrap();
        capture.evaluate(&schedule).unwrap().1
    };
    let pass = judge(&flash(&[FOLLOW]));
    assert_eq!((&pass["verdict"], &pass["reason"]), (&json!("pass"), &json!("button_followed")), "{pass}");
    assert!(pass["response_cycles"].as_array().unwrap().iter().all(|c| c.as_u64().unwrap() < 20), "{pass}");
    assert_eq!(judge(&flash(&[&[sbi(DDRB, 5), STAY]]))["reason"], "D13_response");
    assert_eq!(judge(&flash(&[&[sbi(DDRD, 2)], FOLLOW]))["reason"], "conflicting_D2_direction");
}

#[test]
fn a_press_and_its_answer_are_recorded_to_the_cycle() {
    let (d2, led) = (1 << 2, 1 << 13);
    for active_high in [false, true] {
        let pull = if active_high { cbi(PORTD, 2) } else { sbi(PORTD, 2) };
        let (open, closed) = if active_high { (led, d2) } else { (d2, led) };
        let steps = [(0, open), (d2, closed), (0, open)];
        let capture = play(&button_panel(active_high, active_high), &flash(&[&[pull], FOLLOW]), d2 | led, &steps);
        assert!(!capture.host && capture.hz == HZ);
        assert!(capture.points.windows(2).all(|p| p[0].tick < p[1].tick));
        assert_eq!(capture.points[0].tick, 0);
        // The last two changes are the press and the release. The sketch needs a few cycles to answer.
        let edges = |pin: u128| -> Vec<u64> {
            let changed =
                capture.points.windows(2).filter(|p| (p[0].sample.levels ^ p[1].sample.levels) & pin != 0);
            let edges: Vec<_> = changed.map(|p| p[1].tick).collect();
            edges[edges.len() - 2..].to_vec()
        };
        for (contact, answer) in edges(d2).into_iter().zip(edges(led)) {
            assert!((1..20).contains(&(answer - contact)), "{contact} {answer}");
        }
        assert_eq!(capture.channels[0].signal, Signal::Input(2));
    }
}

#[test]
fn a_sensor_drives_its_pin_against_the_internal_pull_up() {
    let (d2, led) = (1 << 2, 1 << 13);
    for (high, start) in [(false, false), (false, true), (true, false), (true, true)] {
        let sensor = panel(json!({"outputs":{"led":13},"inputs":{"sw":{"pin":2,"toggle":true,"pull":true,
            "driven":true,"active_high":high}}}));
        // A sensor drives the pin, so the internal pull-up cannot fight a pull-down resistor.
        let pull = if start { sbi(PORTD, 2) } else { cbi(PORTD, 2) };
        let step = |closed: bool| (if closed { d2 } else { 0 }, if closed == high { d2 } else { led });
        play(&sensor, &flash(&[&[pull], FOLLOW]), d2 | led, &[step(start), step(!start), step(start)]);
    }
}

#[test]
fn wiring_mistakes_stop_the_run_with_a_reason() {
    let pulled = button_panel(false, false);
    let serial = panel(json!({"inputs":{},"outputs":{"led":1}}));
    let analog = panel(json!({"inputs":{},"outputs":{},
        "adc":{"mask":1,"reference_mv":5000,"ids":[],"controls":{},"nets":[]}}));
    for (plan, code, reason) in [
        (&pulled, &[sbi(DDRD, 2), STAY][..], "Driver conflict on D2"),
        (&pulled, &[STAY], "Floating input on D2"),
        (&button_panel(true, true), &[sbi(PORTD, 2), STAY], "Opposing pulls on D2"),
        (&serial, &[ldi(8), STS, UCSR0B, STAY], "UART enabled on a wired pin. Serial uses D1"),
        (&analog, &[sbi(DDRC, 0), STAY], "D14 is wired as an analog input"),
        (
            &analog,
            &[ldi(0x43), STS, ADMUX, ldi(0xc7), STS, ADCSRA, STAY],
            "A3 has no wire. Wired analog inputs: A0.",
        ),
    ] {
        let error = failure(plan, &flash(&[code]));
        assert!(error.contains(reason), "{reason}: {error}");
    }
    // The pull-up may come late, but not for long.
    let mut late = vec![ldi(0); 100];
    late.extend([sbi(PORTD, 2), STAY]);
    play(&pulled, &flash(&[&late]), 1 << 2, &[(0, 1 << 2)]);
}

/// Do something in the running session until it works.
fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_live_run_follows_the_panel_in_real_time_and_echoes_serial() {
    // Echo: wait for a byte, send it back.
    let echo: &[u16] = &[ldi(0x18), STS, UCSR0B, LDS, UCSR0A, sbrs(7), rjmp(-4), LDS, UDR0, STS, UDR0, rjmp(-9)];
    let plan = Panel::default();
    let control = Control::default();
    let code = flash(&[echo]);
    thread::scope(|scope| {
        let run = scope.spawn(|| {
            let mut recorder = Recorder::new(&control, &plan, "test", "uno", Some(HZ)).unwrap();
            session(&control, &plan).run(&code, None, &mut recorder).map_err(|e| e.to_string())
        });
        wait("the receiver", || matches!(*control.uart_input.lock().unwrap(), UartInput::Ready));
        for text in [b"hello".as_slice(), b"\r\n"] {
            wait("a free slot", || matches!(*control.uart_input.lock().unwrap(), UartInput::Ready));
            *control.uart_input.lock().unwrap() = UartInput::Queued(text.to_vec());
        }
        wait("the echo", || control.uart.lock().unwrap().1 == b"hello\r\n");
        control.panel.lock().unwrap().0 = 1;
        run.join().unwrap().unwrap();
    });
    assert_eq!(control.uart.lock().unwrap().0, 7);
    // The line carries the time of the simulation, which keeps next to real time.
    let ends = control.line_ends.lock().unwrap().take();
    assert!(matches!(ends[..], [(7, 1..20_000_000)]), "{ends:?}");
    assert!(control.unmodeled.lock().unwrap().is_empty());

    let plan = button_panel(false, false);
    let control = Control::default();
    let code = flash(&[&[sbi(PORTD, 2)], FOLLOW]);
    let start = Instant::now();
    let sample = |mask: u128| {
        let panel = control.panel.lock().unwrap();
        panel.1.ready.then_some(panel.1.levels & mask)
    };
    thread::scope(|scope| {
        let run = scope.spawn(|| {
            let mut recorder = Recorder::new(&control, &plan, "test", "uno", Some(HZ)).unwrap();
            session(&control, &plan).run(&code, None, &mut recorder).map_err(|e| e.to_string())
        });
        let (d2, led) = (1 << 2, 1 << 13);
        for (command, levels) in [(0, d2), (d2 << 2, led), (0, d2)] {
            control.panel.lock().unwrap().0 = command;
            wait("the LED", || sample(d2 | led) == Some(levels));
        }
        // Nothing changes while the run is paused.
        control.panel.lock().unwrap().0 = 2 | d2 << 2;
        thread::sleep(Duration::from_millis(100));
        assert_eq!(sample(d2 | led), Some(d2));
        control.panel.lock().unwrap().0 = 1;
        run.join().unwrap().unwrap();
    });
    let last = control.capture.lock().unwrap().points.last().unwrap().tick;
    let real = start.elapsed().as_secs_f64();
    assert!(last as f64 / HZ as f64 <= real, "{last} cycles in {real} s");
}

#[test]
fn a_debugged_run_stops_steps_and_shows_the_crash() {
    use crate::live::debug::{
        Command, Reason,
        tests::{UNO as ELF, at, flash},
    };
    let plan = panel(
        json!({"inputs":{"sw":{"pin":2,"toggle":true,"pull":true,"active_high":true}},"outputs":{"led":13}}),
    );
    let code = flash(ELF);
    let start = |control: &Control, seconds: f32| {
        let mut recorder = Recorder::new(control, &plan, "test", "uno", Some(HZ)).unwrap();
        let deadline = Instant::now() + Duration::from_secs_f32(seconds);
        let session = Session { deadline, ..session(control, &plan) };
        session.run(&code, Some(ELF), &mut recorder).map_err(|e| e.to_string())
    };
    let line = |control: &Control| {
        let stop = control.debug.state().stop.clone()?;
        Some((stop.reason, stop.frames.iter().find_map(|f| f.position.clone())?))
    };

    /// Ends a stopped run if the test fails.
    struct End<'a>(&'a Control);
    impl Drop for End<'_> {
        fn drop(&mut self) {
            self.0.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            self.0.debug.wake();
        }
    }

    let control = Control::default();
    control.debug.set_breakpoints([at("PORTB =")].into());
    thread::scope(|scope| {
        let run = scope.spawn(|| start(&control, 1.0));
        let _end = End(&control);
        wait("the breakpoint", || line(&control) == Some((Reason::Breakpoint, at("PORTB ="))));
        assert!(!control.capture.lock().unwrap().points.is_empty(), "the recording leads up to the stop");
        // The time limit of a run does not count while it is stopped.
        thread::sleep(Duration::from_millis(1100));
        control.debug.command(Command::Over);
        wait("the next line", || line(&control) == Some((Reason::Step, at("if (PIND"))));
        control.debug.set_breakpoints(Default::default());
        control.debug.command(Command::Continue);
        wait("the sketch to run", || line(&control).is_none());
        control.debug.command(Command::Pause);
        wait("the pause", || line(&control).is_some_and(|(reason, _)| reason == Reason::Pause));
        // Stop the run from there.
        control.panel.lock().unwrap().0 = 1;
        control.debug.wake();
        run.join().unwrap().unwrap();
    });

    // A crash is the result of the run, whether the person resumes or stops it.
    for resume in [true, false] {
        let control = Control::default();
        control.panel.lock().unwrap().0 = 1 << 4;
        thread::scope(|scope| {
            let run = scope.spawn(|| start(&control, 60.0));
            let _end = End(&control);
            let crashed = |reason: &Reason| matches!(reason, Reason::Crash(_));
            wait("the crash", || line(&control).is_some_and(|(reason, _)| crashed(&reason)));
            assert!(!run.is_finished());
            if resume {
                control.debug.command(Command::Continue);
            } else {
                control.panel.lock().unwrap().0 = 1;
                control.debug.wake();
            }
            let error = run.join().unwrap().unwrap_err();
            assert!(error.starts_with("The sketch crashed."), "{error}");
        });
    }
}

#[test]
fn voltages_follow_the_controls() {
    let graph: serde_json::Value = serde_json::from_str(include_str!("../../../fixtures/analog.json")).unwrap();
    let checked = crate::design::describe(graph.to_string().as_bytes()).unwrap();
    let plan = panel(checked["interactive"].clone());
    let config = plan.adc.as_ref().unwrap();
    // Send the upper eight bits of every conversion of A0.
    let code = flash(&[&[
        ldi(8),
        STS,
        UCSR0B,
        ldi(0x60),
        STS,
        ADMUX,
        ldi(0xc7),
        STS,
        ADCSRA,
        LDS,
        ADCSRA,
        sbrs(6),
        rjmp(1),
        rjmp(-5),
        LDS,
        0x79,
        STS,
        UDR0,
        rjmp(-13),
    ]]);
    let control = Control::default();
    thread::scope(|scope| {
        let run = scope.spawn(|| {
            let feed = Some((config, Feed::new(&graph, config).unwrap()));
            let mut recorder = Recorder::new(&control, &plan, "test", "uno", Some(HZ)).unwrap();
            let session = Session { feed, ..session(&control, &plan) };
            session.run(&code, None, &mut recorder).map_err(|e| e.to_string())
        });
        for (wiper, code, mv) in [(500, 128, 2500), (1000, 255, 5000), (0, 0, 0)] {
            control.adc.lock().unwrap().insert("RV1".into(), wiper);
            wait("the voltage", || control.uart.lock().unwrap().1.last() == Some(&code));
            wait("the sample", || control.panel.lock().unwrap().1.adc_mv.is_some_and(|v| v[0] == mv));
        }
        control.panel.lock().unwrap().0 = 1;
        run.join().unwrap().unwrap();
    });
    let capture = control.capture.lock().unwrap();
    assert!(capture.points.windows(2).all(|p| p[0].tick < p[1].tick));
    assert!(capture.points.iter().any(|p| p.sample.adc_mv.is_some_and(|v| v[0] == 5000)));
    assert_eq!((&*capture.channels[0].pin, &*capture.channels[0].part), ("A0", "RV1"));
}

/// Wait for 771 cycles times `n`.
fn long(n: u16) -> Vec<u16> {
    // Count r17 down around the loop of r16.
    [&[ldi(n) | 1 << 4, ldi(0)], &COUNT[..], &[0x951a, 0xf7d9]].concat()
}

#[test]
fn a_servo_and_a_distance_sensor_follow_the_pins() {
    let plan = panel(json!({"inputs":{},"outputs":{},
        "devices":{"arm":{"SIG":6},"eye":{"TRIG":7,"ECHO":8,"start":100}}}));
    // A servo pulse of about 1.4 ms and a trigger of 13 µs, every 26 ms.
    let mut code = [vec![sbi(DDRD, 6), sbi(DDRD, 7), sbi(PORTD, 6)], long(30), vec![cbi(PORTD, 6)]].concat();
    code.extend([sbi(PORTD, 7), ldi(70), COUNT[0], COUNT[1], cbi(PORTD, 7)]);
    code.extend([long(255), long(255)].concat());
    code.push(rjmp(1 - code.len() as i16));
    let code = flash(&[&code]);

    let control = Control::default();
    let run = |control: &Control| {
        let mut recorder = Recorder::new(control, &plan, "test", "uno", Some(HZ)).unwrap();
        session(control, &plan).run(&code, None, &mut recorder).map_err(|e| e.to_string())
    };
    thread::scope(|scope| {
        let task = scope.spawn(|| run(&control));
        let reading = |id: &str| control.readings.lock().unwrap().get(id).copied().unwrap_or_default();
        wait("the servo", || matches!(reading("arm").signal, crate::desktop::Signal::Good(_)));
        wait("the arm", || (reading("arm").degrees - 87.4).abs() < 0.2);
        wait("the trigger", || matches!(reading("eye").signal, crate::desktop::Signal::Good(us) if us < 14.));
        // As far as the sensor reaches.
        control.adc.lock().unwrap().insert("eye".into(), 3980);
        let since = control.capture.lock().unwrap().points.len();
        wait("more echoes", || control.capture.lock().unwrap().points.len() > since + 60);
        control.panel.lock().unwrap().0 = 1;
        task.join().unwrap().unwrap();
    });
    let capture = control.capture.lock().unwrap();
    let pins: Vec<_> = capture.channels.iter().map(|c| (&*c.pin, &*c.part, c.signal)).collect();
    assert_eq!(
        pins,
        [
            ("D8", "eye ECHO", Signal::Input(8)),
            ("D6", "arm", Signal::Output(6)),
            ("D7", "eye TRIG", Signal::Output(7))
        ]
    );
    // When a pin rose and how long it stayed high, in microseconds.
    let pulses = |pin: u8| {
        let mut rose = None;
        let mut pulses = vec![];
        for point in &capture.points {
            match (point.sample.levels >> pin & 1 != 0, rose) {
                (true, None) => rose = Some(point.tick),
                (false, Some(tick)) => {
                    pulses.push((tick as f64 / 16., (point.tick - tick) as f64 / 16.));
                    rose = None;
                }
                _ => (),
            }
        }
        pulses
    };
    let (triggers, echoes) = (pulses(7), pulses(8));
    assert!(echoes.len() >= 2);
    for ((trigger, width), (echo, _)) in triggers.iter().zip(&echoes) {
        let delay = echo - trigger - width;
        assert!((450. ..451.).contains(&delay), "{delay}");
    }
    let lengths = |echo: &(f64, f64)| [5830.9, 23323.6].iter().position(|us| (echo.1 - us).abs() < 0.5);
    let distances: Vec<_> = echoes.iter().map(lengths).collect();
    assert!(distances.first() == Some(&Some(0)) && distances.last() == Some(&Some(1)), "{echoes:?}");
    assert!(distances.is_sorted() && !distances.contains(&None), "{echoes:?}");

    let control = Control::default();
    control.adc.lock().unwrap().insert("eye".into(), 5000);
    assert_eq!(run(&control).unwrap_err(), "Set eye between 2 and 400 cm");
}

#[test]
fn an_echo_pin_must_stay_an_input() {
    let plan = panel(json!({"inputs":{},"outputs":{},"devices":{"eye":{"TRIG":7,"ECHO":8,"start":100}}}));
    let error = failure(&plan, &flash(&[&[sbi(DDRB, 0), STAY]]));
    assert!(error.starts_with("Driver conflict on D8."), "{error}");
}

#[test]
fn unmodeled_features_are_named() {
    // CLKPR slows the clock, which the simulator ignores.
    let code = flash(&[&[ldi(0x80), STS, 0x61, ldi(1), STS, 0x61, STAY]]);
    let seen = observe(&Control::default(), UNO, &code, soon()).unwrap();
    assert_eq!(seen.unmodeled, ["Changing the CPU clock with CLKPR"]);
}
