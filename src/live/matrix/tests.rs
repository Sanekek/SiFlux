use super::*;

const CLK: u8 = 13;
const CS: u8 = 10;
const DIN: u8 = 11;
const HZ: u64 = 16_000_000;

fn matrix(modules: usize) -> Matrix {
    let mut matrix = Matrix::new([CLK, CS, DIN], modules, HZ);
    matrix.follow(0, 1 << CS);
    matrix
}

/// Send commands like `shiftOut`, the one for the last module first.
fn send_at(matrix: &mut Matrix, cycle: u64, words: &[u16]) {
    matrix.follow(cycle, 0);
    for word in words {
        for bit in (0..16).rev() {
            let data = u128::from(word >> bit & 1) << DIN;
            matrix.follow(cycle, data);
            matrix.follow(cycle, data | 1 << CLK);
        }
    }
    matrix.follow(cycle, 0);
    matrix.follow(cycle, 1 << CS);
}

fn send(matrix: &mut Matrix, words: &[u16]) {
    send_at(matrix, 0, words);
}

fn on(modules: usize) -> Matrix {
    let mut matrix = matrix(modules);
    for word in [0x0b07, 0x0c01] {
        send(&mut matrix, &vec![word; modules]);
    }
    matrix
}

#[test]
fn rows_run_from_the_top_and_bits_from_the_left() {
    let mut matrix = on(1);
    send(&mut matrix, &[0x0180]);
    send(&mut matrix, &[0x0801]);
    let pic = matrix.picture(0);
    assert_eq!(pic.modules[0].rows, [0x80, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(pic.modules[0].levels[0][0], 255);
    assert_eq!(pic.modules[0].levels[7][7], 255);
    assert_eq!(pic.modules[0].levels[0][1], 0);
    assert!(matches!(pic.state, State::On(_)));
}

#[test]
fn commands_travel_through_the_first_module_to_the_last() {
    let mut matrix = on(4);
    send(&mut matrix, &[0x0104, 0x0103, 0x0000, 0x0101]);
    let first =
        |matrix: &mut Matrix| matrix.picture(0).modules.iter().map(|module| module.rows[0]).collect::<Vec<_>>();
    assert_eq!(first(&mut matrix), [1, 0, 3, 4], "a zero register changes nothing");
    // A shorter command pushes the old one along.
    send(&mut matrix, &[0x0109]);
    assert_eq!(first(&mut matrix), [9, 1, 3, 3]);
    assert_eq!(matrix.picture(0).state, State::Short { bits: 16, needed: 64 });
    assert_eq!(matrix.picture(0).state.text(), "CS rises after 16 bits. 4 modules need 64");

    let mut long = on(32);
    send(&mut long, &(1..=32).rev().map(|n| 0x0100 | n).collect::<Vec<_>>());
    assert_eq!(first(&mut long), (1..=32).collect::<Vec<_>>());
}

#[test]
fn the_spi_controller_sends_whole_bytes_to_its_own_pins() {
    let mut matrix = on(1);
    matrix.follow(0, 0);
    matrix.spi([DIN, CLK], 0x02);
    matrix.spi([DIN, CLK], 0xa5);
    assert_eq!(matrix.picture(0).modules[0].rows[1], 0, "not before CS rises");
    matrix.follow(0, 1 << CS);
    assert_eq!(matrix.picture(0).modules[0].rows[1], 0xa5);

    let mut wrong = Matrix::new([7, 8, 9], 1, HZ);
    assert_eq!(wrong.picture(0).state, State::Silent);
    wrong.spi([DIN, CLK], 1);
    assert_eq!(wrong.picture(0).state.text(), "SPI sends on D11 and D13. Wire DIN and CLK there");
}

#[test]
fn a_display_ignores_what_is_sent_to_another_one() {
    let (mut left, mut right) = (Matrix::new([CLK, 9, DIN], 1, HZ), on(1));
    left.follow(0, 1 << 9 | 1 << CS);
    // The other display listens on pin 9, and this one keeps its CS high.
    for byte in [0x01, 0xff] {
        for matrix in [&mut left, &mut right] {
            matrix.follow(0, 1 << CS);
            matrix.spi([DIN, CLK], byte);
        }
    }
    for matrix in [&mut left, &mut right] {
        matrix.follow(0, 1 << 9 | 1 << CS);
    }
    assert_eq!(right.picture(0).modules[0].rows, [0; 8]);
    assert_eq!(left.chips[0].digits[0], 0xff);
}

#[test]
fn it_says_why_it_is_dark_or_odd() {
    let mut one = Matrix::new([CLK, CS, DIN], 1, HZ);
    let state = |matrix: &mut Matrix| matrix.picture(0).state;
    assert_eq!((state(&mut one), state(&mut one).good()), (State::Silent, None));
    one.follow(0, 1 << DIN);
    one.follow(0, 1 << DIN | 1 << CLK);
    assert_eq!(state(&mut one), State::NotTaken);
    // It wakes up shut down, with one row and the lowest brightness.
    send(&mut one, &[0x01ff]);
    assert_eq!((state(&mut one), one.picture(0).modules[0].rows), (State::Asleep, [0; 8]));
    send(&mut one, &[0x0c01]);
    assert_eq!((state(&mut one), one.picture(0).modules[0].rows[0]), (State::Rows(1), 0xff));
    assert_eq!(one.picture(0).modules[0].brightness, 1. / 32.);
    send(&mut one, &[0x0b07]);
    send(&mut one, &[0x09ff]);
    send(&mut one, &[0x0183]);
    assert_eq!((state(&mut one), one.picture(0).modules[0].rows[0]), (State::Digits, 0xf9), "3 with its point");
    send(&mut one, &[0x0900]);
    assert_eq!((state(&mut one).good(), one.picture(0).modules[0].rows[0]), (Some(true), 0x83));
    send(&mut one, &[0x0c00]);
    assert_eq!((state(&mut one), state(&mut one).good()), (State::ShutDown, None));
    // The test shows through a shutdown and changes nothing.
    send(&mut one, &[0x0f01]);
    assert_eq!((state(&mut one), one.picture(0).modules[0].rows), (State::Test, [0xff; 8]));
    send(&mut one, &[0x0f00]);
    assert_eq!(state(&mut one), State::ShutDown);

    let mut two = on(2);
    send(&mut two, &[0x0c00, 0x0000]);
    assert_eq!(state(&mut two), State::Partly { off: 1, all: 2 });
}

#[test]
fn many_bright_leds_need_more_than_usb() {
    let mut matrix = on(4);
    for row in 1..=8 {
        send(&mut matrix, &[row << 8 | 0xff; 4]);
    }
    let state = matrix.picture(0).state;
    assert_eq!((state.text().as_str(), state.good()), ("On · about 40 mA", Some(true)));
    send(&mut matrix, &[0x0a0f; 4]);
    let state = matrix.picture(0).state;
    assert_eq!((state.text().as_str(), state.good()), ("On · about 1.2 A, more than USB gives", Some(false)));
}

#[test]
fn a_turned_module_shows_everything_turned() {
    // Two dots below the corner at the top left, and half of a row at the bottom right.
    let rows = [0x80, 0xc0, 0, 0, 0, 0, 0, 0x0f];
    let mut levels = [[0; 8]; 8];
    levels[0][0] = 64;
    levels[1][0] = 128;
    levels[1][1] = 192;
    levels[7][4..8].fill(255);
    let module = Module { rows, levels, brightness: 0.5 };
    for (turns, expected_rows) in [
        (0, module.rows),
        // The corner is at the top right, and the half row on the left.
        (1, [0x03, 0x02, 0, 0, 0x80, 0x80, 0x80, 0x80]),
        (2, [0xf0, 0, 0, 0, 0, 0, 0x03, 0x01]),
        (3, [0x01, 0x01, 0x01, 0x01, 0, 0, 0x40, 0xc0]),
        (4, module.rows),
    ] {
        let turned = module.turned(turns);
        assert_eq!(turned.rows, expected_rows, "{turns}");
        assert_eq!(turned.turned(4 - turns), module, "{turns}");
    }
    // Check specific rotated level positions after 1 quarter turn clockwise.
    let once = module.turned(1);
    assert_eq!(once.levels[0][7], 64);
    assert_eq!(once.levels[0][6], 128);
    assert_eq!(once.levels[1][6], 192);
    assert_eq!(once.levels[4][0], 255);
}

#[test]
fn fast_per_led_flickering_averages_into_dimming_levels() {
    let mut matrix = on(1);
    send_at(&mut matrix, 0, &[0x0a01]); // intensity = 1 (3/32)
    // Mimic Uno_matrix4x2: 2 ms PWM slices (8 ms period, 125 Hz), 4 blend levels.
    // Col 0: always on (4/4), Col 1: 3/4, Col 2: 2/4, Col 3: 1/4, Col 4: off (0/4).
    let slice = HZ / 500; // 2 ms
    let order = [0u8, 2, 1, 3];
    let mut cycle = 0u64;
    for _ in 0..3 {
        // 3 full 8 ms periods = 24 ms (exact persistence window).
        for &slot in &order {
            let mut row = 0x80u8; // col 0 always on
            if slot < 3 {
                row |= 0x40; // col 1: 3/4
            }
            if slot < 2 {
                row |= 0x20; // col 2: 2/4
            }
            if slot < 1 {
                row |= 0x10; // col 3: 1/4
            }
            send_at(&mut matrix, cycle, &[0x0100 | u16::from(row)]);
            cycle += slice;
        }
    }
    let pic = matrix.picture(cycle);
    let row0 = pic.modules[0].levels[0];
    assert_eq!(row0[0], 255);
    assert!((i16::from(row0[1]) - 191).abs() <= 1, "3/4 duty got {}", row0[1]);
    assert!((i16::from(row0[2]) - 128).abs() <= 1, "2/4 duty got {}", row0[2]);
    assert!((i16::from(row0[3]) - 64).abs() <= 1, "1/4 duty got {}", row0[3]);
    assert_eq!(row0[4], 0);
    assert_eq!(pic.modules[0].brightness, 3. / 32.);

    // After a long steady period with all LEDs off, the window settles to 0.
    send_at(&mut matrix, cycle, &[0x0100]);
    let settled = matrix.picture(cycle + HZ / 10);
    assert_eq!(settled.modules[0].levels[0], [0; 8]);
}

#[test]
fn rapid_shutdown_and_intensity_modulation_average_cleanly() {
    let mut matrix = on(1);
    send_at(&mut matrix, 0, &[0x0a0f]); // intensity = 15 (31/32)
    send_at(&mut matrix, 0, &[0x01ff]); // 8 LEDs on row 0
    // 50% duty via REG_SHUTDOWN every 2 ms over 24 ms.
    let slice = HZ / 500;
    let mut cycle = 0u64;
    for step in 0..12 {
        send_at(&mut matrix, cycle, &[if step % 2 == 0 { 0x0c01 } else { 0x0c00 }]);
        cycle += slice;
    }
    let pic = matrix.picture(cycle);
    // Duty is 50%, chip brightness while active stays 31/32 (not halved twice).
    assert!((i16::from(pic.modules[0].levels[0][0]) - 128).abs() <= 1);
    assert!((pic.modules[0].brightness - 31. / 32.).abs() < 1e-5);

    // 50% intensity dithering between 0 (1/32) and 15 (31/32) while staying on.
    send_at(&mut matrix, cycle, &[0x0c01]);
    for step in 0..12 {
        send_at(&mut matrix, cycle, &[if step % 2 == 0 { 0x0a00 } else { 0x0a0f }]);
        cycle += slice;
    }
    let pic = matrix.picture(cycle);
    assert_eq!(pic.modules[0].levels[0][0], 255);
    assert!((pic.modules[0].brightness - 16. / 32.).abs() < 1e-4);
}
