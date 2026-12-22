//! Periods, duties and flags from the timer chapters of the datasheets.
use super::*;

/// The steady period and high time of a pin, both in cycles.
fn wave(chip: Chip, registers: &[(u16, u8)], pin: Pin, cycles: u64) -> (u64, u64) {
    let program = [set(registers), vec![HALT]].concat();
    let (mut avr, mut log) = (load(chip, &program), Log::default());
    avr.run(&mut log, cycles).unwrap();
    let edges = log.edges(pin);
    let rises: Vec<u64> = edges.iter().filter(|e| e.1).map(|e| e.0).collect();
    assert!(rises.len() > 3, "{edges:?}");
    // The first periods may still use the compare values from before.
    let (first, second) = (rises[rises.len() - 2], rises[rises.len() - 1]);
    let fall = edges.iter().find(|e| !e.1 && e.0 > first).unwrap().0;
    (second - first, fall - first)
}

const B: u16 = 0x24;
const C: u16 = 0x27;
const D: u16 = 0x2a;
const UNO: Chip = Chip::Atmega328p;

#[test]
fn fast_pwm_is_high_for_one_tick_more_than_the_compare_value() {
    // analogWrite(6, 99): 976.56 Hz, 100 of 256 ticks.
    let registers = [(D, 0xff), (0x47, 99), (0x44, 0x83), (0x45, 3)];
    assert_eq!(wave(UNO, &registers, Pin::new('D', 6), 200_000), (256 * 64, 100 * 64));
    // Inverted, on channel B.
    let registers = [(D, 0xff), (0x48, 99), (0x44, 0x33), (0x45, 3)];
    assert_eq!(wave(UNO, &registers, Pin::new('D', 5), 200_000), (256 * 64, 156 * 64));
    // The smallest value still gives a spike of one tick.
    let registers = [(D, 0xff), (0x47, 0), (0x44, 0x83), (0x45, 1)];
    assert_eq!(wave(UNO, &registers, Pin::new('D', 6), 3000), (256, 1));
}

#[test]
fn the_highest_compare_value_keeps_the_pin_high() {
    for control in [0x83, 0x81] {
        let (avr, log) =
            run(&[set(&[(D, 0xff), (0x47, 255), (0x44, control), (0x45, 1)]), vec![HALT]].concat(), 5000);
        let edges = log.edges(Pin::new('D', 6));
        assert!(avr.level(Pin::new('D', 6)) && edges.len() == 1, "{control:x} {edges:?}");
    }
}

#[test]
fn phase_correct_pwm_counts_up_and_down() {
    // analogWrite(9, 100) as the Arduino core sets it up: 490.2 Hz.
    let registers = [(B, 0xff), (0x81, 3), (0x80, 0x81), (0x88, 100)];
    assert_eq!(wave(UNO, &registers, Pin::new('B', 1), 300_000), (510 * 64, 200 * 64));
    // Phase and frequency correct with the top in ICR1, 20 kHz without a prescaler.
    let registers =
        [(B, 0xff), (0x80, 0x20), (0x81, 0x10), (0x87, 1), (0x86, 0x90), (0x8b, 0), (0x8a, 100), (0x81, 0x11)];
    assert_eq!(wave(UNO, &registers, Pin::new('B', 2), 5000), (800, 200));
}

#[test]
fn a_servo_signal_has_the_right_period_and_pulse() {
    // Fast PWM with top ICR1 = 39999 at 2 MHz: 20 ms, and OCR1A = 2999 for 1.5 ms.
    let registers =
        [(B, 0xff), (0x80, 0x82), (0x81, 0x1a), (0x87, 0x9c), (0x86, 0x3f), (0x89, 0x0b), (0x88, 0xb7)];
    assert_eq!(wave(UNO, &registers, Pin::new('B', 1), 2_000_000), (320_000, 24_000));
}

#[test]
fn clear_on_compare_toggles_a_pin_at_the_exact_frequency() {
    // tone(3, 1000) with timer 2: 16 MHz / 128 / (124 + 1) / 2 is 500 Hz.
    let registers = [(D, 0xff), (0xb3, 124), (0xb0, 0x12), (0xb1, 5)];
    let (period, high) = wave(UNO, &registers, Pin::new('D', 3), 400_000);
    // Channel B matches at zero, once per round.
    assert_eq!((period, high), (2 * 125 * 128, 125 * 128));
}

#[test]
fn every_16_bit_timer_of_the_mega_works() {
    let pins = [(1, 'B', 5), (3, 'E', 3), (4, 'H', 3), (5, 'L', 3)];
    for (timer, port, bit) in pins {
        let base = io::TIMER_BASE[timer];
        let ddr = chip::port_address(chip::port_index(port)) + 1;
        let registers = [(ddr, 0xff), (base + 1, 9), (base + 8, 49), (base, 0x81)];
        let pin = Pin::new(port, bit);
        assert_eq!(wave(Chip::Atmega2560, &registers, pin, 5000), (256, 50), "timer {timer}");
    }
}

#[test]
fn two_channels_on_pin_b7_combine_as_the_port_bit_says() {
    // Timer 0A is high for 100 ticks and 1C for 50, both without a prescaler.
    let pwm = |port: u8| {
        [(B, 0x80), (0x25, port), (0x47, 99), (0x8c, 49), (0x43, 0x81), (0x44, 0x83), (0x80, 0x09)]
            .into_iter()
            .chain([(0x81, 0x09), (0x45, 1), (0x46, 0), (0x85, 0), (0x84, 0), (0x43, 0)])
            .collect::<Vec<_>>()
    };
    let pin = Pin::new('B', 7);
    let (period, both) = wave(Chip::Atmega2560, &pwm(0), pin, 5000);
    let (_, either) = wave(Chip::Atmega2560, &pwm(0x80), pin, 5000);
    assert_eq!(period, 256);
    assert_eq!(both + either, 150);
    assert!(both < either);
}

#[test]
fn an_overflow_interrupt_comes_every_period() {
    // As the Arduino core keeps time: timer 0 at 1/64, one interrupt every 1024 µs.
    let main = [set(&[(B, 1), (0x44, 3), (0x45, 3), (0x6e, 1)]), vec![SEI, HALT]].concat();
    let (_, log) = run(&with_vectors(&main, &[(16, &[sbi(0x23, 0), RETI])]), 1_000_000);
    let edges = log.edges(Pin::new('B', 0));
    assert_eq!(edges.len(), 61);
    for pair in edges.windows(2) {
        // The jump that is interrupted takes two cycles, so the handler can start one late.
        assert!((pair[1].0 - pair[0].0).abs_diff(16384) <= 1, "{pair:?}");
    }
}

#[test]
fn the_count_reads_back_with_its_exact_age() {
    // Written at cycle n, then read n + 1 and n + 2 cycles later by IN and LDS.
    let mut program = set(&[(0x45, 1)]);
    program.extend([ldi(16, 0x30), out(0x46, 16), NOP, input(17, 0x46), lds(18, 0x46)[0], 0x46, HALT]);
    let (avr, _) = run(&program, 100);
    assert_eq!((avr.registers()[17], avr.registers()[18]), (0x31, 0x33));
}

#[test]
fn writing_the_count_skips_the_match_of_the_next_tick() {
    let flags = |count: u8| {
        let mut program = set(&[(0x47, 0x40), (0x45, 1)]);
        program.extend([
            ldi(16, count),
            ldi(17, 0xff),
            out(0x46, 16),
            out(0x35, 17),
            NOP,
            NOP,
            NOP,
            input(18, 0x35),
            HALT,
        ]);
        run(&program, 100).0.registers()[18] & 2
    };
    assert_eq!((flags(0x40), flags(0x3f)), (0, 2));
}

#[test]
fn a_16_bit_count_is_read_and_written_in_one_piece() {
    let program = [
        // High byte first when writing, low byte first when reading.
        set(&[(0x85, 0x12), (0x84, 0xfd), (0x81, 1)]),
        vec![NOP],
        lds(17, 0x84).to_vec(),
        lds(18, 0x85).to_vec(),
        vec![HALT],
    ]
    .concat();
    let (avr, _) = run(&program, 100);
    // Without the shared byte the high half would already have moved on.
    let count = u16::from_le_bytes([avr.registers()[17], avr.registers()[18]]);
    assert_eq!(count, 0x12ff);
}

#[test]
fn the_capture_register_is_writable_only_as_a_top() {
    let program = [set(&[(0x86, 9), (0x81, 0x10), (0x87, 0), (0x86, 7)]), vec![HALT]].concat();
    let mut avr = load(UNO, &program);
    avr.run(&mut (), 4).unwrap();
    assert_eq!(avr.timers[1].read(6), 0);
    avr.run(&mut (), 20).unwrap();
    assert_eq!(avr.timers[1].read(6), 7);
}

#[test]
fn input_capture_stores_the_count_at_an_edge() {
    let program = [set(&[(0x81, 0x41), (0x6f, 0x20)]), vec![HALT]].concat();
    let (mut avr, icp) = (load(UNO, &program), Pin::new('B', 0));
    avr.run(&mut (), 1000).unwrap();
    avr.drive(icp, Some(true));
    let at = avr.timers[1].count;
    avr.run(&mut (), 1500).unwrap();
    avr.drive(icp, Some(false));
    avr.run(&mut (), 1600).unwrap();
    assert_eq!(avr.timers[1].read(6), at as u8);
    assert_eq!(avr.irq, 1 << 10);
    assert!(at > 900);
}

#[test]
fn a_timer_counts_pulses_on_its_clock_pin() {
    let (mut avr, t0) = (load(UNO, &[set(&[(0x45, 7)]), vec![HALT]].concat()), Pin::new('D', 4));
    for i in 0..10 {
        avr.run(&mut (), 100 * (i + 1)).unwrap();
        avr.drive(t0, Some(i % 2 == 0));
    }
    assert_eq!(avr.timers[0].read(2), 5);
}

#[test]
fn a_held_prescaler_starts_timers_together() {
    let program =
        [set(&[(0x43, 0x83), (0x45, 2), (0x81, 2), (0xb1, 2), (0x43, 0)]), vec![NOP; 40], vec![HALT]].concat();
    let (mut avr, _) = run(&program, 55);
    avr.run(&mut (), 55).unwrap();
    let counts: Vec<u16> = [0, 1, 2]
        .iter()
        .map(|&n| {
            avr.sync_timer(n, avr.cycle);
            avr.timers[n].count
        })
        .collect();
    assert_eq!(counts, [5, 5, 5]);
}

const LEONARDO: Chip = Chip::Atmega32u4;

#[test]
fn the_leonardo_dims_its_led_like_every_other_pin() {
    // As the Arduino core sets timer 4 up, then analogWrite(13, 100) and analogWrite(6, 30).
    let registers =
        [(C, 0xff), (D, 0xff), (0xc1, 7), (0xc3, 1), (0xc0, 0x82), (0xc2, 0x89), (0xcf, 100), (0xd2, 30)];
    assert_eq!(wave(LEONARDO, &registers, Pin::new('C', 7), 300_000), (510 * 64, 200 * 64));
    assert_eq!(wave(LEONARDO, &registers, Pin::new('D', 7), 300_000), (510 * 64, 60 * 64));
}

#[test]
fn the_pll_drives_timer_4_faster_than_the_cpu() {
    // 96 MHz divided by 1.5, in fast PWM with a top of 255: 250 kHz.
    let registers = [(C, 0xff), (0x52, 0x2a), (0x49, 0x12), (0xc0, 0x82), (0xcf, 127), (0xc1, 1)];
    assert_eq!(wave(LEONARDO, &registers, Pin::new('C', 7), 5000), (64, 32));
    // Without the PLL there is no clock.
    let program = [set(&[(0x52, 0x2a), (0xc1, 1)]), vec![HALT]].concat();
    let mut avr = load(LEONARDO, &program);
    avr.run(&mut (), 5000).unwrap();
    avr.sync_timer(4, avr.cycle);
    assert_eq!(avr.timers[4].count, 0);
}

#[test]
fn timer_4_drives_a_pin_and_its_inverted_partner() {
    let registers = [(C, 0xff), (0xc0, 0x42), (0xcf, 99), (0xc1, 1)];
    let program = [set(&registers), vec![HALT]].concat();
    let (mut avr, mut log) = (load(LEONARDO, &program), Log::default());
    avr.run(&mut log, 3000).unwrap();
    let late = |pin| log.edges(pin).into_iter().filter(|e| e.0 > 1000).collect::<Vec<_>>();
    let (plain, inverted) = (late(Pin::new('C', 7)), late(Pin::new('C', 6)));
    assert!(plain.len() > 10);
    assert_eq!(plain, inverted.iter().map(|&(at, high)| (at, !high)).collect::<Vec<_>>());
    // Six-output mode puts channel A on every pin that is switched on.
    let registers =
        [(C, 0xff), (D, 0xff), (0xc3, 2), (0xc4, 0x20), (0xc0, 0x42), (0xc2, 0x44), (0xcf, 99), (0xc1, 1)];
    assert_eq!(wave(LEONARDO, &registers, Pin::new('D', 7), 5000), (256, 100));
}

#[test]
fn timer_4_counts_ten_bits_to_its_own_top() {
    // 1000 ticks of 4 cycles, with the overflow interrupt toggling a pin.
    let registers = [(B, 1), (0xbf, 3), (0xd1, 0xe7), (0x72, 4), (0xc1, 3)];
    let main = [set(&registers), vec![SEI, HALT]].concat();
    let program = with_vectors(&main, &[(41, &[sbi(0x23, 0), RETI])]);
    let (mut avr, mut log) = (load(LEONARDO, &program), Log::default());
    avr.run(&mut log, 50_000).unwrap();
    let edges = log.edges(Pin::new('B', 0));
    assert_eq!(edges.len(), 12);
    for pair in edges.windows(2) {
        assert!((pair[1].0 - pair[0].0).abs_diff(4000) <= 1, "{pair:?}");
    }
    // Reading a low byte leaves the high bits in TC4H.
    assert_eq!((avr.read_high_speed(0xd1, avr.cycle), avr.read_high_speed(0xbf, avr.cycle)), (0xe7, 3));
}

#[test]
fn timers_1_and_4_do_not_take_pins_from_each_other() {
    // analogWrite(9, 100) on timer 1 while timer 4 runs with the setup of the Arduino core.
    let registers =
        [(B, 0xff), (0x81, 3), (0x80, 0x81), (0x88, 100), (0xc1, 7), (0xc3, 1), (0xc0, 2), (0xc2, 1), (0xcf, 9)];
    assert_eq!(wave(LEONARDO, &registers, Pin::new('B', 5), 300_000), (510 * 64, 200 * 64));
}

#[test]
fn the_registers_of_timer_4_show_what_the_datasheet_says() {
    let mut avr = load(LEONARDO, &[HALT]);
    // The output modes of A and B appear in two registers, and strobe bits read as zero.
    avr.write_io(0xc0, 0x9f, 1);
    assert_eq!((avr.read_io(0xc0, 2), avr.read_io(0xc2, 2)), (0x93, 0x90));
    avr.write_io(0xc2, 0x4f, 3);
    assert_eq!((avr.read_io(0xc0, 4), avr.read_io(0xc2, 4)), (0x43, 0x4d));
    // Tops below three become three.
    assert_eq!(avr.read_io(0xd1, 5), 0xff);
    avr.write_io(0xd1, 1, 6);
    assert_eq!(avr.read_io(0xd1, 7), 3);
    // Interrupt bits keep their places.
    avr.write_io(0x72, 0xe4, 8);
    assert_eq!(avr.read_io(0x72, 9), 0xe4);
    // The PLL locks at once.
    avr.write_io(0x49, 0x12, 10);
    assert_eq!((avr.read_io(0x49, 11), avr.read_io(0x52, 11)), (0x13, 4));
}
