use super::*;

const CLK: u8 = 13;
const CS: u8 = 10;
const DIN: u8 = 11;

fn matrix(modules: usize) -> Matrix {
    let mut matrix = Matrix::new([CLK, CS, DIN], modules);
    matrix.follow(1 << CS);
    matrix
}

/// Send commands like `shiftOut`, the one for the last module first.
fn send(matrix: &mut Matrix, words: &[u16]) {
    matrix.follow(0);
    for word in words {
        for bit in (0..16).rev() {
            let data = u128::from(word >> bit & 1) << DIN;
            matrix.follow(data);
            matrix.follow(data | 1 << CLK);
        }
    }
    matrix.follow(0);
    matrix.follow(1 << CS);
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
    assert_eq!(matrix.picture().modules[0].rows, [0x80, 0, 0, 0, 0, 0, 0, 1]);
    assert!(matches!(matrix.picture().state, State::On(_)));
}

#[test]
fn commands_travel_through_the_first_module_to_the_last() {
    let mut matrix = on(4);
    send(&mut matrix, &[0x0104, 0x0103, 0x0000, 0x0101]);
    let first = |matrix: &Matrix| matrix.picture().modules.iter().map(|module| module.rows[0]).collect::<Vec<_>>();
    assert_eq!(first(&matrix), [1, 0, 3, 4], "a zero register changes nothing");
    // A shorter command pushes the old one along.
    send(&mut matrix, &[0x0109]);
    assert_eq!(first(&matrix), [9, 1, 3, 3]);
    assert_eq!(matrix.picture().state, State::Short { bits: 16, needed: 64 });
    assert_eq!(matrix.picture().state.text(), "CS rises after 16 bits. 4 modules need 64");

    let mut long = on(32);
    send(&mut long, &(1..=32).rev().map(|n| 0x0100 | n).collect::<Vec<_>>());
    assert_eq!(first(&long), (1..=32).collect::<Vec<_>>());
}

#[test]
fn the_spi_controller_sends_whole_bytes_to_its_own_pins() {
    let mut matrix = on(1);
    matrix.follow(0);
    matrix.spi([DIN, CLK], 0x02);
    matrix.spi([DIN, CLK], 0xa5);
    assert_eq!(matrix.picture().modules[0].rows[1], 0, "not before CS rises");
    matrix.follow(1 << CS);
    assert_eq!(matrix.picture().modules[0].rows[1], 0xa5);

    let mut wrong = Matrix::new([7, 8, 9], 1);
    assert_eq!(wrong.picture().state, State::Silent);
    wrong.spi([DIN, CLK], 1);
    assert_eq!(wrong.picture().state.text(), "SPI sends on D11 and D13. Wire DIN and CLK there");
}

#[test]
fn a_display_ignores_what_is_sent_to_another_one() {
    let (mut left, mut right) = (Matrix::new([CLK, 9, DIN], 1), on(1));
    left.follow(1 << 9 | 1 << CS);
    // The other display listens on pin 9, and this one keeps its CS high.
    for byte in [0x01, 0xff] {
        for matrix in [&mut left, &mut right] {
            matrix.follow(1 << CS);
            matrix.spi([DIN, CLK], byte);
        }
    }
    for matrix in [&mut left, &mut right] {
        matrix.follow(1 << 9 | 1 << CS);
    }
    assert_eq!(right.picture().modules[0].rows, [0; 8]);
    assert_eq!(left.chips[0].digits[0], 0xff);
}

#[test]
fn it_says_why_it_is_dark_or_odd() {
    let mut one = Matrix::new([CLK, CS, DIN], 1);
    let state = |matrix: &Matrix| matrix.picture().state;
    assert_eq!((state(&one), state(&one).good()), (State::Silent, None));
    one.follow(1 << DIN);
    one.follow(1 << DIN | 1 << CLK);
    assert_eq!(state(&one), State::NotTaken);
    // It wakes up shut down, with one row and the lowest brightness.
    send(&mut one, &[0x01ff]);
    assert_eq!((state(&one), one.picture().modules[0].rows), (State::Asleep, [0; 8]));
    send(&mut one, &[0x0c01]);
    assert_eq!((state(&one), one.picture().modules[0].rows[0]), (State::Rows(1), 0xff));
    assert_eq!(one.picture().modules[0].brightness, 1. / 32.);
    send(&mut one, &[0x0b07]);
    send(&mut one, &[0x09ff]);
    send(&mut one, &[0x0183]);
    assert_eq!((state(&one), one.picture().modules[0].rows[0]), (State::Digits, 0xf9), "3 with its point");
    send(&mut one, &[0x0900]);
    assert_eq!((state(&one).good(), one.picture().modules[0].rows[0]), (Some(true), 0x83));
    send(&mut one, &[0x0c00]);
    assert_eq!((state(&one), state(&one).good()), (State::ShutDown, None));
    // The test shows through a shutdown and changes nothing.
    send(&mut one, &[0x0f01]);
    assert_eq!((state(&one), one.picture().modules[0].rows), (State::Test, [0xff; 8]));
    send(&mut one, &[0x0f00]);
    assert_eq!(state(&one), State::ShutDown);

    let mut two = on(2);
    send(&mut two, &[0x0c00, 0x0000]);
    assert_eq!(state(&two), State::Partly { off: 1, all: 2 });
}

#[test]
fn many_bright_leds_need_more_than_usb() {
    let mut matrix = on(4);
    for row in 1..=8 {
        send(&mut matrix, &[row << 8 | 0xff; 4]);
    }
    let state = matrix.picture().state;
    assert_eq!((state.text().as_str(), state.good()), ("On · about 40 mA", Some(true)));
    send(&mut matrix, &[0x0a0f; 4]);
    let state = matrix.picture().state;
    assert_eq!((state.text().as_str(), state.good()), ("On · about 1.2 A, more than USB gives", Some(false)));
}

#[test]
fn a_turned_module_shows_everything_turned() {
    // Two dots below the corner at the top left, and half of a row at the bottom right.
    let module = Module { rows: [0x80, 0xc0, 0, 0, 0, 0, 0, 0x0f], brightness: 0.5 };
    for (turns, rows) in [
        (0, module.rows),
        // The corner is at the top right, and the half row on the left.
        (1, [0x03, 0x02, 0, 0, 0x80, 0x80, 0x80, 0x80]),
        (2, [0xf0, 0, 0, 0, 0, 0, 0x03, 0x01]),
        (3, [0x01, 0x01, 0x01, 0x01, 0, 0, 0x40, 0xc0]),
        (4, module.rows),
    ] {
        assert_eq!(module.turned(turns), Module { rows, ..module }, "{turns}");
        assert_eq!(module.turned(turns).turned(4 - turns), module);
    }
}
