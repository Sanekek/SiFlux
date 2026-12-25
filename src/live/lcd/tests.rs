use super::*;

const HZ: u64 = 16_000_000;

/// A display with a clock that runs as fast as I2C at 100 kHz.
struct Bench {
    lcd: Lcd,
    cycle: u64,
    /// The backlight, which every byte repeats.
    light: u8,
}

impl Bench {
    fn new() -> Self {
        Self { lcd: Lcd::new(HZ), cycle: 0, light: LIGHT }
    }

    fn pins(&mut self, pins: u8) {
        self.cycle += HZ / 10_000;
        self.lcd.write(self.cycle, pins | self.light);
    }

    /// Four bits with a pulse of ENABLE, as every library sends them.
    fn half(&mut self, bits: u8, kind: u8) {
        for enable in [0, ENABLE, 0] {
            self.pins(bits & 0xf0 | kind | enable);
        }
    }

    fn byte(&mut self, byte: u8, kind: u8) {
        self.half(byte, kind);
        self.half(byte << 4, kind);
    }

    fn command(&mut self, command: u8) {
        self.byte(command, 0);
        if command < 4 {
            self.cycle += HZ / 500;
        }
    }

    fn text(&mut self, text: &str) {
        text.bytes().for_each(|byte| self.byte(byte, DATA));
    }

    /// The start of figure 24 in the datasheet.
    fn wake(&mut self) {
        [0x30, 0x30, 0x30, 0x20].into_iter().for_each(|bits| self.half(bits, 0));
    }

    /// On and empty.
    fn on() -> Self {
        let mut bench = Self::new();
        bench.wake();
        [0x28, 0x0c, 0x01, 0x06].into_iter().for_each(|command| bench.command(command));
        bench
    }

    fn picture(&mut self) -> Picture {
        match self.lcd.picture(self.cycle, Silence::Unused) {
            display::Picture::Lcd(picture) => picture,
            other => panic!("{other:?}"),
        }
    }

    fn state(&mut self) -> State {
        self.picture().state
    }

    /// The letters that a line shows, by their dots.
    fn line(&mut self, line: usize) -> String {
        let letter = |dots: &[u8; 8]| {
            let code = LETTERS.iter().position(|letter| letter.to_be_bytes() == *dots);
            code.map_or('?', |code| char::from(code as u8 + b' '))
        };
        self.picture().characters[line].iter().map(letter).collect::<String>().trim_end().into()
    }
}

#[test]
fn text_stands_where_the_sketch_puts_it() {
    let mut bench = Bench::on();
    assert_eq!(bench.state(), State::On);
    bench.text("Hello, 123!");
    bench.command(0x80 | 0x4e);
    bench.text("ok~");
    assert_eq!([bench.line(0), bench.line(1)], ["Hello, 123!".into(), format!("{:14}ok", "")]);
    let shown = bench.picture();
    assert!(shown.light && !shown.boxes);
    // An H, whose last line is for the cursor.
    assert_eq!(shown.characters[0][0], [0x11, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11, 0]);

    // The arrow is right of the glass, until the picture moves.
    bench.command(0x18);
    assert_eq!([bench.line(0), bench.line(1)], ["ello, 123!".into(), format!("{:13}ok~", "")]);
    bench.command(0x1c);
    bench.command(0x1c);
    assert_eq!(bench.line(0), " Hello, 123!");
    bench.command(0x02);
    assert_eq!(bench.line(0), "Hello, 123!");
    bench.command(0x01);
    assert_eq!([bench.line(0), bench.line(1)], ["", ""]);
}

#[test]
fn a_line_has_forty_places_and_leads_to_the_other() {
    let mut bench = Bench::on();
    bench.text(&"a".repeat(40));
    bench.text("b");
    assert_eq!([bench.line(0), bench.line(1)], ["a".repeat(16), "b".into()]);
    bench.text(&"b".repeat(39));
    bench.text("c");
    assert_eq!(bench.line(0), format!("c{}", "a".repeat(15)));
    // The other way.
    bench.command(0x04);
    bench.command(0x80);
    bench.text("de");
    bench.command(0x18);
    assert_eq!(bench.lcd.address, 0x66);
    for _ in 0..38 {
        bench.command(0x18);
    }
    assert_eq!([bench.line(0), bench.line(1)], [format!("ad{}", "a".repeat(14)), format!("e{}", "b".repeat(15))]);
}

#[test]
fn text_can_push_the_picture() {
    let mut bench = Bench::on();
    bench.command(0x07);
    bench.command(0x80 | 16);
    bench.text("abc");
    assert_eq!(bench.line(0), format!("{:13}abc", ""));
    bench.command(0x05);
    bench.text("d");
    assert_eq!(bench.line(0), format!("{:14}ab", ""));
}

#[test]
fn custom_characters_change_where_they_are_shown() {
    let mut bench = Bench::on();
    bench.text("\u{2}\u{a}");
    bench.command(0x40 | 2 << 3);
    let heart = [0, 0x0a, 0x1f, 0x1f, 0x0e, 0x04, 0, 0];
    heart.into_iter().for_each(|dots| bench.byte(dots, DATA));
    let shown = bench.picture();
    assert_eq!((shown.characters[0][0], shown.characters[0][1]), (heart, heart));
    assert_eq!(shown.state, State::On);
    // The usual mistake: without a new place, a text continues there.
    bench.text("Hi");
    assert_eq!((bench.state(), bench.line(0).as_str()), (State::Astray, "??"));
    assert!(bench.state().text().contains("setCursor()"));
    bench.command(0x80);
    assert_eq!(bench.state(), State::On);
}

#[test]
fn the_cursor_blinks_on_time() {
    let mut bench = Bench::on();
    bench.text("A");
    bench.command(0x0e);
    assert_eq!(bench.picture().characters[0][1], [0, 0, 0, 0, 0, 0, 0, FULL]);
    bench.command(0x0d);
    let period = bench.lcd.cycles(BLINK);
    assert_eq!(period, 6_068_144);
    for (at, dots) in [(4, [0; 8]), (5, [FULL; 8]), (6, [0; 8])] {
        bench.cycle = at * period + 1;
        assert_eq!(bench.picture().characters[0][1], dots, "{at}");
    }
    bench.command(0x08);
    assert_eq!((bench.state(), bench.line(0).as_str()), (State::Off, ""));
}

#[test]
fn it_says_what_the_setup_forgot() {
    let mut bench = Bench::new();
    let first = bench.picture();
    // The usual row of boxes.
    assert!(first.boxes && first.light && first.state == State::Silent(Silence::Unused));
    bench.light = 0;
    bench.pins(0);
    assert_eq!((bench.state(), bench.state().good()), (State::Waiting, None));
    assert!(!bench.picture().light);
    bench.text("Hi");
    assert_eq!((bench.state(), bench.line(0).as_str()), (State::Skipped, ""));

    let mut dark = Bench::new();
    dark.light = 0;
    dark.wake();
    // For one line, only the first is driven.
    [0x20, 0x0c, 0x01].into_iter().for_each(|command| dark.command(command));
    dark.text(&"a".repeat(80));
    dark.text("b");
    assert_eq!([dark.line(0), dark.line(1)], [format!("b{}", "a".repeat(15)), "".into()]);
    assert_eq!((dark.state(), dark.picture().boxes), (State::OneLine, true));
    dark.command(0x28);
    assert_eq!((dark.state(), dark.picture().boxes), (State::Unlit, false));
    dark.pins(LIGHT);
    assert_eq!(dark.state(), State::On);
    dark.pins(0);
    assert_eq!((dark.state(), dark.state().good()), (State::Dark, None));
}

#[test]
fn it_is_busy_after_each_command() {
    let mut bench = Bench::on();
    bench.text("ab");
    // Without a pause, the display still clears itself.
    bench.byte(0x01, 0);
    bench.text("cde");
    assert_eq!(bench.state(), State::Rushed);
    assert_eq!(bench.line(0), "e");
}

#[test]
fn the_adapter_tells_the_levels_of_its_pins() {
    let mut bench = Bench::on();
    bench.text("K");
    let mut read = |kind: u8, wait: u64| {
        bench.cycle += wait;
        let mut byte = 0;
        for _ in 0..2 {
            bench.pins(0xf0 | READ | kind);
            bench.pins(0xf0 | READ | ENABLE | kind);
            byte = byte << 4 | bench.lcd.read(bench.cycle) >> 4;
        }
        bench.pins(0xf0 | READ | kind);
        byte
    };
    assert_eq!(read(0, HZ), 1);
    assert_eq!(read(DATA, 0), b' ');
    assert_eq!(read(0, 0), 2);
    bench.command(0x80);
    let mut data = [0, 0];
    for half in &mut data {
        bench.pins(0xf0 | READ | ENABLE | DATA);
        *half = bench.lcd.read(bench.cycle);
        bench.pins(0xf0 | READ | DATA);
    }
    // The other pins keep what was written, except the one of the backlight.
    assert_eq!(data, [0x47, 0xb7]);
    // A low output stays low.
    bench.pins(0x10);
    assert_eq!(bench.lcd.read(bench.cycle), 0x10);
    // The busy flag, right after a command that takes long.
    bench.byte(0x01, 0);
    bench.pins(0xf0 | READ | ENABLE);
    assert_eq!(bench.lcd.read(bench.cycle) >> 4, 8);
}
