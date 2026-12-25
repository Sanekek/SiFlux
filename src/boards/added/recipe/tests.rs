use super::*;
use crate::boards::added::{self, tests::Tools};
use std::path::PathBuf;

const BOARDS: &str = "menu.cpu=Processor\nmenu.clock=Clock\nmenu.boot=Bootloader\n\
red.name=Red\nred.upload.tool=avrdude\nred.upload.protocol=arduino\nred.upload.maximum_size=32256\n\
red.upload.speed=115200\nred.build.mcu=atmega328p\n\
big.name=Big\nbig.upload.tool=other\nbig.upload.tool.default=arduino:avrdude\nbig.upload.protocol=wiring\n\
big.upload.maximum_size=253952\nbig.upload.speed=115200\nbig.build.mcu=ATmega2560\n\
mini.name=Mini\nmini.upload.tool=avrdude\nmini.upload.speed={upload.default_speed}\n\
mini.menu.boot.uart0=Yes\nmini.menu.boot.uart0.upload.maximum_size=32384\n\
mini.menu.boot.uart0.upload.protocol=urclock\nmini.menu.boot.none=No\n\
mini.menu.boot.none.upload.maximum_size=32768\n\
mini.menu.clock.16=16 MHz\nmini.menu.clock.16.upload.default_speed=115200\n\
mini.menu.clock.8=8 MHz\nmini.menu.clock.8.upload.default_speed=57600\n\
mini.menu.clock.odd=Odd\nmini.menu.clock.odd.upload.default_speed=250000\n\
mini.menu.hidden.p.build.mcu=atmega328p\nmini.menu.hidden.x=X\nmini.menu.hidden.x.build.mcu=attiny85\n\
usb.name=Usb\nusb.upload.tool=avrdude\nusb.upload.protocol=avr109\nusb.upload.maximum_size=28672\n\
usb.upload.speed=57600\nusb.upload.use_1200bps_touch=true\nusb.build.mcu=atmega32u4\nusb.build.vid=0x1b4f\n\
usb.menu.cpu.8=8 MHz\nusb.menu.cpu.8.build.pid.0=0x9203\nusb.menu.cpu.8.build.pid.1=0x9204\n\
usb.menu.cpu.8.build.pid=0x9204\nusb.menu.cpu.16=16 MHz\nusb.menu.cpu.16.build.pid.0=0x9205\n\
usb.menu.cpu.16.build.pid.1=0x9206\nusb.menu.cpu.16.build.pid=0x9206\n";

fn board(text: &str) -> Board {
    text.parse().unwrap()
}

fn spec(text: &str) -> Option<UploadSpec> {
    upload_spec(board(text))
}

#[test]
fn board_files_say_how_to_upload() {
    let tools = Tools::new("recipes");
    tools.add("maker", "1", &[("boards.txt", BOARDS)]).unwrap();
    added::load(&tools.root);
    let mini =
        |baud| UploadSpec { mcu: "atmega328p", protocol: "urclock", baud, start: Start::LongPulse, room: 32384 };
    assert_eq!(spec("maker:avr:red"), Some(UploadSpec { protocol: "arduino", room: 32256, ..mini(115200) }));
    let mega =
        UploadSpec { mcu: "atmega2560", protocol: "wiring", baud: 115200, start: Start::ShortPulse, room: 253952 };
    assert_eq!(spec("maker:avr:big"), Some(mega));
    // The settings count, also those that SiFlux cannot offer. Those take what Arduino takes by itself.
    assert_eq!(spec("maker:avr:mini"), Some(mini(115200)));
    assert_eq!(spec("maker:avr:mini:clock=8"), Some(mini(57600)));
    // Without a bootloader, or at a speed that not every system has, only the file is left.
    assert_eq!((spec("maker:avr:mini:boot=none"), spec("maker:avr:mini:clock=odd")), (None, None));
    assert_eq!(board("maker:avr:red").uploads(), cfg!(target_os = "linux"));
    assert!(!board("maker:avr:mini:boot=none").uploads() && !board("gone:avr:red").uploads());
    for fixed in crate::boards::fixed() {
        assert!(fixed.uploads() && upload_spec(fixed).is_none());
    }
}

#[test]
fn only_known_values_reach_an_upload() {
    let tools = Tools::new("unknown");
    let red = &BOARDS[BOARDS.find("red.name").unwrap()..BOARDS.find("big.name").unwrap()];
    for (from, to) in [
        ("tool=avrdude", "tool=bossac"),
        ("tool=avrdude", "tool=my_avrdude"),
        ("protocol=arduino", "protocol=usbasp"),
        ("protocol=arduino", "protocol=arduino -F"),
        ("protocol=arduino", "protocol="),
        ("protocol=arduino", "protocol=avr109"),
        ("protocol=arduino", "protocol=arduino\nred.upload.use_1200bps_touch=true"),
        ("mcu=atmega328p", "mcu=atmega4809"),
        ("mcu=atmega328p", "mcu=atmega328p -V"),
        ("speed=115200", "speed=123456"),
        ("speed=115200", "speed={upload.speed}"),
        ("speed=115200", "speed={gone}"),
        ("speed=115200", "speed={upload.speed"),
        // This would leave no room for the bootloader.
        ("size=32256", "size=32768"),
        ("size=32256", "size=0"),
        ("size=32256", "size=-1"),
    ] {
        let text = red.replace(from, to);
        assert_ne!(text, red);
        tools.add("maker", "1", &[("boards.txt", &text)]).unwrap();
        added::load(&tools.root);
        assert_eq!(spec("maker:avr:red"), None, "{to}");
    }
    // A short file can ask for a text without end.
    let many = |name: &str| format!("{{upload.{name}}}").repeat(20);
    let mut text = red.replace("speed=115200", &format!("speed={}", many("a")));
    for (name, next) in [("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("e", "f"), ("f", "g")] {
        text += &format!("red.upload.{name}={}\n", many(next));
    }
    tools.add("maker", "1", &[("boards.txt", &(text + "red.upload.g=1\n"))]).unwrap();
    added::load(&tools.root);
    let start = std::time::Instant::now();
    assert!(spec("maker:avr:red").is_none() && start.elapsed().as_secs() < 1);
    // Arduino reads the local file last.
    let files = [("boards.txt", red), ("boards.local.txt", "red.upload.speed=57600\n")];
    tools.add("maker", "2", &files).unwrap();
    added::load(&tools.root);
    assert_eq!(spec("maker:avr:red").unwrap().baud, 57600);
}

#[test]
fn usb_numbers_tell_a_sketch_from_a_bootloader() {
    let tools = Tools::new("usb");
    let rest = "usb.upload.tool=avrdude\nusb.upload.protocol=avr109\nusb.upload.maximum_size=28672\n\
        usb.upload.speed=57600\nusb.upload.use_1200bps_touch=true\nusb.build.mcu=atmega32u4\n";
    let both = |sketches: &[Usb], bootloaders: &[Usb]| {
        Some(Ports { sketches: sketches.into(), bootloaders: bootloaders.into() })
    };
    tools.add("maker", "1", &[("boards.txt", BOARDS)]).unwrap();
    added::load(&tools.root);
    assert_eq!(ports(board("maker:avr:usb")), both(&[(0x1b4f, 0x9204)], &[(0x1b4f, 0x9203)]));
    assert_eq!(ports(board("maker:avr:usb:cpu=16")), both(&[(0x1b4f, 0x9206)], &[(0x1b4f, 0x9205)]));
    assert_eq!(ports(board("maker:avr:red")), None);
    for (own, listed, expected) in [
        // Adafruit names only the sketch, or only the bootloader.
        ("0x239A 0x8004", "vid.0=0x239A pid.0=0x8004", both(&[(0x239a, 0x8004)], &[(0x239a, 4)])),
        ("0x239A 0x800E", "vid.0=0x239A pid.0=0x000E", both(&[(0x239a, 0x800e)], &[(0x239a, 14)])),
        // Arduino names both, also for its other vendor number.
        (
            "0x2341 0x8037",
            "vid.0=0x2341 pid.0=0x0037 vid.1=0x2341 pid.1=0x8037 vid.2=0x2A03 pid.2=0x0037 vid.3=0x2A03 \
             pid.3=0x8037 upload_port.0.vid=0x2341 upload_port.0.pid=0x0237 vid.4=0x2341 pid.4=0x8237",
            both(
                &[(0x2341, 0x8037), (0x2341, 0x8237), (0x2a03, 0x8037)],
                &[(0x2341, 0x0037), (0x2341, 0x0237), (0x2a03, 0x0037)],
            ),
        ),
        // On the LilyPad ProtoSnap both look the same.
        ("0x1B4F 0x0110", "vid.0=0x1B4F pid.0=0x0110", both(&[(0x1b4f, 0x110)], &[(0x1b4f, 0x110)])),
        ("0x1234 1", "vid.0=0x1234 pid.0=0x0002", None),
    ] {
        let (vendor, product) = own.split_once(' ').unwrap();
        let mut text = format!("usb.name=Usb\n{rest}usb.build.vid={vendor}\nusb.build.pid={product}\n");
        for property in listed.split_whitespace() {
            text += &format!("usb.{property}\n");
        }
        tools.add("maker", "1", &[("boards.txt", &text)]).unwrap();
        added::load(&tools.root);
        assert_eq!(ports(board("maker:avr:usb")), expected, "{own}");
        assert_eq!(spec("maker:avr:usb").is_some(), expected.is_some());
    }
}

/// Arduino CLI has the last word on what the files of real boards mean.
#[test]
#[ignore = "host: a SIFLUX_TOOLS with added AVR boards"]
fn reads_real_boards_like_arduino() {
    let root = PathBuf::from(std::env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS"));
    let tools = Tools::new("cli");
    let sketch = tools.root.join("blink");
    std::fs::create_dir(&sketch).unwrap();
    std::fs::write(sketch.join("blink.ino"), "").unwrap();
    let installed = added::load(&root);
    let mut boards = vec![];
    for platform in installed.iter().filter_map(|found| found.platform) {
        for board in platform.boards() {
            boards.push(board);
            let settings = board.settings().flat_map(|s| board.choices(s).skip(1).map(move |c| (s, c.id)));
            boards.extend(settings.filter_map(|(setting, id)| board.with(setting, id)));
        }
    }
    let check = |board: Board| {
        let mut command = std::process::Command::new(root.join("arduino-cli"));
        command.args(["compile", "--show-properties=expanded", "--fqbn", &board.fqbn()]).arg(&sketch);
        let data = root.join(board.platform().unwrap().folder()).join("data");
        for (name, folder) in [("DATA", &data), ("DOWNLOADS", &tools.root), ("USER", &tools.root)] {
            command.env(format!("ARDUINO_DIRECTORIES_{name}"), folder);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{board}: {}", String::from_utf8_lossy(&output.stderr));
        let text = String::from_utf8(output.stdout).unwrap();
        let get = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='));
        let Some(spec) = upload_spec(board) else {
            // Only what the documentation names is missing.
            let known = get("upload.tool").is_some_and(is_avrdude)
                && PROTOCOLS.iter().any(|(name, _)| get("upload.protocol") == Some(name))
                && CHIPS.iter().any(|(name, _)| get("build.mcu") == Some(name))
                && get("upload.speed").is_some_and(|speed| SPEEDS.iter().any(|known| known.to_string() == speed));
            assert!(!known, "{board}\n{text}");
            return false;
        };
        let found = (spec.mcu, spec.protocol, spec.baud.to_string(), spec.room.to_string());
        let expected = ("build.mcu", "upload.protocol", "upload.speed", "upload.maximum_size");
        let expected = (
            get(expected.0).unwrap(),
            get(expected.1).unwrap(),
            get(expected.2).unwrap().to_owned(),
            get(expected.3).unwrap().to_owned(),
        );
        assert_eq!(found, expected, "{board}");
        true
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let uploads = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(board) = boards.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    uploads.fetch_add(check(*board).into(), std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
    });
    eprintln!("{} of {} boards and settings upload", uploads.into_inner(), boards.len());
}
