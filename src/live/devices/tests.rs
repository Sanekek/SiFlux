use super::*;
use crate::live::{clock::Clock, matrix::State};
use serde_json::json;
use siflux_avr::Chip;

/// Cycles per microsecond of an 8 MHz board.
const RATE: u64 = 8;

fn devices() -> Devices {
    let target = Target { chip: Chip::Atmega328p, clock: Clock::Mhz8 };
    let plan = json!({"inputs":{},"outputs":{},
        "devices":{"arm":{"SIG":9},"eye":{"TRIG":7,"ECHO":8,"start":100}}});
    Devices::new(target, &serde_json::from_value(plan).unwrap())
}

/// Hold a pin high from `at` for `length`, both in microseconds.
fn pulse(devices: &mut Devices, pin: u8, at: u64, length: u64) {
    devices.follow(at * RATE, 1 << pin, 0);
    // Another pin changes meanwhile.
    devices.follow((at + length / 2) * RATE, 1 << pin | 1 << 13, 0);
    devices.follow((at + length) * RATE, 0, 0);
}

#[test]
fn a_servo_turns_to_the_angle_of_its_pulses() {
    let mut all = devices();
    assert_eq!(all.readings()["arm"], Reading { signal: Signal::None, degrees: 90. });
    for (n, (length, degrees)) in
        [(544, 0.), (1008, 45.), (1472, 90.), (2400, 180.), (500, 0.), (2500, 180.)].into_iter().enumerate()
    {
        pulse(&mut all, 9, 20_000 * n as u64, length);
        // 0.4 s is enough for the whole half turn.
        (0..40).for_each(|_| all.turn(0.01));
        assert_eq!(all.readings()["arm"], Reading { signal: Signal::Good(length as f32), degrees });
    }
    // It needs time to get there.
    pulse(&mut all, 9, 200_000, 544);
    all.turn(0.12);
    assert_eq!(all.readings()["arm"].degrees, 120.);
}

#[test]
fn other_pulses_do_not_move_a_servo() {
    // analogWrite repeats every 2 ms. The rest is no servo pulse at all.
    for (second, length) in [(2_040, 1000), (20_000, 100), (20_000, 5000)] {
        let mut all = devices();
        pulse(&mut all, 9, 0, 1472);
        pulse(&mut all, 9, second, length);
        all.turn(1.);
        assert_eq!(all.readings()["arm"], Reading { signal: Signal::Bad(length as f32), degrees: 90. });
    }
}

#[test]
fn an_echo_is_as_long_as_the_way_there_and_back() {
    let mut avr = Avr::new(Chip::Atmega328p, RATE as u32 * 1_000_000, &[0xff, 0xcf]).unwrap();
    let mut all = devices();
    all.connect(&mut avr);
    // The highest time that the echo pin reached, and when.
    let mut listen = |all: &mut Devices, until: u64| {
        let mut edges = vec![];
        while avr.cycle() < until * RATE {
            let before = avr.level(Pin::new('B', 0));
            all.answer(&mut avr);
            if avr.level(Pin::new('B', 0)) != before {
                edges.push(avr.cycle() / RATE);
            }
            avr.run(&mut (), all.next(avr.cycle()).min(until * RATE)).unwrap();
        }
        edges
    };
    assert!(listen(&mut all, 1000).is_empty(), "no trigger, no echo");
    pulse(&mut all, 7, 1000, 10);
    assert_eq!(all.readings()["eye"].signal, Signal::Good(10.));
    // 100 cm take 5831 µs. A second trigger meanwhile changes nothing.
    let mut edges = listen(&mut all, 3000);
    pulse(&mut all, 7, 3000, 10);
    edges.extend(listen(&mut all, 20_000));
    assert!(matches!(edges[..], [1460, 7290..=7292]), "{edges:?}");

    pulse(&mut all, 7, 20_000, 5);
    assert_eq!(all.readings()["eye"].signal, Signal::Bad(5.));
    assert!(listen(&mut all, 60_000).is_empty(), "the trigger was too short");

    let mut positions = BTreeMap::from([("eye".into(), 80), ("RV1".into(), 500)]);
    all.place(&mut positions).unwrap();
    assert_eq!(positions, BTreeMap::from([("RV1".into(), 500)]), "the rest belongs to other parts");
    pulse(&mut all, 7, 60_000, 20);
    let edges = listen(&mut all, 90_000);
    assert!(matches!(edges[..], [60_470, 61_052..=61_054]), "10 cm: {edges:?}");

    let error = all.place(&mut BTreeMap::from([("eye".into(), 3981)])).unwrap_err().to_string();
    assert_eq!(error, "Set eye between 2 and 400 cm");
}

#[test]
fn displays_on_one_bus_only_take_what_their_cs_ends() {
    let target = Target { chip: Chip::Atmega328p, clock: Clock::Mhz16 };
    let display = |select: u8, clock: u8| json!({"CLK":clock,"CS":select,"DIN":11,"grid":"1x1"});
    let plan = json!({"inputs":{},"outputs":{},
        "devices":{"a":display(10, 13),"b":display(9, 13),"c":display(8, 7)}});
    let mut all = Devices::new(target, &serde_json::from_value(plan).unwrap());
    let (outputs, idle) = (1 << 7 | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 11 | 1 << 13, 1 << 8 | 1 << 9 | 1 << 10);
    let mut cycle = 0;
    let mut send = |all: &mut Devices, select: u8, outputs: u128, word: u16| {
        for high in [idle, idle & !(1 << select)] {
            cycle += 100;
            all.follow(cycle, high, outputs & !high);
        }
        word.to_be_bytes().into_iter().for_each(|byte| all.spi(outputs, byte));
        all.follow(cycle + 50, idle, outputs & !idle);
    };
    // Without the pins as outputs, the controller reaches nobody.
    send(&mut all, 10, outputs & !(1 << 11), 0x01ff);
    assert_eq!(all.pictures(0)["a"].text(), State::Silent.text());
    for (select, row) in [(10, 0x0181), (9, 0x0142)] {
        for word in [0x0b07, 0x0c01, row] {
            send(&mut all, select, outputs, word);
        }
    }
    let shown = all.pictures(0);
    let first = |id: &str| match &shown[id] {
        Picture::Matrix(picture) => picture.modules[0].rows[0],
        other => panic!("{other:?}"),
    };
    assert_eq!((first("a"), first("b")), (0x81, 0x42));
    assert_eq!(shown["c"].text(), "SPI sends on D11 and D13. Wire DIN and CLK there");
    assert!(all.readings().is_empty() && !all.is_empty());
}
