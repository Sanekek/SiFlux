use super::*;
use crate::desktop::ports::{
    scan,
    upload::serial::{exclusive, isolated_test_parent, pseudo, raw_at},
};
use std::{fs, io::Write, os::unix::fs::symlink, path::PathBuf};

struct Fake(PathBuf);
impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Fake {
    fn new() -> Result<Self> {
        let sys = Self(std::env::temp_dir().join(crate::live::new_id("mon µ")?));
        fs::create_dir_all(sys.0.join("class/tty"))?;
        sys.connect("3-2", "ttyUSB0")?;
        Ok(sys)
    }
    fn connect(&self, name: &str, tty: &str) -> Result<()> {
        let usb = self.0.join("devices/usb1").join(name);
        let interface = usb.join(format!("{name}:1.0"));
        let target = interface.join(tty).join("tty").join(tty);
        fs::create_dir_all(&target)?;
        symlink(target, self.0.join("class/tty").join(tty))?;
        symlink("../../drivers/ch341", interface.join("driver"))?;
        fs::write(usb.join("idVendor"), "1a86\n")?;
        fs::write(usb.join("idProduct"), "7523\n")?;
        fs::write(usb.join("devnum"), "7\n")?;
        Ok(())
    }
    fn review(&self, baud: u32) -> Result<Review> {
        Review::prepare(&self.0, &scan(&self.0)?.ports[0], baud)
    }
    fn approve(&self, baud: u32) -> Result<Grant> {
        self.review(baud)?.decide(Decision::ConfirmBoardResetAndMonitor)
    }
}

#[test]
fn consent_expiry_and_baud_validation() -> Result<()> {
    let sys = Fake::new()?;
    assert!(sys.review(12345).is_err());
    assert!(sys.review(115200)?.decide(Decision::Deny).is_err());
    let mut expired = sys.approve(115200)?;
    expired.issued -= TTL;
    assert!(expired.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
    let mut suspended = sys.approve(115200)?;
    suspended.wall -= TTL;
    assert!(suspended.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
    assert!(is_supported_baud(9600));
    assert!(is_supported_baud(115200));
    assert!(is_supported_baud(250000), "exact on boards with 16 MHz");
    assert!(is_supported_baud(74880), "what an ESP8266 says when it starts");
    assert!(!is_supported_baud(31250));
    assert!(BAUD_RATES.iter().all(|&baud| is_supported_baud(baud)) && BAUD_RATES.is_sorted());
    Ok(())
}

#[test]
fn killed_monitor_releases_usb_lease_for_fresh_session() -> Result<()> {
    use std::{os::unix::process::ExitStatusExt, process::Command};

    let open = |sys: &Path| -> Result<_> {
        let (board, physical, _) = pseudo()?;
        let grant =
            Review::prepare(sys, &scan(sys)?.ports[0], 115200)?.decide(Decision::ConfirmBoardResetAndMonitor)?;
        let session = grant.open_at(sys, |_, baud, authorize| {
            authorize()?;
            exclusive(&physical)?;
            raw_at(&physical, baud)?;
            Ok(physical)
        })?;
        Ok((board, session))
    };
    if std::env::var_os("SIFLUX_CRASH_MONITOR_CHILD").is_some() {
        let (_board, _session) = open(&std::env::current_dir()?)?;
        File::create_new("ready")?;
        thread::sleep(Duration::from_secs(10));
        return Err("Monitor child was never killed".into());
    }
    let sys = Fake::new()?;
    let mut child = Command::new(std::env::current_exe()?)
        .current_dir(&sys.0)
        .env("SIFLUX_CRASH_MONITOR_CHILD", "1")
        .args(["--exact", thread::current().name().unwrap()])
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !sys.0.join("ready").exists() {
        if let Some(status) = child.try_wait()? {
            return Err(format!("Monitor exited before readiness: {status}").into());
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Err("Timed out waiting for monitor".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    let conflict = open(&sys.0);
    child.kill()?;
    assert_eq!(child.wait()?.signal(), Some(libc::SIGKILL));
    assert!(conflict.err().unwrap().to_string().contains("USB device busy"));

    // Reuse the same USB identity. Each session owns both ends of its
    // own PTY because a surviving master would retain TIOCEXCL.
    let (mut board, mut session) = open(&sys.0)?;
    board.write_all(b"alive")?;
    let mut buf = [0; 5];
    assert_eq!(session.read(&mut buf), ReadStatus::Bytes(5));
    assert_eq!(&buf, b"alive");
    Ok(())
}

#[test]
fn exclusive_read_only_stream_disconnect_and_lock_release() -> Result<()> {
    if isolated_test_parent()? {
        return Ok(());
    }
    let sys = Fake::new()?;
    let (mut board, physical, node) = pseudo()?;
    let grant = sys.approve(115200)?;
    let mut session = grant.open_at(&sys.0, |_, baud, authorize| {
        authorize()?;
        exclusive(&physical)?;
        raw_at(&physical, baud)?;
        Ok(physical)
    })?;
    assert_eq!(session.location(), "3-2");
    assert_eq!(session.baud(), 115200);
    // Second open against the same node fails with EBUSY while monitored.
    let second = File::options().read(true).open(&node);
    assert_eq!(second.unwrap_err().raw_os_error(), Some(libc::EBUSY));
    // Competing USB lock fails while monitored.
    assert!(sys.approve(115200)?.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
    let mut buf = [0u8; 128];
    assert_eq!(session.read(&mut buf), ReadStatus::Empty);
    board.write_all(b"SiFlux Mega 2560 D13 v1\r\n")?;
    assert_eq!(session.read(&mut buf), ReadStatus::Bytes(25));
    assert_eq!(&buf[..25], b"SiFlux Mega 2560 D13 v1\r\n");
    // Verify binary/UTF-8 bytes pass through intact.
    board.write_all(&[0, 0x11, 0x13, 0xff, b'\n'])?;
    assert_eq!(session.read(&mut buf), ReadStatus::Bytes(5));
    assert_eq!(&buf[..5], &[0, 0x11, 0x13, 0xff, b'\n']);
    // Detect idle unplug even without reading an EOF.
    fs::remove_file(sys.0.join("class/tty/ttyUSB0"))?;
    assert!(session.check_at(&sys.0).is_err());
    assert!(session.device.is_unplugged(&sys.0));
    // Closing the board side reports Closed.
    drop(board);
    assert!(matches!(session.read(&mut buf), ReadStatus::Closed(_)));
    // Dropping the session releases the USB lock for re-open or upload.
    drop(session);
    sys.connect("3-2", "ttyUSB0").ok();
    let sys2 = Fake::new()?;
    let (_b2, p2, _) = pseudo()?;
    let reopened = sys2.approve(9600)?.open_at(&sys2.0, |_, baud, authorize| {
        authorize()?;
        exclusive(&p2)?;
        raw_at(&p2, baud)?;
        Ok(p2)
    })?;
    assert_eq!(reopened.baud(), 9600);
    Ok(())
}

#[test]
fn live_baud_change_updates_session_and_rejects_unsupported_rate() -> Result<()> {
    if isolated_test_parent()? {
        return Ok(());
    }
    let sys = Fake::new()?;
    let (_board, physical, _) = pseudo()?;
    let mut session = sys.approve(115200)?.open_at(&sys.0, |_, baud, authorize| {
        authorize()?;
        exclusive(&physical)?;
        raw_at(&physical, baud)?;
        Ok(physical)
    })?;
    assert_eq!(session.baud(), 115200);
    session.set_baud_at(&sys.0, 9600)?;
    assert_eq!(session.baud(), 9600);
    assert!(session.set_baud_at(&sys.0, 31250).is_err());
    assert_eq!(session.baud(), 9600);
    session.set_baud_at(&sys.0, 74880)?;
    assert_eq!(session.baud(), 74880);
    Ok(())
}

#[test]
fn a_monitor_starts_without_what_the_usb_chip_kept() -> Result<()> {
    let sys = Fake::new()?;
    let mut port = scan(&sys.0)?.ports.remove(0);
    for (driver, kept) in [("ch341", &b"new"[..]), ("cp210x", b"new"), ("cdc_acm", b"oldnew")] {
        let (mut board, mut file, _) = pseudo()?;
        port.driver = Some(driver.into());
        thread::scope(|scope| {
            board.write_all(b"old").unwrap();
            scope.spawn(|| drop_old_input(&port, &file)).join().unwrap().unwrap();
        });
        board.write_all(b"new")?;
        let (mut seen, mut buf) = (Vec::new(), [0; 9]);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !seen.ends_with(b"new") && Instant::now() < deadline {
            match file.read(&mut buf) {
                Ok(n) => seen.extend(&buf[..n]),
                Err(_) => thread::sleep(Duration::from_millis(2)),
            }
        }
        assert_eq!(seen, kept, "{driver}");
    }
    Ok(())
}

#[test]
fn disconnect_and_ambiguous_bridges_block_open() -> Result<()> {
    let sys = Fake::new()?;
    let grant = sys.approve(115200)?;
    sys.connect("3-3", "ttyUSB1")?;
    assert!(!grant.review.device.is_unplugged(&sys.0), "a second board does not unplug the first");
    assert!(grant.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
    Ok(())
}

#[test]
fn tx_requires_explicit_grant_bounds_payload_and_marks_uncertain_writes() -> Result<()> {
    if isolated_test_parent()? {
        return Ok(());
    }
    let sys = Fake::new()?;
    let (_board, physical_ro, _) = pseudo()?;
    let mut ro = sys.approve(115200)?.open_at(&sys.0, |_, baud, authorize| {
        authorize()?;
        exclusive(&physical_ro)?;
        raw_at(&physical_ro, baud)?;
        Ok(physical_ro)
    })?;
    assert!(!ro.allow_tx());
    assert!(matches!(ro.write_at(&sys.0, b"hi\n"), Err(WriteError::Rejected(_))));
    drop(ro);

    let (mut board, physical_rw, _) = pseudo()?;
    let grant = sys.review(115200)?.decide(Decision::ConfirmBoardResetMonitorAndSend)?;
    let mut rw = grant.open_at(&sys.0, |_, baud, authorize| {
        authorize()?;
        exclusive(&physical_rw)?;
        raw_at(&physical_rw, baud)?;
        Ok(physical_rw)
    })?;
    assert!(rw.allow_tx());
    assert!(matches!(rw.write_at(&sys.0, b""), Err(WriteError::Rejected(_))));
    assert!(matches!(rw.write_at(&sys.0, &vec![b'x'; UART_MESSAGE_LIMIT + 1]), Err(WriteError::Rejected(_))));
    let payload = b"ping \xc2\xb5\r\n";
    assert_eq!(rw.write_at(&sys.0, payload), Ok(payload.len()));
    let mut got = [0u8; 32];
    let n = board.read(&mut got)?;
    assert_eq!(&got[..n], payload);

    // Closing the board side before writing reports Uncertain (never silently retried).
    drop(board);
    assert!(matches!(rw.write_at(&sys.0, b"after-close\n"), Err(WriteError::Uncertain(_))));

    // Unplugging the USB device before writing reports Disconnected.
    fs::remove_file(sys.0.join("class/tty/ttyUSB0"))?;
    assert!(matches!(rw.write_at(&sys.0, b"after-unplug\n"), Err(WriteError::Disconnected(_))));
    Ok(())
}
