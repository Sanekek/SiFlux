//! Serial, analog, EEPROM, buses, pin interrupts, watchdog and sleep.
use super::*;

const UNO: Chip = Chip::Atmega328p;

#[test]
fn a_serial_byte_has_the_right_shape_on_the_pin() {
    // 115200 baud as Arduino sets it: double speed, divisor 16, so 136 cycles per bit.
    let program = [set(&[(0xc0, 2), (0xc4, 16), (0xc1, 8), (0xc6, 0x55), (0xc6, 0x0f)]), vec![HALT]].concat();
    let (_, log) = run(&program, 5000);
    assert_eq!(log.serial.iter().map(|s| s.1).collect::<Vec<_>>(), [0x55, 0x0f]);
    let edges = log.edges(Pin::new('D', 1));
    let start = edges[1].0;
    let offsets: Vec<(u64, bool)> = edges[1..].iter().map(|&(at, high)| ((at - start) / 136, high)).collect();
    assert!(edges[1..].iter().all(|e| (e.0 - start).is_multiple_of(136)));
    let mut expected: Vec<(u64, bool)> = (0..10).map(|i| (i, i % 2 == 1)).collect();
    // 0x0f follows at once: start bit, four ones, four zeros and the idle line.
    expected.extend([(10, false), (11, true), (15, false), (19, true)]);
    assert_eq!(offsets, expected);
    assert_eq!(log.serial[1].0 - start, 20 * 136);
}

#[test]
fn parity_and_word_length_change_the_frame() {
    // 7 data bits, even parity, two stop bits, 8 cycles per bit... at divisor 0 and double speed.
    let frame = |format: u8, byte: u8| {
        let program = [set(&[(0xc0, 2), (0xc2, format), (0xc1, 8), (0xc6, byte)]), vec![HALT]].concat();
        let (_, log) = run(&program, 1000);
        let edges = log.edges(Pin::new('D', 1));
        let start = edges[1].0;
        (log.serial[0].0 - start, edges[1..].iter().map(|e| (e.0 - start) / 8).collect::<Vec<_>>())
    };
    assert_eq!(frame(0x2c, 0x01), (11 * 8, vec![0, 1, 2, 8]));
    // Odd parity of the same byte is zero, so the line rises with the stop bit.
    assert_eq!(frame(0x3c, 0x01), (11 * 8, vec![0, 1, 2, 9]));
    assert_eq!(frame(0x06, 0xff), (10 * 8, vec![0, 1]));
}

#[test]
fn received_bytes_arrive_at_line_speed_and_overflow_like_the_chip() {
    // The handler stores what arrives through X.
    let main = [set(&[(0xc4, 0), (0xc1, 0x90)]), vec![ldi(26, 0), ldi(27, 2), SEI, HALT]].concat();
    let handler = [lds(16, 0xc6).to_vec(), vec![0x930d, RETI]].concat();
    let mut avr = load(UNO, &with_vectors(&main, &[(18, &handler)]));
    avr.run(&mut (), 50).unwrap();
    assert!(avr.is_receiving(0));
    for &byte in b"hello, serial" {
        avr.receive(0, byte);
    }
    avr.run(&mut (), 50 + 160 * 6 + 80).unwrap();
    assert_eq!((&avr.ram()[0x100..0x107], avr.receive_backlog(0)), (&b"hello,\0"[..], 7));
    avr.run(&mut (), 5000).unwrap();
    assert_eq!(&avr.ram()[0x100..0x10d], b"hello, serial");

    // Nobody reads: two bytes wait in the buffer, one in the shift register, the rest is lost.
    let mut avr = load(UNO, &[set(&[(0xc1, 0x10)]), vec![HALT]].concat());
    avr.run(&mut (), 50).unwrap();
    for byte in 1..=5 {
        avr.receive(0, byte);
    }
    avr.run(&mut (), 5000).unwrap();
    assert_eq!(avr.read_uart(0, 0) & 0x88, 0x88);
    let left: Vec<u8> = (0..4).map(|_| avr.read_uart(0, 6)).collect();
    assert_eq!((left, avr.read_uart(0, 0) & 0x88), (vec![1, 2, 3, 0], 0));
}

/// Convert once and return the result and how long it took.
fn convert(chip: Chip, multiplexer: u8, control_b: u8, millivolts: &[f32]) -> (u16, u64) {
    let program = [set(&[(0x7c, multiplexer), (0x7b, control_b), (0x7a, 0xc7)]), vec![HALT]].concat();
    let (mut avr, mut log) = (load(chip, &program), Log { millivolts: millivolts.to_vec(), ..Log::default() });
    avr.run(&mut log, 9).unwrap();
    let start = avr.cycle;
    while avr.read_adc(2) & 0x40 != 0 {
        avr.run(&mut log, avr.cycle + 1).unwrap();
    }
    (u16::from_le_bytes([avr.read_adc(0), avr.read_adc(1)]), avr.cycle - start)
}

#[test]
fn conversions_follow_the_datasheet_formula() {
    let volts = [0.0, 2500.0, 4999.0, 6000.0, 1234.5];
    let expected = [0, 512, 1023, 1023, 252];
    for (channel, expected) in expected.into_iter().enumerate() {
        // The first conversion takes 25 ADC clocks of 128 cycles.
        let (value, cycles) = convert(UNO, 0x40 | channel as u8, 0, &volts);
        assert_eq!(value, expected);
        assert!((25 * 128..=25 * 128 + 2).contains(&cycles), "{cycles}");
    }
    // Internal 1.1 V reference, and the supply measured against it.
    assert_eq!(convert(UNO, 0xc0, 0, &[550.0]).0, 512);
    assert_eq!(convert(UNO, 0x4e, 0, &[]).0, 225);
    assert_eq!(convert(UNO, 0x4f, 0, &[]).0, 0);
    // A15 of the Mega needs the sixth multiplexer bit.
    let mut volts = [0.0; 16];
    (volts[15], volts[7]) = (1000.0, 3000.0);
    assert_eq!(convert(Chip::Atmega2560, 0x47, 8, &volts).0, 204);
    assert_eq!(convert(Chip::Atmega2560, 0x47, 0, &volts).0, 614);
    // Differences are signed: channel 1 minus channel 0, ten times.
    let signed = |v: [f32; 2]| (convert(Chip::Atmega2560, 0x49, 0, &v).0 as i16) << 6 >> 6;
    assert_eq!((signed([1000.0, 1100.0]), signed([1100.0, 1000.0])), (102, -103));
}

#[test]
fn free_running_conversions_come_every_thirteen_clocks() {
    let main = [set(&[(0x24, 1), (0x7c, 0x40), (0x7a, 0xec)]), vec![SEI, HALT]].concat();
    let (_, log) = run(&with_vectors(&main, &[(21, &[sbi(0x23, 0), RETI])]), 20_000);
    let samples: Vec<u64> = log.sampled.windows(2).skip(1).map(|w| w[1].0 - w[0].0).collect();
    assert!(samples.len() > 80 && samples.iter().all(|&gap| gap == 13 * 16), "{samples:?}");
    assert!(log.edges(Pin::new('B', 0)).len() > 80);
}

#[test]
fn a_timer_can_start_conversions() {
    // Timer 1 compare B at 1000 ticks, and clears its flag through its own interrupt.
    let registers = [(0x89, 0x03), (0x88, 0xe7), (0x8b, 0), (0x8a, 10), (0x7c, 0x40), (0x7b, 5), (0x7a, 0xa2)];
    let main = [set(&registers), set(&[(0x6f, 4), (0x81, 9)]), vec![SEI, HALT]].concat();
    let (_, log) = run(&with_vectors(&main, &[(12, &[RETI])]), 20_000);
    let gaps: Vec<u64> = log.sampled.windows(2).skip(1).map(|w| w[1].0 - w[0].0).collect();
    assert!(gaps.len() > 15 && gaps.iter().all(|&gap| gap == 1000), "{gaps:?}");
}

#[test]
fn eeprom_writes_need_the_unlock_sequence_and_time() {
    let write = |unlock: bool| {
        let mut program = set(&[(0x41, 5), (0x40, 0x42)]);
        program.extend([if unlock { sbi(0x3f, 2) } else { NOP }, sbi(0x3f, 1), HALT]);
        let (mut avr, _) = run(&program, 100);
        let busy = avr.read_io(io::EECR, avr.cycle) & 2 != 0;
        avr.run(&mut (), 54_000).unwrap();
        let still_busy = avr.read_io(io::EECR, avr.cycle) & 2 != 0;
        avr.run(&mut (), 55_000).unwrap();
        (avr.eeprom()[5], busy, still_busy, avr.read_io(io::EECR, avr.cycle) & 2 != 0)
    };
    // 3.4 ms are 54400 cycles.
    assert_eq!(write(true), (0x42, true, true, false));
    assert_eq!(write(false), (0xff, false, false, false));

    let mut program = set(&[(0x41, 3)]);
    program.extend([sbi(0x3f, 0), input(17, 0x40), HALT]);
    let mut avr = load(UNO, &program);
    avr.load_eeprom(&[9, 8, 7, 6]);
    avr.run(&mut (), 100).unwrap();
    assert_eq!(avr.registers()[17], 6);
}

#[test]
fn spi_exchanges_bytes_at_the_chosen_speed() {
    // Wait for the flag, then read the answer.
    let program = [
        set(&[(0x4c, 0x50), (0x4d, 1), (0x4e, 0x5a)]),
        vec![0xb40d, 0xfe07, rjmp(-3), input(17, 0x4e), sbi(0x24, 0), HALT],
    ]
    .concat();
    let (mut avr, mut log) = (load(UNO, &program), Log { inverter: true, ..Log::default() });
    avr.run(&mut log, 200).unwrap();
    assert_eq!((log.spi, avr.registers()[17]), (vec![0x5a], !0x5a));
    assert!(!avr.spi.finished && avr.gaps().is_empty());
    // Without a device the controller reads its input pin, with or without the pull-up.
    for (chip, bit) in [(UNO, 0x10), (Chip::Atmega2560, 8), (Chip::Atmega32u4, 8)] {
        for (port, answer) in [(0, 0), (bit, 0xff)] {
            let mut avr = load(chip, &[set(&[(0x25, port)]), program.clone()].concat());
            avr.run(&mut (), 200).unwrap();
            assert_eq!(avr.registers()[17], answer);
        }
    }
}

#[test]
fn spi_can_send_the_lowest_bit_first() {
    let program =
        [set(&[(0x4c, 0x70), (0x4d, 1), (0x4e, 0x53)]), vec![0xb40d, 0xfe07, rjmp(-3), input(17, 0x4e), HALT]]
            .concat();
    let (mut avr, mut log) = (load(UNO, &program), Log { inverter: true, ..Log::default() });
    avr.run(&mut log, 200).unwrap();
    assert_eq!((log.spi, avr.registers()[17]), (vec![0xca], !0x53));
}

/// Send each control value to the I2C controller, waiting for it in between.
fn i2c(steps: &[(Option<u8>, u8)]) -> Vec<u16> {
    let mut program = set(&[(0xb8, 72)]);
    for &(data, control) in steps {
        if let Some(data) = data {
            program.extend(set(&[(0xbb, data)]));
        }
        program.extend(set(&[(0xbc, control)]));
        if control & 0x10 == 0 {
            program.extend(lds(16, 0xbc));
            program.extend([0xff07, rjmp(-4)]);
        }
        program.extend(lds(17, 0xb9));
        program.extend([0x931d]);
    }
    program.insert(0, ldi(27, 2));
    program.push(HALT);
    program
}

#[test]
fn i2c_reports_whether_a_device_answered() {
    const START: u8 = 0xa4;
    const GO: u8 = 0x84;
    const MORE: u8 = 0xc4;
    const STOP: u8 = 0x94;
    let steps = [
        (None, START),
        (Some(0x78), GO),
        (Some(1), GO),
        (None, START),
        (Some(0x79), GO),
        (None, MORE),
        (None, GO),
        (None, STOP),
    ];
    let run = |device| {
        let mut avr = load(UNO, &i2c(&steps));
        let mut log = Log { device, ..Log::default() };
        avr.run(&mut log, 100_000).unwrap();
        (avr.ram()[0x100..0x107].to_vec(), log.i2c, avr.read_i2c(3))
    };
    let (status, actions, data) = run(Some((0x3c, 0x77)));
    assert_eq!(status, [0x08, 0x18, 0x28, 0x10, 0x40, 0x50, 0x58]);
    assert_eq!(data, 0x77);
    use I2c::*;
    let expected =
        [Start, Address(0x3c, false), Write(1), Start, Address(0x3c, true), Read(true), Read(false), Stop];
    assert_eq!(actions, expected);
    let (status, ..) = run(None);
    assert_eq!(status[..3], [0x08, 0x20, 0x30]);
}

#[test]
fn an_i2c_byte_takes_nine_bits() {
    // 100 kHz: 160 cycles per bit.
    let mut avr = load(UNO, &i2c(&[(None, 0xa4), (Some(0x78), 0x84)]));
    let mut log = Log::default();
    avr.run(&mut log, 100).unwrap();
    let start = avr.due[slot::I2C];
    avr.run(&mut log, start + 20).unwrap();
    assert_eq!(avr.due[slot::I2C] / 160 - start / 160, 9);
}

#[test]
fn external_interrupts_follow_their_sense_bits() {
    let count = |sense: u8| {
        let main = [set(&[(0x69, sense), (0x3d, 1)]), vec![SEI, HALT]].concat();
        let mut avr = load(UNO, &with_vectors(&main, &[(1, &[inc(20), RETI])]));
        let pin = Pin::new('D', 2);
        avr.drive(pin, Some(true));
        for i in 1..=6 {
            avr.run(&mut (), 100 * i).unwrap();
            avr.drive(pin, Some(i % 2 == 0));
        }
        avr.run(&mut (), 700).unwrap();
        avr.registers()[20]
    };
    assert_eq!((count(1), count(2), count(3)), (6, 3, 3));
    // A low level interrupts again and again.
    assert!(count(0) > 20);
}

#[test]
fn pin_changes_interrupt_only_for_enabled_pins() {
    let main = [set(&[(0x68, 4), (0x6d, 0x10)]), vec![SEI, HALT]].concat();
    let mut avr = load(UNO, &with_vectors(&main, &[(5, &[inc(20), RETI])]));
    for (i, bit) in [4, 5, 4, 4].into_iter().enumerate() {
        avr.run(&mut (), 100 * (i as u64 + 1)).unwrap();
        let pin = Pin::new('D', bit);
        avr.drive(pin, Some(!avr.level(pin)));
    }
    avr.run(&mut (), 600).unwrap();
    assert_eq!(avr.registers()[20], 3);
}

#[test]
fn pull_ups_hold_open_inputs_unless_disabled() {
    let (mut avr, pin) = (load(UNO, &[sbi(0x2b, 2), HALT]), Pin::new('D', 2));
    assert!(!avr.level(pin));
    avr.run(&mut (), 10).unwrap();
    assert!(avr.level(pin) && avr.has_pull_up(pin) && !avr.is_output(pin));
    avr.drive(pin, Some(false));
    assert!(!avr.level(pin));
    avr.drive(pin, None);
    assert!(avr.level(pin));
    avr.write_io(io::MCUCR, 0x10, avr.cycle);
    assert!(!avr.level(pin) && !avr.has_pull_up(pin));
}

#[test]
fn the_watchdog_restarts_a_stuck_program() {
    // wdt_enable(WDTO_15MS), then hang. Pin B0 shows each start.
    let program = [set(&[(0x24, 1), (0x25, 1), (0x60, 0x18), (0x60, 0x08)]), vec![HALT]].concat();
    let (avr, log) = run(&program, 900_000);
    assert_eq!(log.resets.len(), 3);
    // 2048 periods of 128 kHz are 16 ms.
    assert!((log.resets[0] - 256_000) < 20, "{:?}", log.resets);
    assert_eq!(log.edges(Pin::new('B', 0)).iter().filter(|e| e.1).count(), 4);
    assert!(avr.level(Pin::new('B', 0)));
    // A program that feeds it keeps running.
    let program = [set(&[(0x60, 0x18), (0x60, 0x08)]), vec![0x95a8, rjmp(-2)]].concat();
    assert_eq!(run(&program, 900_000).1.resets, []);
    // Without the unlock step the timeout stays at 16 ms.
    let program = [set(&[(0x60, 0x08), (0x60, 0x0f)]), vec![HALT]].concat();
    assert_eq!(run(&program, 300_000).1.resets.len(), 1);
}

#[test]
fn sleep_lasts_until_an_interrupt_and_stops_the_right_clocks() {
    let asleep = |mode: u8| {
        // Timer 0 overflow wakes from idle. The watchdog interrupt wakes from everything.
        let main = [set(&[(0x45, 3), (0x6e, 1), (0x60, 0x40), (0x53, mode)]), vec![SEI, SLEEP, inc(20), rjmp(-3)]];
        let program = with_vectors(&main.concat(), &[(6, &[inc(21), RETI]), (16, &[inc(22), RETI])]);
        let (avr, _) = run(&program, 1_024_100);
        (avr.registers()[20], avr.registers()[21], avr.registers()[22])
    };
    // 64 ms: 62 overflows of 1024 µs and 3 or 4 watchdog periods of 16 ms.
    let (woken, watchdog, timer) = asleep(1);
    assert!(watchdog == 4 && timer == 62 && (65..=66).contains(&woken), "{woken} {watchdog} {timer}");
    // Power-down stops timer 0. Starting the oscillator again adds a millisecond.
    let (woken, watchdog, timer) = asleep(5);
    assert!((3..=4).contains(&watchdog) && timer == 0 && woken == watchdog, "{woken} {watchdog} {timer}");
    // Without the enable bit the instruction does nothing.
    let (woken, ..) = asleep(0);
    assert!(woken > 66);
}

#[test]
fn features_without_a_model_are_reported() {
    let gaps = |chip, registers: &[(u16, u8)]| {
        let mut avr = load(chip, &[set(registers), vec![HALT]].concat());
        avr.run(&mut (), 100).unwrap();
        avr.gaps().to_vec()
    };
    assert_eq!(gaps(UNO, &[(0x61, 0x80), (0x61, 1), (0xb6, 0x20)]), [Gap::ClockPrescaler, Gap::AsynchronousTimer]);
    assert_eq!(
        gaps(UNO, &[(0xba, 0x10), (0x4c, 0x40), (0xc2, 0x46)]),
        [Gap::I2cTarget, Gap::SpiTarget, Gap::SynchronousSerial]
    );
    assert_eq!(gaps(Chip::Atmega2560, &[(0x74, 0x80)]), [Gap::ExternalMemory]);
    // A conversion against AREF, then one against the supply.
    assert_eq!(gaps(UNO, &[(0x7c, 0), (0x7a, 0xc0)]), [Gap::AnalogReference]);
    assert_eq!(gaps(UNO, &[(0x7c, 0x40), (0x7a, 0xc0)]), []);
    // PWM on both pins of a pair is modeled, a pause between them is not.
    assert_eq!(gaps(Chip::Atmega32u4, &[(0xc0, 0x42)]), []);
    assert_eq!(gaps(Chip::Atmega32u4, &[(0xc0, 0x42), (0xd4, 0x11)]), [Gap::HighSpeedTimer]);
    assert_eq!(gaps(UNO, &[(0x61, 0x80), (0x74, 0x80)]), []);
    // Off with a frozen clock, then on.
    assert_eq!(gaps(Chip::Atmega32u4, &[(0xd8, 0x20)]), []);
    assert_eq!(gaps(Chip::Atmega32u4, &[(0xd8, 0xa0)]), [Gap::Usb]);
}
