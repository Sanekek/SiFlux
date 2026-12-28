use super::super::{
    Decision, Review, Upload, scan,
    tests::{Fake, HEX, IMAGE},
};
use super::*;
use crate::boards::added::{self, tests::Tools};
use std::os::unix::fs::symlink;
use std::{
    fs::{self, DirBuilder},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
};

fn run(
    sys: &Fake,
    profile: &str,
    script: &'static [u8],
    upload: &Upload,
    timeout: Duration,
    progress: impl FnMut(Progress),
) -> Result<Outcome> {
    let root = sys.0.join("tools µ");
    DirBuilder::new().mode(0o700).recursive(true).create(&root)?;
    let grant = sys.review(profile)?.decide(Decision::ConfirmBoardResetAndUpload)?;
    let lease = grant.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
    let (board, port, _) = serial::pseudo()?;
    let backend = Backend::Fixture(script, port);
    let outcome = attempt(&upload.control, &root, &sys.0, lease, backend, timeout, progress);
    if matches!(outcome, Outcome::ToolVerified { .. }) {
        let baud = live::firmware::upload_spec(crate::boards::find(profile).unwrap()).unwrap().baud;
        assert_eq!(serial::tests::speed(&board), (baud, baud), "{profile}");
    }
    assert_eq!(fs::read_dir(root)?.count(), 0);
    Ok(outcome)
}

/// A tool folder takes one upload at a time.
static INSTALLED: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
#[ignore = "host: AVRDUDE in SIFLUX_TOOLS, two PTYs, no device"]
fn pinned_mega_on_pseudoterminals() -> Result<()> {
    use std::io::Read;
    let _guard = INSTALLED.lock();
    let sys = Fake::new()?;
    let root = PathBuf::from(std::env::var_os("SIFLUX_TOOLS").ok_or("set SIFLUX_TOOLS")?);
    let (mut board, physical, _) = serial::pseudo()?;
    let lease = sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
    let worker = std::thread::spawn(move || {
        let mut request = Vec::new();
        let mut flash = vec![0xff; 256];
        let mut address = 0;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(6) {
            let mut buf = [0; 512];
            match board.read(&mut buf) {
                Ok(n) => request.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                _ => break,
            }
            if request.len() < 6 || request.len() < 6 + usize::from(u16::from_be_bytes([request[2], request[3]])) {
                continue;
            }
            assert_eq!(request.iter().fold(0, |a, b| a ^ b), 0);
            let cmd = &request[5..request.len() - 1];
            let mut reply = vec![cmd[0], 0];
            match cmd[0] {
                1 => reply.extend_from_slice(b"\x08AVRISP_2"),
                3 => reply.push(1),
                6 => address = usize::from(u16::from_be_bytes([cmd[3], cmd[4]])) * 2,
                0x10 | 0x11 => (),
                0x13 => {
                    flash[address..address + cmd.len() - 10].copy_from_slice(&cmd[10..]);
                }
                0x14 => {
                    let n = usize::from(u16::from_be_bytes([cmd[1], cmd[2]]));
                    reply.extend_from_slice(&flash[address..address + n]);
                    reply.push(0);
                }
                0x1b => reply.extend_from_slice(&[[0x1e, 0x98, 0x01][cmd[4] as usize], 0]),
                _ => panic!("unexpected frame {cmd:?}"),
            }
            let mut frame = vec![0x1b, request[1], (reply.len() >> 8) as u8, reply.len() as u8, 0x0e];
            frame.extend_from_slice(&reply);
            frame.push(frame.iter().fold(0, |a, b| a ^ b));
            board.write_all(&frame).unwrap();
            request.clear();
        }
        flash
    });
    let result = attempt(
        &process::Control::default(),
        &root,
        &sys.0,
        lease,
        Backend::Simulated(physical),
        Duration::from_secs(5),
        |_| {},
    );
    let flash = worker.join().unwrap();
    assert_eq!(result, Outcome::ToolVerified { bytes: 2, mega_marker: None, running: true });
    assert_eq!(&flash[..2], IMAGE);
    Ok(())
}

/// Boards that nobody has, with the bootloaders that such boards have.
const ADDED: &str = "red.name=Red\nred.upload.tool=avrdude\nred.upload.protocol=arduino\n\
        red.upload.maximum_size=32256\nred.upload.speed=115200\nred.build.mcu=atmega328p\n\
        mini.name=Mini\nmini.upload.tool=avrdude\nmini.upload.protocol=urclock\nmini.upload.maximum_size=32384\n\
        mini.upload.speed=57600\nmini.build.mcu=atmega328p\n\
        big.name=Big\nbig.upload.tool=arduino:avrdude\nbig.upload.protocol=wiring\n\
        big.upload.maximum_size=253952\nbig.upload.speed=115200\nbig.build.mcu=atmega2560\n\
        pro.name=Pro Mc\npro.upload.tool=avrdude\npro.upload.protocol=avr109\npro.upload.maximum_size=28672\n\
        pro.upload.speed=57600\npro.upload.use_1200bps_touch=true\npro.build.mcu=atmega32u4\n\
        pro.build.vid=0x1b4f\npro.build.pid=0x9206\npro.build.pid.0=0x9205\npro.build.pid.1=0x9206\n";

fn added_boards(name: &str) -> Tools {
    let tools = Tools::new(name);
    tools.add("maker", "1", &[("boards.txt", ADDED)]).unwrap();
    added::load(&tools.root);
    tools
}

const SKETCH: &str = "2341:8036";
const BOOTLOADER: &str = "2341:0036";

/// The next bytes from AVRDUDE. Fails when it stops asking.
fn take(board: &mut File, count: usize) -> Vec<u8> {
    use std::io::Read;
    let start = Instant::now();
    let mut bytes = vec![0; count];
    let mut done = 0;
    while done < count {
        match board.read(&mut bytes[done..]) {
            Ok(read) => done += read,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < Duration::from_secs(8) => {
                std::thread::sleep(Duration::from_micros(200));
            }
            Err(e) => panic!("AVRDUDE stopped asking: {e}"),
        }
    }
    bytes
}

/// Answers like the bootloader of an Uno.
fn optiboot(mut board: File) -> Vec<u8> {
    let mut flash = vec![0xff; 32256];
    let mut address = 0;
    loop {
        let command = take(&mut board, 1)[0];
        let mut reply = vec![];
        match command {
            b'0' | b'P' | b'Q' => {}
            b'A' => reply = vec![take(&mut board, 1)[0] & 1],
            b'B' => drop(take(&mut board, 20)),
            b'E' => {
                let count = take(&mut board, 1)[0];
                take(&mut board, usize::from(count) - 1);
            }
            b'V' => {
                take(&mut board, 4);
                reply = vec![0];
            }
            b'u' => reply = vec![0x1e, 0x95, 0x0f],
            b'U' => {
                let word = take(&mut board, 2);
                address = usize::from(u16::from_le_bytes([word[0], word[1]])) * 2;
            }
            b'd' | b't' => {
                let head = take(&mut board, 3);
                assert_eq!(head[2], b'F');
                let end = address + usize::from(u16::from_be_bytes([head[0], head[1]]));
                if command == b'd' {
                    flash[address..end].copy_from_slice(&take(&mut board, end - address));
                } else {
                    reply = flash[address..end].to_vec();
                }
            }
            other => panic!("unexpected command {other:#x}"),
        }
        assert_eq!(take(&mut board, 1), b" ");
        board.write_all(&[&[0x14], &reply[..], &[0x10]].concat()).unwrap();
        if command == b'Q' {
            std::thread::sleep(Duration::from_millis(300));
            return flash;
        }
    }
}

/// Answers like Urboot 7.7 for an ATmega328P with a protected start vector, as in MiniCore 3.2.0. Recorded
/// from its program in simavr.
fn urboot(mut board: File) -> Vec<u8> {
    let mut flash = vec![0xff; 32768];
    flash[0x7ffa..].copy_from_slice(&[0x03, 0x19, 0xcc, 0xcf, 0x67, 0x40]);
    loop {
        let command = take(&mut board, 1)[0];
        let mut reply = vec![];
        match command {
            // It measures the speed with the first byte and does not answer.
            b'0' => {
                take(&mut board, 1);
                continue;
            }
            b' ' | b'P' | b'Q' => assert_eq!(take(&mut board, 1), b" "),
            2 | 3 => {
                let head = take(&mut board, 3);
                let start = usize::from(u16::from_le_bytes([head[0], head[1]]));
                let end = start + usize::from(head[2]);
                if command == 2 {
                    assert!(end <= 0x7e80, "AVRDUDE writes over the bootloader");
                    flash[start..end].copy_from_slice(&take(&mut board, end - start));
                } else {
                    reply = flash[start..end].to_vec();
                }
                assert_eq!(take(&mut board, 1), b" ");
            }
            other => panic!("unexpected command {other:#x}"),
        }
        // As late as with an adapter from FTDI.
        std::thread::sleep(Duration::from_millis(16));
        board.write_all(&[&[0xa0], &reply[..], &[0x77]].concat()).unwrap();
        if command == b'Q' {
            std::thread::sleep(Duration::from_millis(300));
            return flash;
        }
    }
}

/// A program with a vector table and three pages, the last one not full.
fn program() -> (Vec<u8>, Payload) {
    let mut flash: Vec<u8> = (0..26).flat_map(|vector| [0x0c, 0x94, 0x40 + vector, 0]).collect();
    flash.extend((104..300u32).map(|i| (i * 7) as u8));
    let mut hex = String::new();
    for (row, data) in flash.chunks(16).enumerate() {
        let mut record = vec![data.len() as u8, (row >> 4) as u8, (row << 4) as u8, 0];
        record.extend(data);
        record.push(record.iter().fold(0, |sum: u8, byte| sum.wrapping_sub(*byte)));
        hex += &format!(":{}\n", record.iter().map(|byte| format!("{byte:02X}")).collect::<String>());
    }
    (flash.clone(), Payload::Avr { hex: (hex + ":00000001FF\n").into_bytes(), flash })
}

#[test]
#[ignore = "host: AVRDUDE in SIFLUX_TOOLS, two PTYs, no device"]
fn pinned_added_boards_on_pseudoterminals() -> Result<()> {
    let _guard = INSTALLED.lock();
    let _tools = added_boards("pinned");
    let root = PathBuf::from(std::env::var_os("SIFLUX_TOOLS").ok_or("set SIFLUX_TOOLS")?);
    let good = Outcome::ToolVerified { bytes: 300, mega_marker: None, running: true };
    let (flash, payload) = program();
    for (id, bootloader) in [("maker:avr:red", optiboot as fn(File) -> Vec<u8>), ("maker:avr:mini", urboot)] {
        let sys = Fake::new()?;
        let review = Review::prepare(&sys.0, &scan(&sys.0)?.ports[0], crate::boards::find(id).unwrap(), &payload)?;
        let grant = review.decide(Decision::ConfirmBoardResetAndUpload)?;
        let lease = grant.acquire(&sys.0, payload.clone())?;
        let (board, physical, _) = serial::pseudo()?;
        let worker = std::thread::spawn(move || bootloader(board));
        let control = process::Control::default();
        let backend = Backend::Simulated(physical);
        let outcome = attempt(&control, &root, &sys.0, lease, backend, Duration::from_secs(10), |_| {});
        assert_eq!(outcome, good, "{id}");
        let mut written = worker.join().unwrap();
        if id == "maker:avr:mini" {
            // AVRDUDE lets a reset start the bootloader, and moves the start of the sketch to another vector.
            assert_eq!(written[..4], [0x3f, 0xcf, 0x40, 0x00]);
            assert_eq!(written[100..104], [0x0c, 0x94, 0x40, 0x00]);
            written[..4].copy_from_slice(&flash[..4]);
            written[100..104].copy_from_slice(&flash[100..104]);
        }
        assert_eq!(&written[..300], flash);
        assert!(written[300..0x7e00].iter().all(|byte| *byte == 0xff));
    }
    let sys = Fake::new()?;
    assert_eq!(restarting(&root, &sys, "maker:avr:pro", ["1b4f:9206", "1b4f:9205"])?, good);
    Ok(())
}

/// Uploads to a board whose sketch and bootloader are these USB devices.
fn restarting(root: &Path, sys: &Fake, board: &str, [sketch, bootloader]: [&str; 2]) -> Result<Outcome> {
    sys.replace(sketch, None)?;
    let (flash, payload) = program();
    let (pty, physical, _) = serial::pseudo()?;
    let lease = sys.approve_for(board, payload)?;
    let (outcome, written) = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(100));
            sys.replace(bootloader, None).unwrap();
            let flash = caterina(pty);
            sys.replace(sketch, None).unwrap();
            flash
        });
        let control = process::Control::default();
        let backend = Backend::Simulated(physical);
        let outcome = attempt(&control, root, &sys.0, lease, backend, Duration::from_secs(10), |_| {});
        (outcome, worker.join().unwrap())
    });
    assert_eq!(&written[..300], flash);
    assert!(written[300..].iter().all(|byte| *byte == 0xff));
    Ok(outcome)
}

/// Answers like the Caterina bootloader of Arduino AVR 1.8.8 until AVRDUDE lets it go.
fn caterina(mut board: File) -> Vec<u8> {
    let mut flash = vec![0xff; 28672];
    let mut address = 0;
    loop {
        let reply = match take(&mut board, 1)[0] {
            b'S' => b"CATERIN".to_vec(),
            b'V' => b"10".to_vec(),
            b'p' => b"S".to_vec(),
            b'a' => b"Y".to_vec(),
            b'b' => vec![b'Y', 0, 128],
            b't' => vec![0x44, 0],
            b's' => vec![0x87, 0x95, 0x1e],
            b'T' => {
                take(&mut board, 1);
                b"\r".to_vec()
            }
            b'A' => {
                let word = take(&mut board, 2);
                address = usize::from(u16::from_be_bytes([word[0], word[1]])) * 2;
                b"\r".to_vec()
            }
            b'B' => {
                let head = take(&mut board, 3);
                assert_eq!(head[2], b'F');
                let page = take(&mut board, usize::from(u16::from_be_bytes([head[0], head[1]])));
                flash[address..address + page.len()].copy_from_slice(&page);
                address += page.len();
                b"\r".to_vec()
            }
            b'g' => {
                let head = take(&mut board, 3);
                let from = address;
                address += usize::from(u16::from_be_bytes([head[0], head[1]]));
                flash[from..address].to_vec()
            }
            b'L' | b'P' => b"\r".to_vec(),
            b'E' => {
                board.write_all(b"\r").unwrap();
                std::thread::sleep(Duration::from_millis(500));
                return flash;
            }
            27 => vec![],
            _ => b"?".to_vec(),
        };
        board.write_all(&reply).unwrap();
    }
}

#[test]
#[ignore = "host: AVRDUDE in SIFLUX_TOOLS, two PTYs, no device"]
fn pinned_leonardo_on_pseudoterminals() -> Result<()> {
    let _guard = INSTALLED.lock();
    let root = PathBuf::from(std::env::var_os("SIFLUX_TOOLS").ok_or("set SIFLUX_TOOLS")?);
    let sys = Fake::new()?;
    let outcome = restarting(&root, &sys, "leonardo", [SKETCH, BOOTLOADER])?;
    assert_eq!(outcome, Outcome::ToolVerified { bytes: 300, mega_marker: None, running: true });
    Ok(())
}

#[test]
fn a_leonardo_restarts_before_and_after_the_upload() -> Result<()> {
    if serial::isolated_test_parent()? {
        return Ok(());
    }
    const VERIFIED: &[u8] = br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega32u4 -cavr109 -Pfixture -b57600 -D -Uflash:w:application.hex:i"
printf ':020000000102FB\n:00000001FF\n' | cmp - application.hex
echo '2 bytes of flash verified' >&2
sleep 0.05
touch ../started
sleep 0.35
"#;
    const UNFINISHED: &[u8] = b"#!/bin/sh\ntouch ../started\nsleep 0.5\necho '2 bytes of flash verified' >&2\n";
    let sys = Fake::new()?;
    let marker = sys.0.join("tools µ/started");
    // `first` answers the restart of the sketch. The board leaves again once the tool has started.
    let upload = |from: &str, first: Option<&str>, script: &'static [u8]| {
        sys.replace(from, None).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                if let Some(first) = first {
                    std::thread::sleep(Duration::from_millis(20));
                    sys.replace(first, None).unwrap();
                }
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    if fs::remove_file(&marker).is_ok() {
                        return sys.replace(SKETCH, None).unwrap();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            run(&sys, "leonardo", script, &Upload::default(), TIMEOUT, |_| {}).unwrap()
        })
    };
    let good = Outcome::ToolVerified { bytes: 2, mega_marker: None, running: true };
    assert_eq!(upload(SKETCH, Some(BOOTLOADER), VERIFIED), good);
    // The person pressed the reset button, so the bootloader already waits.
    assert_eq!(upload(BOOTLOADER, None, VERIFIED), good);
    let outcome = upload(SKETCH, Some(BOOTLOADER), UNFINISHED);
    assert!(matches!(&outcome, Outcome::Uncertain(e) if e.contains("USB connection lost")), "{outcome:?}");
    // Nothing starts for a Micro, or for a board that does not restart.
    for (first, reason) in [(Some("2341:0037"), "2341:0037 appeared"), (None, "did not come back")] {
        let outcome = upload(SKETCH, first, VERIFIED);
        assert!(matches!(&outcome, Outcome::NotStarted(e) if e.contains(reason)), "{outcome:?}");
    }
    Ok(())
}

#[test]
fn board_recipes_exact_image_and_progress() -> Result<()> {
    if serial::isolated_test_parent()? {
        return Ok(());
    }
    let sys = Fake::new()?;
    for (profile, script) in [
        (
            "uno",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega328p -carduino -Pfixture -b115200 -xnoautoreset -D -Uflash:w:application.hex:i"
test "$#" = 10
test "$(cat avrdude.conf)" = fixture
printf ':020000000102FB\n:00000001FF\n' | cmp - application.hex
echo '2 bytes of flash verified' >&2
"#[..],
        ),
        (
            "nano",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega328p -carduino -Pfixture -b115200 -xnoautoreset -D -Uflash:w:application.hex:i"
echo 'avrdude: 2 bytes of flash verified' >&2
"#[..],
        ),
        (
            "nano-old",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega328p -carduino -Pfixture -b57600 -xnoautoreset -D -Uflash:w:application.hex:i"
echo 'avrdude: 2 bytes of flash verified' >&2
"#[..],
        ),
        (
            "nano168",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega168 -carduino -Pfixture -b19200 -xnoautoreset -D -Uflash:w:application.hex:i"
echo 'avrdude: 2 bytes of flash verified' >&2
"#[..],
        ),
        (
            "mega1280",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega1280 -carduino -Pfixture -b57600 -xnoautoreset -D -Uflash:w:application.hex:i"
echo 'avrdude: 2 bytes of flash verified' >&2
"#[..],
        ),
        (
            "mega2560",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega2560 -cwiring -Pfixture -b115200 -xnoautoreset -D -Uflash:w:application.hex:i"
test "$#" = 10
echo 'avrdude: 2 bytes of flash verified' >&2
"#[..],
        ),
    ] {
        let mut phases = vec![];
        let result = run(&sys, profile, script, &Upload::default(), TIMEOUT, |phase| phases.push(phase))?;
        assert_eq!(result, Outcome::ToolVerified { bytes: 2, mega_marker: None, running: true });
        assert_eq!(phases, [Progress::Preparing, Progress::WritingAndVerifying, Progress::CheckingReport]);
    }
    Ok(())
}

#[test]
fn added_boards_only_choose_among_known_arguments() -> Result<()> {
    if serial::isolated_test_parent()? {
        return Ok(());
    }
    let _tools = added_boards("arguments");
    let sys = Fake::new()?;
    for (profile, script) in [
        (
            "maker:avr:red",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega328p -carduino -Pfixture -b115200 -xnoautoreset -D -Uflash:w:application.hex:i"
echo '2 bytes of flash verified' >&2
"#[..],
        ),
        (
            "maker:avr:big",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega2560 -cwiring -Pfixture -b115200 -xnoautoreset -D -Uflash:w:application.hex:i"
echo '2 bytes of flash verified' >&2
"#[..],
        ),
        (
            "maker:avr:mini",
            &br#"#!/bin/sh
set -eu
test "$*" = "-Cavrdude.conf -N -v -patmega328p -curclock -Pfixture -b57600 -xnoautoreset -xnometadata -D -Uflash:w:application.hex:i"
printf 'Writing 256 bytes to flash\n256 bytes of flash verified\n' >&2
"#[..],
        ),
    ] {
        let result = run(&sys, profile, script, &Upload::default(), TIMEOUT, |_| {})?;
        assert_eq!(result, Outcome::ToolVerified { bytes: 2, mega_marker: None, running: true }, "{profile}");
    }
    const SILENT: &[u8] =
        b"#!/bin/sh\necho 'Error: unable to open port /dev/pts/0 for programmer urclock' >&2\nexit 1\n";
    for (profile, advice) in [("maker:avr:mini", "Urboot"), ("maker:avr:red", "its settings")] {
        let outcome = run(&sys, profile, SILENT, &Upload::default(), TIMEOUT, |_| {})?;
        assert!(matches!(&outcome, Outcome::NotStarted(e) if e.contains(advice)), "{outcome:?}");
    }
    Ok(())
}

#[test]
fn urboot_counts_whole_pages() {
    let output = |written, verified| {
        format!("Writing {written} bytes to flash\nWriting | ## | 100%\n{verified} bytes of flash verified\n")
    };
    for (text, urboot, good) in [
        (output(2048, 2048), true, true),
        (output(2048, 1920), true, false),
        // Less than the program.
        (output(1792, 1792), true, false),
        ("2048 bytes of flash verified\n".into(), true, false),
        (output(2048, 2048), false, false),
        (output(1886, 1886), false, true),
        (String::new(), true, false),
    ] {
        assert_eq!(is_verified(&text, 1886, urboot), good, "{urboot} {text}");
    }
}

#[test]
fn a_full_mega_has_time_to_spare() {
    let limit = |bytes, baud| super::limit(&Payload::Avr { hex: vec![], flash: vec![0; bytes] }, baud);
    // 251,506 bytes took 130 seconds on a real board.
    assert!(limit(251_506, 115_200) > Duration::from_secs(2 * 130));
    assert_eq!(limit(2, 115_200), TIMEOUT);
    // The cable alone needs this long at the lowest speed of an added board.
    assert!(limit(253_952, 4800) > TIMEOUT + Duration::from_secs(253_952 * 20 / 4800));
}

#[test]
fn refuses_untrusted_tools() -> Result<()> {
    let sys = Fake::new()?;
    let path = sys.0.join("tool");
    assert!(pinned(&path, 64, BINARY).is_err());
    fs::write(&path, b"changed")?;
    assert!(pinned(&path, 64, CONFIG).is_err());
    let link = sys.0.join("linked");
    symlink(&path, &link)?;
    assert!(pinned(&link, 64, &live::sha(b"changed")).is_err());

    Ok(())
}

#[test]
fn verification_and_process_failures_are_uncertain() -> Result<()> {
    if serial::isolated_test_parent()? {
        return Ok(());
    }
    let sys = Fake::new()?;
    for script in [
        &b"#!/bin/sh\nexit 0\n"[..],
        b"#!/bin/sh\necho '12 bytes of flash verified' >&2\n",
        b"#!/bin/sh\necho '2 bytes of flash verified' >&2\nexit 1\n",
        b"#!/bin/sh\necho '2 bytes of flash verified' >&2\nhead -c 1048577 /dev/zero\n",
    ] {
        let result = run(&sys, "uno", script, &Upload::default(), TIMEOUT, |_| {})?;
        assert!(matches!(result, Outcome::Uncertain(_)), "{result:?}");
    }
    Ok(())
}

#[test]
fn a_silent_board_gets_advice_unless_writing_began() -> Result<()> {
    if serial::isolated_test_parent()? {
        return Ok(());
    }
    const SILENT: &[u8] = b"#!/bin/sh
echo 'Warning: attempt 10 of 10: not in sync: resp=0x30' >&2
echo 'Error: unable to open port /dev/pts/0 for programmer arduino' >&2
exit 1
";
    const LATER: &[u8] = b"#!/bin/sh
echo 'Writing | ####' >&2
echo 'Error: unable to open port /dev/pts/0 for programmer arduino' >&2
exit 1
";
    let sys = Fake::new()?;
    for (profile, advice) in [
        ("nano", "choose ATmega328P (Old Bootloader) as"),
        ("nano-old", "choose ATmega328P as"),
        ("uno", "RX and TX"),
    ] {
        let outcome = run(&sys, profile, SILENT, &Upload::default(), TIMEOUT, |_| {})?;
        assert!(matches!(&outcome, Outcome::NotStarted(e) if e.contains(advice)), "{outcome:?}");
        let outcome = run(&sys, profile, LATER, &Upload::default(), TIMEOUT, |_| {})?;
        assert!(matches!(outcome, Outcome::Uncertain(_)), "{outcome:?}");
    }
    Ok(())
}

#[test]
fn cancel_timeout_and_disconnect_stop_the_attempt() -> Result<()> {
    if serial::isolated_test_parent()? {
        return Ok(());
    }
    const BLOCK: &[u8] = b"#!/bin/sh\ntouch ../started\nsleep 20 &\nwait\n";
    let sys = Fake::new()?;
    let cancelled = Upload::default();
    cancelled.cancel();
    let outcome = run(&sys, "uno", BLOCK, &cancelled, TIMEOUT, |_| {})?;
    assert!(matches!(outcome, Outcome::NotStarted(_)));
    let marker = sys.0.join("tools µ/started");
    assert!(!marker.exists());
    for action in ["cancel", "timeout", "disconnect"] {
        let upload = Upload::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        let outcome = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !marker.exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(marker.exists());
                fs::remove_file(&marker).unwrap();
                match action {
                    "cancel" => upload.cancel(),
                    "disconnect" => fs::remove_file(sys.0.join("class/tty/ttyUSB0")).unwrap(),
                    _ => {}
                }
            });
            run(&sys, "mega2560", BLOCK, &upload, Duration::from_secs(1), |_| {})
        })?;
        assert!(matches!(outcome, Outcome::Uncertain(_)), "{outcome:?}");
        assert!(Instant::now() < deadline);
    }
    Ok(())
}

#[test]
fn an_error_after_writing_began_never_counts_as_silence() {
    const WRITING: &str = "Writing | ####\n";
    const ERROR: &str = "Error: unable to open port /dev/pts/0 for programmer arduino\n";
    for (chunks, silent) in [
        (&[ERROR][..], true),
        (&["Error: unable to op", "en port /dev/pts/0"], true),
        (&[WRITING, ERROR], false),
        (&[&(WRITING.to_owned() + ERROR)], false),
    ] {
        let mut progress = AvrProgress::default();
        for chunk in chunks {
            progress.feed(chunk.as_bytes());
        }
        assert_eq!(progress.silent, silent, "{chunks:?}");
    }
}

#[test]
fn avr_progress_tracks_writing_and_verifying_hashes() {
    let mut p = AvrProgress::default();
    assert_eq!(p.feed(b"Writing | "), None);
    assert!(
        matches!(p.feed(b"#########################"), Some(Progress::Flashing { percent }) if (30..=35).contains(&percent))
    );
    assert!(matches!(p.feed(b"######################### | 100%\n"), Some(Progress::Flashing { percent: 55 })));
    assert_eq!(p.feed(b"Reading | "), None);
    assert!(
        matches!(p.feed(b"#########################"), Some(Progress::Verifying { percent }) if (70..=80).contains(&percent))
    );
    assert!(matches!(p.feed(b"######################### | 100%\n"), Some(Progress::Verifying { percent: 96 })));
}
