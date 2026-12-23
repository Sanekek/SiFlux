//! Every test drives the real chip through the debugger with a compiled sketch, on two chips with
//! different return addresses.
use super::*;
use siflux_avr::{Chip, Pin, Stop as Ran};

pub(in crate::live) const UNO: &[u8] = include_bytes!("../../../fixtures/debugger/uno.elf");
const MEGA: &[u8] = include_bytes!("../../../fixtures/debugger/mega.elf");
const SOURCE: &str = include_str!("../../../fixtures/debugger/blink.cpp");
const MOTOR: &str = "libraries/Motor/motor.cpp";
const SECOND: u64 = 16_000_000;

/// The number of the line that contains this text.
fn line(text: &str) -> u32 {
    SOURCE.lines().position(|l| l.contains(text)).expect("a line of the sketch") as u32 + 1
}

pub(in crate::live) fn at(text: &str) -> Position {
    ("blink.ino".into(), line(text))
}

/// The program memory that an ELF file loads, which the build normally converts to a HEX file.
pub(in crate::live) fn flash(elf: &[u8]) -> Vec<u8> {
    let long = |at: usize| u32::from_le_bytes(elf[at..at + 4].try_into().unwrap()) as usize;
    let count = usize::from(u16::from_le_bytes([elf[44], elf[45]]));
    let mut flash = vec![];
    for header in (0..count).map(|n| long(28) + 32 * n).filter(|&h| long(h) == 1 && long(h + 16) != 0) {
        let (from, to, size) = (long(header + 4), long(header + 12), long(header + 16));
        flash.resize(flash.len().max(to + size), 0xff);
        flash[to..to + size].copy_from_slice(&elf[from..from + size]);
    }
    flash
}

struct Bench<'a> {
    link: &'a Link,
    avr: Avr,
    debugger: Debugger<'a>,
}

impl<'a> Bench<'a> {
    fn new(elf: &'a [u8], link: &'a Link, breakpoints: &[Position]) -> Self {
        let chip = if elf == UNO { Chip::Atmega328p } else { Chip::Atmega2560 };
        let mut avr = Avr::new(chip, SECOND as u32, &flash(elf)).unwrap();
        link.set_breakpoints(breakpoints.iter().cloned().collect());
        let debugger = Debugger::new(elf, link, &mut avr).unwrap();
        Self { link, avr, debugger }
    }

    /// Run like a live session does, at most for a simulated second.
    fn run(&mut self) -> Option<Stop> {
        let end = self.avr.cycle() + SECOND;
        while self.avr.cycle() < end {
            let block = self.avr.cycle() + SECOND / 100;
            loop {
                match self.avr.run(&mut (), block) {
                    Ok(Ran::Time) => break,
                    Ok(Ran::Breakpoint) => {
                        if let Some(reason) = self.debugger.reached(&mut self.avr) {
                            return Some(self.debugger.stop(&self.avr, reason, None));
                        }
                    }
                    Err(e) => {
                        return Some(self.debugger.stop(&self.avr, Reason::Crash(e.to_string()), Some(e.at())));
                    }
                }
            }
        }
        None
    }

    fn command(&mut self, command: Command) -> Option<Stop> {
        self.link.command(command);
        assert!(self.debugger.follow(&mut self.avr));
        self.run()
    }
}

/// `function:line` of every function on the stack.
fn stack(stop: &Stop) -> String {
    let frame = |f: &Frame| match &f.position {
        Some((_, line)) => format!("{}:{line}", f.function),
        None => f.function.clone(),
    };
    stop.frames.iter().map(frame).collect::<Vec<_>>().join(" ")
}

fn text(variables: &[Variable], name: &str) -> String {
    let variable = variables.iter().find(|v| v.name == name).unwrap_or_else(|| panic!("no variable {name}"));
    variable.value.clone().unwrap_or_else(|| "-".into())
}

/// Run a test on both chips.
fn on_both(test: impl Fn(&'static [u8])) {
    [UNO, MEGA].into_iter().for_each(test);
}

#[test]
fn a_step_over_follows_the_lines_of_one_function() {
    on_both(|elf| {
        let link = Link::default();
        let mut bench = Bench::new(elf, &link, &[at("calls++")]);
        let stop = bench.run().unwrap();
        assert_eq!((stop.reason, stop.frames.len()), (Reason::Breakpoint, 2));
        link.set_breakpoints(BTreeSet::new());
        bench.debugger.update(&mut bench.avr);
        let (head, body) = (line("for (int i"), line("total += twice"));
        let rest =
            ["counter = sum(3)", "motor.set(", "add(total", "_delay_ms(1)", "PORTB =", "if (PIND"].map(line);
        let mut expected = vec![head, body, head, body, head, body, head];
        expected.extend(rest);
        let mut lines = vec![];
        for _ in 0..expected.len() {
            let stop = bench.command(Command::Over).unwrap();
            assert_eq!((stop.reason, stop.frames.len()), (Reason::Step, 2));
            lines.push(stop.frames[0].position.clone().unwrap().1);
        }
        assert_eq!(lines, expected);
        // The end of loop(), and then main(), which is part of this sketch. Its endless loop is one
        // line, so every step is one round.
        let after: Vec<_> = (0..4).map(|_| stack(&bench.command(Command::Over).unwrap())).collect();
        let main = format!("main:{}", line("    loop();"));
        let end = format!("loop:{} {main}", line("counter = overflow") + 1);
        assert_eq!(after, [end, main.clone(), main.clone(), main]);
    });
}

#[test]
fn a_step_into_enters_functions_and_shows_every_call_of_a_recursion() {
    on_both(|elf| {
        let link = Link::default();
        let mut bench = Bench::new(elf, &link, &[at("counter = sum(3)")]);
        let stop = bench.run().unwrap();
        let outer = format!("loop:{} main:{}", line("counter = sum(3)"), line("    loop();"));
        assert_eq!(stack(&stop), outer);
        let (test, again) = (line("if (n == 0)"), line("return n + sum"));
        let stops: Vec<_> = (0..4).map(|_| bench.command(Command::Into).unwrap()).collect();
        assert_eq!(stack(&stops[0]), format!("sum:{test} {outer}"));
        assert_eq!(stack(&stops[3]), format!("sum:{again} sum:{again} {outer}"));
        // Every waiting call has its own n.
        let n: Vec<_> = stops[3].frames[..2].iter().map(|f| text(&f.variables, "n")).collect();
        assert_eq!(n, ["2", "3"]);
        // Over runs the inner calls, and Out leaves only one of them.
        let stop = bench.command(Command::Over).unwrap();
        assert_eq!(stack(&stop), format!("sum:{} sum:{again} {outer}", again + 1));
        let stop = bench.command(Command::Out).unwrap();
        assert_eq!(stack(&stop), format!("sum:{again} {outer}"));
        let stop = bench.command(Command::Out).unwrap();
        assert_eq!(stack(&stop), outer);
        // A small function that the compiler merged into its caller, in a file of a library.
        let stop = bench.command(Command::Into).unwrap();
        assert_eq!(stop.frames[0].function, "Motor::get");
        assert_eq!(stop.frames[0].position, Some(("libraries/Motor/motor.h".into(), 9)));
        assert_eq!(stop.frames[1].position, Some(at("motor.set(")));
        assert_eq!(text(&stop.frames[0].variables, "now"), "1");
        let stop = bench.command(Command::Out).unwrap();
        assert_eq!((&*stop.frames[0].function, &stop.frames[0].position), ("loop", &Some(at("motor.set("))));
    });
}

#[test]
fn breakpoints_move_to_the_next_line_with_code() {
    on_both(|elf| {
        let link = Link::default();
        let below = ("blink.ino".to_owned(), 5000);
        let set: Position = (MOTOR.into(), 5);
        let elsewhere: Position = ("other.cpp".into(), 1);
        // A comment, the head of a function, a library and nowhere.
        let wanted = [at("// Makes the"), at("int sum(int n)"), set.clone(), below.clone(), elsewhere.clone()];
        let mut bench = Bench::new(elf, &link, &wanted);
        let places = link.state().breakpoints.clone();
        // The only line of keep() has no code of its own, so it stops at the closing brace.
        assert_eq!(places[&at("// Makes the")], Some(line("asm volatile") + 1));
        assert_eq!(places[&at("int sum(int n)")], Some(line("if (n == 0)")));
        assert_eq!((places[&set], places[&below], places[&elsewhere]), (Some(6), None, None));
        let mut seen = BTreeSet::new();
        for _ in 0..20 {
            let stop = bench.command(Command::Continue).unwrap();
            assert_eq!(stop.reason, Reason::Breakpoint);
            seen.insert(stop.frames[0].function.clone());
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["Motor::set", "keep", "sum"]);
        // Without them it runs on.
        link.set_breakpoints(BTreeSet::new());
        assert!(!bench.debugger.follow(&mut bench.avr));
        assert_eq!(bench.command(Command::Continue), None);
    });
}

#[test]
fn an_interrupt_shows_what_it_interrupted_and_does_not_disturb_steps() {
    on_both(|elf| {
        let link = Link::default();
        let mut bench = Bench::new(elf, &link, &[at("  ticks++")]);
        for _ in 0..8 {
            let stop = bench.command(Command::Continue).unwrap();
            let names: Vec<_> = stop.frames.iter().map(|f| &*f.function).collect();
            assert!(names[0].starts_with("ISR (vector "), "{names:?}");
            assert_eq!(names.last(), Some(&"main"), "{names:?}");
            assert!(stop.frames[1..].iter().any(|f| f.position.is_some()));
        }
        // From inside of it, Out leads back to the sketch.
        let stop = bench.command(Command::Out).unwrap();
        assert!(!stop.frames[0].function.starts_with("ISR"), "{stop:?}");
        link.set_breakpoints(BTreeSet::new());
        bench.debugger.update(&mut bench.avr);
        for i in 0..400 {
            let stop = bench.command(if i % 3 == 0 { Command::Over } else { Command::Into }).unwrap();
            assert!(!stop.frames[0].function.starts_with("ISR"), "{stop:?}");
        }
    });
}

#[test]
fn a_pause_inside_delay_shows_the_line_that_waits() {
    on_both(|elf| {
        let link = Link::default();
        let mut bench = Bench::new(elf, &link, &[at("_delay_ms(1)")]);
        bench.run().unwrap();
        let later = bench.avr.cycle() + 5000;
        assert_eq!(bench.avr.run(&mut (), later), Ok(Ran::Time));
        let stop = bench.debugger.stop(&bench.avr, Reason::Pause, None);
        assert_eq!((&*stop.frames[0].function, &stop.frames[0].position), ("loop", &Some(at("_delay_ms(1)"))));
        let stop = bench.command(Command::Over).unwrap();
        assert_eq!(stop.frames[0].position, Some(at("PORTB =")));
    });
}

#[test]
fn a_step_before_the_start_leads_to_the_first_line_of_setup() {
    on_both(|elf| {
        let link = Link::default();
        link.command(Command::Over);
        let stop = Bench::new(elf, &link, &[]).run().unwrap();
        assert_eq!((stop.reason, &stop.frames[0].position), (Reason::Step, &Some(at("action = twice"))));
    });
}

#[test]
fn variables_read_like_the_sketch() {
    on_both(|elf| {
        let link = Link::default();
        let mut bench = Bench::new(elf, &link, &[at("into += from.x")]);
        let stop = bench.run().unwrap();
        bench.debugger.publish(&bench.avr, None);
        let globals = link.state().globals.clone();
        for (name, kind, value) in [
            ("counter", "int", "6"),
            ("total", "long", "100006"),
            ("ratio", "float", "1.5"),
            ("ready", "bool", "true"),
            ("letter", "char", "'A' 65"),
            ("text", "char[8]", r#""h\n""#),
            ("mode", "Mode", "RUNNING"),
            ("grid", "int[2][3]", "{{1, 2, 3}, {4, 5, 6}}"),
            ("message", "char*", r#""ok""#),
            ("action", "function*", "twice"),
            ("table", "uint8_t[3]", "{9, 8, 7}"),
            ("name", "String", r#""h""#),
            ("unused", "int", "-"),
            ("motor", "Motor", "{pin: 3, speed: 6}"),
            ("Motor::count", "int", "1"),
        ] {
            let kinds = globals.iter().find(|v| v.name == name).map(|v| &*v.kind);
            assert_eq!((kinds, &*text(&globals, name)), (Some(kind), value), "{name}");
        }
        let selected = globals.iter().find(|v| v.name == "selected").unwrap();
        assert!(selected.value.as_ref().unwrap().starts_with("0x"));
        let members: Vec<_> = selected.children.iter().map(|v| v.value.as_deref().unwrap()).collect();
        assert_eq!(members[..4], ["-5", "6", "7", "8"]);
        // The list of points is a circle.
        assert!(selected.children[4].children[4].children.is_empty());

        let locals = &stop.frames[0].variables;
        assert_eq!((stop.frames[0].function.as_str(), text(locals, "copy")), ("add", r#""abcdef""#.into()));
        // Half of its address is overwritten here, which the compiler does not say.
        assert_eq!((text(locals, "into"), locals[0].kind.as_str()), ("-".into(), "long&"));
        assert!(text(locals, "from").starts_with("{x: -5, y: 6, low: 7, high: 8, next: 0x"));
        assert_eq!(text(&stop.frames[1].variables, "calls"), "1");
    });
}

/// Everything that these variables show while a function runs line by line.
fn shown(elf: &'static [u8], from: &str, names: &[&str]) -> Vec<Vec<String>> {
    let link = Link::default();
    let mut bench = Bench::new(elf, &link, &[at(from)]);
    let mut stop = bench.run().unwrap();
    let function = stop.frames[0].function.clone();
    let mut shown = vec![BTreeSet::new(); names.len()];
    while stop.frames[0].function == function {
        for (seen, name) in shown.iter_mut().zip(names) {
            seen.insert(text(&stop.frames[0].variables, name));
        }
        stop = bench.command(Command::Over).unwrap();
    }
    shown.into_iter().map(Vec::from_iter).collect()
}

#[test]
fn a_variable_whose_registers_are_reused_never_shows_something_else() {
    on_both(|elf| {
        // "-" proves that the compiler did reuse the registers.
        assert_eq!(shown(elf, "history[ticks & 3] =", &["value", "all"]), [vec!["-", "-7"], vec!["-", "-7", "0"]]);
        assert_eq!(
            shown(elf, "long wide =", &["value", "wide", "half"]),
            [["-", "300"], ["-", "210000"], ["-", "512"]]
        );
    });
}

#[test]
fn a_crash_shows_where_it_happened() {
    on_both(|elf| {
        let link = Link::default();
        let mut bench = Bench::new(elf, &link, &[]);
        bench.avr.drive(Pin::new('D', 2), Some(true));
        let stop = bench.run().unwrap();
        assert!(matches!(&stop.reason, Reason::Crash(why) if why.contains("stack")), "{:?}", stop.reason);
        assert_eq!(stop.frames[0].function, "overflow");
        assert!(stop.frames.len() > 10);
        let depth = text(&stop.frames[1].variables, "n").parse::<usize>().unwrap();
        assert_eq!(depth + 4, stop.frames.len(), "one more call was starting: {}", stack(&stop));
    });
}

#[test]
fn damaged_debug_information_never_stops_the_desktop() {
    let link = Link::default();
    let program = flash(UNO);
    let check = |elf: &[u8]| {
        let mut avr = Avr::new(Chip::Atmega328p, SECOND as u32, &program).unwrap();
        link.set_breakpoints(BTreeSet::from([at("calls++")]));
        if let Ok(mut debugger) = Debugger::new(elf, &link, &mut avr) {
            avr.run(&mut (), 20_000).unwrap();
            let _ = debugger.stop(&avr, Reason::Pause, None);
            link.command(Command::Into);
            debugger.follow(&mut avr);
        }
    };
    for end in (0..UNO.len()).step_by(499) {
        check(&UNO[..end]);
    }
    let mut seed = 1u32;
    let mut random = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize
    };
    for _ in 0..400 {
        let mut elf = UNO.to_vec();
        for _ in 0..8 {
            let at = random() % elf.len();
            elf[at] = random() as u8;
        }
        check(&elf);
    }
}

#[test]
fn only_files_of_the_project_have_names() {
    for (path, name) in [
        ("/home/me/runs/desktop-1/work/blink/blink.ino", Some("blink.ino")),
        ("C:/Users/me/runs/desktop-1/work/sketches/12A0/sketch/motor.h", Some("motor.h")),
        ("/tmp/work/libraries/Servo/src/avr/Servo.cpp", Some("libraries/Servo/src/avr/Servo.cpp")),
        ("/tmp/work/sketches/12A0/sketch/blink.ino.cpp", None),
        ("/opt/tools/hardware/avr/cores/arduino/main.cpp", None),
    ] {
        assert_eq!(project_file(path).as_deref(), name);
    }
}

#[test]
fn the_desktop_wakes_a_stopped_sketch() {
    let link = Link::default();
    let mut bench = Bench::new(UNO, &link, &[at("calls++")]);
    let version = link.state().version;
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| link.wait());
        link.wake();
        waiting.join().unwrap();
    });
    link.command(Command::Pause);
    assert!(bench.debugger.poll(&mut bench.avr));
    let stop = bench.run();
    bench.debugger.publish(&bench.avr, stop.clone());
    // Changing breakpoints keeps the stop.
    link.set_breakpoints(BTreeSet::new());
    assert!(!bench.debugger.follow(&mut bench.avr));
    let state = link.state();
    assert_eq!((state.stop == stop, state.breakpoints.is_empty()), (true, true));
    assert!(state.version > version);
    link.command(Command::Continue);
    assert!(bench.debugger.follow(&mut bench.avr));
    assert_eq!(link.state().stop, None);
}
