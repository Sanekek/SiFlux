use super::*;

const HZ: u64 = 16_000_000;
/// What libraries send to a module of 128 × 64 dots.
const SETUP: [u8; 13] = [0x8d, 0x14, 0x20, 0, 0xa1, 0xc8, 0xda, 0x12, 0x81, 0xcf, 0xa4, 0xa6, 0xaf];

fn commands(oled: &mut Oled, commands: &[u8]) {
    oled.begin();
    oled.write(0, 0);
    commands.iter().for_each(|byte| oled.write(0, *byte));
}

fn data(oled: &mut Oled, bytes: &[u8]) {
    oled.begin();
    oled.write(0, 0x40);
    bytes.iter().for_each(|byte| oled.write(0, *byte));
}

/// A display that is on and empty.
fn on() -> Oled {
    let mut oled = Oled::new(HZ);
    commands(&mut oled, &SETUP);
    data(&mut oled, &[0; 1024]);
    oled
}

fn shown(oled: &Oled) -> Box<[u128; 64]> {
    oled.picture(Silence::Unused).rows
}

fn state(oled: &Oled) -> State {
    oled.picture(Silence::Unused).state
}

/// Every lit dot as column and line, from the left and the top.
fn dots(oled: &Oled) -> Vec<(u32, usize)> {
    let rows = shown(oled);
    let lit = |line: usize| (0..128).filter(move |x| line < 64 && *x < 128).map(move |x| (x, line));
    (0..64).flat_map(lit).filter(|&(x, line)| rows[line] >> (127 - x) & 1 != 0).collect()
}

#[test]
fn columns_run_from_the_left_and_bits_from_the_top() {
    let mut oled = on();
    assert_eq!((state(&oled), dots(&oled)), (State::On, vec![]));
    data(&mut oled, &[0x81, 0x02]);
    commands(&mut oled, &[0x21, 126, 127, 0x22, 7, 7]);
    data(&mut oled, &[0x40, 0x80]);
    assert_eq!(dots(&oled), [(0, 0), (1, 1), (0, 7), (126, 62), (127, 63)]);
    assert_eq!(oled.picture(Silence::Unused).brightness, 208. / 256.);

    commands(&mut oled, &[0xa7]);
    assert_eq!(dots(&oled).len(), 128 * 64 - 5);
    commands(&mut oled, &[0xa5]);
    assert_eq!((dots(&oled).len(), state(&oled)), (128 * 64, State::AllOn));
    commands(&mut oled, &[0xa4, 0xa6, 0xae]);
    assert_eq!((dots(&oled).len(), state(&oled)), (0, State::Off));
}

#[test]
fn it_says_why_it_is_dark() {
    let mut oled = Oled::new(HZ);
    assert_eq!(state(&oled), State::Silent(Silence::Unused));
    assert_eq!(oled.picture(Silence::Found(0x3c)).state.text(), "Answers at 0x3C, no commands yet");
    commands(&mut oled, &[0x20, 0]);
    assert_eq!(state(&oled), State::Asleep);
    assert_eq!(oled.read(), 0x40);
    commands(&mut oled, &[0xaf]);
    assert_eq!((state(&oled), oled.read()), (State::NoPump, 0));
    assert!(dots(&oled).is_empty());
    // It starts with noise, which stays until the sketch writes all of it.
    commands(&mut oled, &[0x8d, 0x14, 0x20, 0]);
    assert_eq!(state(&oled), State::Noise);
    assert!((3000..5000).contains(&dots(&oled).len()));
    data(&mut oled, &[0; 1023]);
    assert_eq!(state(&oled), State::Noise);
    data(&mut oled, &[0]);
    assert_eq!(state(&oled), State::On);
}

#[test]
fn commands_wait_for_their_bytes_in_other_transmissions() {
    let mut oled = on();
    commands(&mut oled, &[0x81]);
    data(&mut oled, &[1]);
    commands(&mut oled, &[0]);
    assert_eq!(oled.picture(Silence::Unused).brightness, 1. / 256.);
    assert_eq!(dots(&oled), [(0, 0)]);
    // One byte each, with a control byte in front of every one.
    oled.begin();
    for byte in [0x80, 0xb1, 0x80, 0x05, 0x80, 0x10, 0xc0, 0x01, 0x40, 0x02, 0x04] {
        oled.write(0, byte);
    }
    assert_eq!(dots(&oled), [(0, 0), (5, 8), (6, 9), (7, 10)]);
}

#[test]
fn each_mode_goes_its_own_way() {
    for (mode, expected) in [
        (0, [(10, 8), (11, 8), (10, 16), (11, 16), (10, 8)]),
        (1, [(10, 8), (10, 16), (11, 8), (11, 16), (10, 8)]),
    ] {
        for count in 1..=5 {
            let mut oled = on();
            commands(&mut oled, &[0x20, mode, 0x21, 10, 11, 0x22, 1, 2]);
            data(&mut oled, &[vec![0; count - 1], vec![1]].concat());
            assert_eq!(dots(&oled), [expected[count - 1]], "mode {mode}, {count} bytes");
        }
    }
    // A line in page mode starts again where it began.
    let mut oled = on();
    commands(&mut oled, &[0x20, 2, 0xb3, 0x0e, 0x17]);
    data(&mut oled, &[1, 2, 4]);
    assert_eq!(dots(&oled), [(127, 25), (126, 26)]);
}

#[test]
fn the_picture_turns_and_moves_as_in_the_datasheet() {
    let with = |settings: &[u8]| {
        let mut oled = on();
        commands(&mut oled, settings);
        data(&mut oled, &[1]);
        dots(&oled)
    };
    assert_eq!(with(&[0xa0, 0xc0]), [(127, 63)], "upside down");
    assert_eq!(with(&[0xa0]), [(127, 0)], "mirrored");
    assert_eq!(with(&[0xc0]), [(0, 63)]);
    // Tables 10-1 and 10-2.
    assert_eq!(with(&[0x48]), [(0, 56)]);
    assert_eq!(with(&[0xd3, 8]), [(0, 56)]);
    assert_eq!(with(&[0xc0, 0xd3, 8]), [(0, 7)]);
    assert_eq!(with(&[0xa8, 47, 0xd3, 8]), [(0, 8)]);

    // The segments of old bytes stay as they are.
    let mut oled = on();
    data(&mut oled, &[1]);
    commands(&mut oled, &[0xa0]);
    assert_eq!(dots(&oled), [(0, 0)]);
}

#[test]
fn the_setup_of_a_smaller_display_leaves_gaps() {
    let mut oled = on();
    commands(&mut oled, &[0xa8, 31, 0xda, 0x02]);
    data(&mut oled, &[0xff]);
    let lines: Vec<_> = dots(&oled).into_iter().map(|(_, line)| line).collect();
    assert_eq!(lines, (0..8).map(|line| 2 * line + lines[0]).collect::<Vec<_>>());
    assert_eq!(state(&oled).text(), "Shows 32 of 64 lines. Set the sketch to 128 x 64");
    commands(&mut oled, &[0xa8, 63]);
    assert_eq!(state(&oled), State::Mixed);
}

#[test]
fn it_scrolls_to_both_sides_and_up() {
    // Five frames of 54 × 64 clocks at 370 kHz.
    let step = (5. * 54. * 64. / 370_000. * HZ as f64) as u64;
    let moved = |setup: &[u8], steps: u64| {
        let mut oled = on();
        commands(&mut oled, &[0x21, 20, 20, 0x22, 2, 3]);
        data(&mut oled, &[1, 1]);
        commands(&mut oled, setup);
        commands(&mut oled, &[0x2f]);
        oled.advance(step * steps + step / 2);
        dots(&oled)
    };
    assert_eq!(moved(&[0x26, 0, 0, 0, 2, 0, 0xff], 3), [(23, 16), (20, 24)]);
    assert_eq!(moved(&[0x27, 0, 0, 0, 7, 0, 0xff], 21), [(127, 16), (127, 24)]);
    assert_eq!(moved(&[0xa3, 0, 64, 0x29, 0, 0, 0, 7, 1], 20), [(40, 4), (40, 60)]);
    // Lines above the area stand still, and stopping puts the others back.
    let mut oled = on();
    commands(&mut oled, &[0x21, 0, 0, 0x22, 0, 1]);
    data(&mut oled, &[1, 1]);
    commands(&mut oled, &[0xa3, 8, 56, 0x2a, 0, 0, 0, 0, 2, 0x2f]);
    oled.advance(step * 3 / 2);
    assert_eq!(dots(&oled), [(127, 0), (0, 62)]);
    commands(&mut oled, &[0x2e]);
    assert_eq!(dots(&oled), [(127, 0), (0, 8)]);
}

#[test]
fn any_bytes_leave_it_working() {
    let mut random = 1_u32;
    let mut oled = Oled::new(HZ);
    for n in 0..200_000 {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        if random.is_multiple_of(16) {
            oled.begin();
            oled.write(n * 1000, if random & 0x100 != 0 { 0x40 } else { 0 });
        }
        oled.write(n * 1000, (random >> 24) as u8);
        if n % 100 == 0 {
            oled.picture(Silence::Unused);
        }
    }
}
