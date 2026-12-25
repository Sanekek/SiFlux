use super::*;
use crate::live::{
    lcd::{self, Lcd},
    oled::{Oled, State},
};

const CLOCK: u8 = 19;

fn bus(addresses: &[u8]) -> Bus {
    let mut bus = Bus::default();
    for (id, address) in ["a", "b"].into_iter().zip(addresses) {
        bus.add(id.into(), *address, CLOCK, Box::new(Oled::new(16_000_000)));
    }
    bus
}

fn send(bus: &mut Bus, address: u8, bytes: &[u8]) -> bool {
    bus.act(0, I2c::Start);
    let known = bus.act(0, I2c::Address(address, false)).is_some();
    for byte in bytes {
        assert_eq!(bus.act(0, I2c::Write(*byte)).is_some(), known);
    }
    bus.act(0, I2c::Stop);
    known
}

fn states(bus: &mut Bus) -> Vec<State> {
    let state = |(_, picture)| match picture {
        Picture::Oled(picture) => picture.state,
        other => panic!("{other:?}"),
    };
    bus.pictures(0).map(state).collect()
}

#[test]
fn only_the_called_display_answers_and_listens() {
    let mut bus = bus(&[0x3c, 0x3d]);
    assert!(send(&mut bus, 0x3d, &[0, 0xaf]));
    assert_eq!(states(&mut bus), [State::Silent(Silence::Unused), State::NoPump]);
    // The status, and nobody at all after a stop.
    bus.act(0, I2c::Start);
    assert_eq!(bus.act(0, I2c::Address(0x3c, true)), Some(0));
    assert_eq!(bus.act(0, I2c::Read(false)), Some(0x40));
    bus.act(0, I2c::Stop);
    assert_eq!(bus.act(0, I2c::Read(false)), None);
    assert_eq!(bus.act(0, I2c::Write(0)), None);
}

#[test]
fn displays_at_one_address_show_the_same() {
    let mut bus = bus(&[0x3c, 0x3c]);
    send(&mut bus, 0x3c, &[0, 0xaf]);
    assert_eq!(states(&mut bus), [State::NoPump; 2]);
}

#[test]
fn other_displays_share_the_bus() {
    let mut bus = bus(&[0x3c]);
    bus.add("lcd".into(), 0x27, CLOCK, Box::new(Lcd::new(16_000_000)));
    let lcd = |bus: &mut Bus| match bus.pictures(0).last() {
        Some((_, Picture::Lcd(picture))) => (picture.state, picture.light),
        other => panic!("{other:?}"),
    };
    send(&mut bus, 0x3c, &[0, 0xaf]);
    assert_eq!(lcd(&mut bus), (lcd::State::Silent(Silence::Unused), true));
    // The adapter takes every byte of a transmission for its pins.
    send(&mut bus, 0x27, &[0x08, 0]);
    assert_eq!(lcd(&mut bus), (lcd::State::Waiting, false));
    bus.act(0, I2c::Address(0x27, true));
    assert_eq!(bus.act(0, I2c::Read(false)), Some(0));
}

#[test]
fn it_says_why_no_command_arrived() {
    let mut one = bus(&[0x3c]);
    assert!(!send(&mut one, 0x3d, &[0, 0xaf]));
    let text = |bus: &mut Bus| states(bus)[0].text();
    assert_eq!(text(&mut one), "The sketch calls 0x3D, this display is 0x3C");
    send(&mut one, 0x78, &[]);
    assert_eq!(text(&mut one), "The sketch calls 0x78. Arduino needs it without the last bit: 0x3C");
    // A scan for all addresses ends with others.
    (0..0x80).for_each(|address| _ = send(&mut one, address, &[]));
    assert_eq!(text(&mut one), "Answers at 0x3C, no commands yet");

    // With several displays, each names the address that was probably meant for it.
    let mut both = bus(&[0x3c]);
    both.add("lcd".into(), 0x27, CLOCK, Box::new(Lcd::new(16_000_000)));
    let texts = |bus: &mut Bus| -> Vec<String> {
        let text = |(_, picture)| match picture {
            Picture::Oled(picture) => picture.state.text(),
            Picture::Lcd(picture) => picture.state.text(),
            other => panic!("{other:?}"),
        };
        bus.pictures(0).map(text).collect()
    };
    send(&mut both, 0x10, &[]);
    assert!(texts(&mut both).iter().all(|text| text.starts_with("The sketch calls 0x10")));
    for _ in 0..2 {
        for address in [0x3f, 0x3d, 0x10] {
            send(&mut both, address, &[]);
        }
        let [oled, lcd] = &texts(&mut both)[..] else { panic!() };
        assert!(oled.contains("calls 0x3D") && lcd.contains("calls 0x3F"), "{oled} {lcd}");
    }

    // Both displays are fine if the sketch calls each at its own address.
    let mut two = bus(&[0x3c, 0x3d]);
    send(&mut two, 0x3c, &[0, 0xaf]);
    assert_eq!(states(&mut two)[1], State::Silent(Silence::Unused));

    let mut own = bus(&[0x3c]);
    for _ in 0..9 {
        assert_eq!(text(&mut own), "No data yet");
        own.follow(1 << CLOCK);
        own.follow(0);
    }
    assert_eq!(text(&mut own), "The sketch switches SDA and SCL itself. Use the Wire library");
}
