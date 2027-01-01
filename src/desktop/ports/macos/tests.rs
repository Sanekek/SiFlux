use super::*;
use crate::desktop::ports::monitor::TTL;
use std::os::fd::FromRawFd;

fn record(callout: &str, serial: Option<&str>, usb_id: u64) -> RawRecord {
    RawRecord {
        callout: callout.into(),
        vendor: 0x2341,
        product: 0x0043,
        driver: Some("AppleUSBACMData".into()),
        serial: serial.map(Into::into),
        location_id: Some(0x1420_0000),
        usb_entry_id: usb_id,
        tty_entry_id: usb_id + 1,
    }
}

fn pseudo() -> Result<(File, File, String)> {
    // SAFETY: standard POSIX PTY creation.
    unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        if master < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let master = File::from_raw_fd(master);
        if libc::grantpt(master.as_raw_fd()) < 0 || libc::unlockpt(master.as_raw_fd()) < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let name_ptr = libc::ptsname(master.as_raw_fd());
        if name_ptr.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let name = CStr::from_ptr(name_ptr).to_str()?.to_owned();
        let slave =
            File::options().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(&name)?;
        Ok((master, slave, name))
    }
}

#[test]
fn darwin_ioctl_constants_and_metadata_parsing() {
    assert_eq!(TIOCEXCL, 0x2000_740d);
    assert_eq!(TIOCNXCL, 0x2000_740e);
    assert_eq!(IOSSIOSPEED, 0x8008_5402);
    assert_eq!(parse_callout_tty("/dev/cu.usbmodem14201").as_deref(), Some("cu.usbmodem14201"));
    assert_eq!(parse_callout_tty("/dev/sub/bad"), None);
    assert_eq!(parse_callout_tty("/dev/.."), None);
    assert_eq!(parse_callout_tty("/dev/."), None);
    assert_eq!(parse_callout_tty("/dev/tty.usbserial-1"), None);
    assert_eq!(parse_callout_tty("/dev/cu."), None);
    assert_eq!(parse_callout_tty("cu.usbmodem1"), None);

    let snap = build_snapshot(
        vec![
            record("/dev/cu.usbserial-2", Some("short"), 100),
            record("/dev/cu.usbmodem1", Some("0123456789AB"), 200),
            record("/dev/cu.bad", Some("bad\x1b[0m"), 300),
            RawRecord { vendor: -1, ..record("/dev/cu.invalid", None, 400) },
        ],
        false,
    );
    assert_eq!(snap.skipped, 1);
    assert_eq!(snap.entries.len(), 3);
    assert_eq!(snap.entries[0].port.tty, "cu.bad");
    assert!(snap.entries[0].port.serial.is_none());
    assert_eq!(snap.entries[1].port.tty, "cu.usbmodem1");
    assert!(snap.entries[1].port.connection.is_none());
    assert_eq!(snap.entries[2].port.tty, "cu.usbserial-2");
    assert_eq!(snap.entries[2].port.connection.as_deref(), Some("14200000:64"));

    let mut overflow = Vec::new();
    for i in 0..=(PORT_LIMIT + 1) {
        overflow.push(record(&format!("/dev/cu.usbserial-{i:03}"), None, 1000 + i as u64));
    }
    let truncated = build_snapshot(overflow, false);
    assert!(truncated.truncated && truncated.entries.len() == PORT_LIMIT);
}

#[test]
fn identify_detects_unplug_replug_and_ambiguity() -> Result<()> {
    let r1 = record("/dev/cu.usbserial-1", None, 100);
    let snap = build_snapshot(vec![r1.clone()], false);
    let port = snap.entries[0].port.clone();
    assert_eq!(identify_in(&snap, &port)?.usb_entry_id, 100);

    let replug = build_snapshot(vec![record("/dev/cu.usbserial-1", None, 101)], false);
    assert!(identify_in(&replug, &port).err().unwrap().to_string().contains("/dev/cu.usbserial-1"));

    let r2 = record("/dev/cu.usbserial-2", None, 200);
    let both = build_snapshot(vec![r1, r2], false);
    assert!(identify_in(&both, &port).err().unwrap().to_string().contains("Indistinguishable"));
    assert_eq!(TTL, Duration::from_secs(30));
    Ok(())
}

#[test]
fn pty_exclusive_raw_tx_and_baud_change() -> Result<()> {
    let (mut board, physical, node) = pseudo()?;
    exclusive(&physical)?;
    // On macOS, opening a TIOCEXCL PTY from the same process may succeed while `flock` rejects a second claim.
    match File::options().read(true).open(&node) {
        Err(err) => assert_eq!(err.raw_os_error(), Some(libc::EBUSY)),
        Ok(second) => {
            assert!(exclusive(&second).unwrap_err().to_string().contains("Serial port in use"));
        }
    }
    raw_at(&physical, 115200)?;
    raw_at(&physical, 9600)?;

    let mut ro = Stream { file: physical, _lock: acquire_lock(999_001)?, allow_tx: false };
    assert!(matches!(ro.write(b"hi", Instant::now() + Duration::from_secs(1)), Err(WriteError::Rejected(_))));
    let mut buf = [0u8; 32];
    assert_eq!(ro.read(&mut buf), ReadStatus::Empty);
    board.write_all(&[0, 0x11, 0x13, 0xff, b'\n'])?;
    assert_eq!(ro.read(&mut buf), ReadStatus::Bytes(5));
    assert_eq!(&buf[..5], &[0, 0x11, 0x13, 0xff, b'\n']);
    drop(ro);

    let (mut board2, physical2, _) = pseudo()?;
    raw_at(&physical2, 115200)?;
    let mut rw = Stream { file: physical2, _lock: acquire_lock(999_002)?, allow_tx: true };
    let payload = b"ping \xc2\xb5\r\n";
    assert_eq!(rw.write(payload, Instant::now() + Duration::from_secs(1)), Ok(payload.len()));
    let mut got = [0u8; 32];
    let n = board2.read(&mut got)?;
    assert_eq!(&got[..n], payload);
    drop(board2);
    assert!(matches!(
        rw.write(b"after-close", Instant::now() + Duration::from_secs(1)),
        Err(WriteError::Uncertain(_))
    ));
    Ok(())
}

#[test]
fn drop_old_input_respects_cdc_driver() -> Result<()> {
    let base = record("/dev/cu.usbserial-1", None, 500);
    for (driver, kept) in [("AppleUSBCHCOM", &b"new"[..]), ("AppleUSBACMData", b"oldnew")] {
        let (mut board, mut file, _) = pseudo()?;
        raw_at(&file, 115200)?;
        let mut port = build_snapshot(vec![RawRecord { driver: Some(driver.into()), ..base.clone() }], false)
            .entries
            .remove(0)
            .port;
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
fn usb_lock_is_send_and_prevents_reuse_until_owner_exits() -> Result<()> {
    fn assert_send<T: Send>() {}
    assert_send::<UsbLock>();
    const USB_ENTRY_ID: u64 = 0x51f1_0c40_0000_0001;
    if std::env::var_os("SIFLUX_MAC_LOCK_CHILD").is_some() {
        let _lock = acquire_lock(USB_ENTRY_ID)?;
        std::fs::write("ready", b"1")?;
        thread::sleep(Duration::from_secs(10));
        return Err("Child was never killed".into());
    }
    let lock = acquire_lock(USB_ENTRY_ID)?;
    assert!(acquire_lock(USB_ENTRY_ID).is_err(), "same-process re-entry must fail");
    drop(lock);

    let dir = std::env::temp_dir().join(crate::live::new_id("mac-lock")?);
    std::fs::create_dir_all(&dir)?;
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .current_dir(&dir)
        .env("SIFLUX_MAC_LOCK_CHILD", "1")
        .args(["--exact", thread::current().name().unwrap()])
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dir.join("ready").exists() {
        if let Some(status) = child.try_wait()? {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("Lock child exited early: {status}").into());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&dir);
            return Err("Timed out waiting for lock child".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let conflict = acquire_lock(USB_ENTRY_ID);
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(conflict.err().unwrap().to_string().contains("USB device busy"));

    let recovered = acquire_lock(USB_ENTRY_ID)?;
    drop(recovered);
    Ok(())
}

#[test]
fn discover_runs_without_error() {
    let inv = crate::desktop::ports::discover().expect("IOKit discovery should succeed");
    assert!(inv.ports.len() <= PORT_LIMIT);
}
