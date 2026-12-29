use super::*;
use crate::desktop::ports::monitor::{Decision, Review, TTL};
use std::process::Command;

fn record(port: &str, usb: &str, driver: Option<&str>, arrival: Option<&str>) -> RawRecord {
    RawRecord {
        port_name: port.into(),
        usb_instance_id: usb.into(),
        driver: driver.map(Into::into),
        location: Some("Port_#0002.Hub_#0001".into()),
        path: Some("PCIROOT(0)#PCI(1400)#USB(2)".into()),
        arrival: arrival.map(Into::into),
        devinst: 42,
    }
}

#[test]
fn parses_com_names_and_usb_ids() {
    assert_eq!(parse_com_name("COM3").as_deref(), Some("COM3"));
    assert_eq!(parse_com_name("com12\0").as_deref(), Some("COM12"));
    assert_eq!(parse_com_name("COM0"), None);
    assert_eq!(parse_com_name("LPT1"), None);
    assert_eq!(parse_com_name("COM3a"), None);

    assert!(matches!(
        parse_usb_identity(r"USB\VID_2341&PID_0043\7583335373435191F110"),
        ParsedUsb::Usb { vendor: 0x2341, product: 0x0043, serial: Some(ref s) } if s == "7583335373435191F110"
    ));
    assert!(matches!(
        parse_usb_identity(r"USB\VID_1A86&PID_7523\5&1234567&0&2"),
        ParsedUsb::Usb { vendor: 0x1a86, product: 0x7523, serial: None }
    ));
    assert!(matches!(
        parse_usb_identity(r"FTDIBUS\VID_0403+PID_6001+A50285BIA\0000"),
        ParsedUsb::Usb { vendor: 0x0403, product: 0x6001, serial: Some(ref s) } if s == "A50285BIA"
    ));
    assert!(matches!(
        parse_usb_identity(r"FTDIBUS\VID_0403+PID_6010+FT123456B\0000"),
        ParsedUsb::Usb { vendor: 0x0403, product: 0x6010, serial: Some(ref s) } if s == "FT123456B"
    ));
    assert!(matches!(
        parse_usb_identity("USB\\VID_1A86&PID_7523\\bad\x1b[0m"),
        ParsedUsb::Usb { vendor: 0x1a86, product: 0x7523, serial: None }
    ));
    assert!(matches!(parse_usb_identity(r"ACPI\PNP0501\1"), ParsedUsb::NonUsb));
    assert!(matches!(parse_usb_identity(r"FTDIBUS\BROKEN\0000"), ParsedUsb::Invalid));
}

#[test]
fn snapshot_sorts_naturally_filters_and_truncates() {
    let mut records = vec![
        record("COM10", r"USB\VID_1A86&PID_7523\5&1&0&1", Some("CH341SER"), Some("100")),
        record("COM3", r"USB\VID_2341&PID_0043\0123456789AB", Some("usbser"), Some("200")),
        record("LPT1", r"USB\VID_2341&PID_0043\0123456789AB", Some("usbser"), Some("200")),
        record("COM4", r"ACPI\PNP0501\1", Some("Serial"), None),
        record("COM5", r"FTDIBUS\BADID\0", Some("FTDIBUS"), None),
    ];
    let snap = build_snapshot(records.clone(), false);
    assert_eq!(snap.skipped, 1);
    assert!(!snap.truncated);
    assert_eq!(snap.entries.len(), 2);
    assert_eq!(snap.entries[0].port.tty, "COM3");
    assert!(snap.entries[0].port.connection.is_none(), "12-char serial identifies the board");
    assert_eq!(snap.entries[1].port.tty, "COM10");
    assert!(snap.entries[1].port.connection.is_some());

    // Overflow beyond PORT_LIMIT marks the snapshot truncated.
    records.clear();
    for i in 1..=(PORT_LIMIT + 2) {
        records.push(record(&format!("COM{i}"), r"USB\VID_1A86&PID_7523\5&1&0&1", Some("CH341SER"), None));
    }
    let big = build_snapshot(records, false);
    assert!(big.truncated);
    assert_eq!(big.entries.len(), PORT_LIMIT);
}

#[test]
fn identify_rejects_ambiguous_missing_and_replacements() -> Result<()> {
    let r1 = record("COM3", r"USB\VID_1A86&PID_7523\5&1&0&1", Some("CH341SER"), Some("100"));
    let snap = build_snapshot(vec![r1.clone()], false);
    let port = snap.entries[0].port.clone();
    let device = identify_in(&snap, &port)?;
    assert_eq!(device.location, "Port_#0002.Hub_#0001");

    // Replug changes LastArrivalDate so `place` differs even on the same physical USB port.
    let replug = build_snapshot(
        vec![record("COM3", r"USB\VID_1A86&PID_7523\5&1&0&1", Some("CH341SER"), Some("101"))],
        false,
    );
    let err = identify_in(&replug, &port).err().unwrap().to_string();
    assert!(err.contains("COM3") && !err.contains("/dev/"), "{err}");

    // Second matching board without a serial makes identification ambiguous.
    let r2 = record("COM4", r"USB\VID_1A86&PID_7523\5&1&0&2", Some("CH341SER"), Some("102"));
    let both = build_snapshot(vec![r1, r2], false);
    assert!(identify_in(&both, &port).err().unwrap().to_string().contains("Indistinguishable"));

    // Incomplete snapshot is refused.
    let incomplete = Snapshot { truncated: true, ..snap };
    assert!(identify_in(&incomplete, &port).err().unwrap().to_string().contains("incomplete"));
    Ok(())
}

#[test]
fn raw_dcb_and_timeouts_preserve_control_lines() {
    assert_eq!(DCB_RAW_BITS, 0x1011);
    let mut dcb = DCB::default();
    apply_raw_dcb(&mut dcb, 74880);
    assert_eq!(dcb.BaudRate, 74880);
    assert_eq!(dcb.ByteSize, 8);
    assert_eq!(dcb.Parity, NOPARITY);
    assert_eq!(dcb.StopBits, ONESTOPBIT);
    assert_eq!(dcb._bitfield, 0x1011);
    let timeouts = raw_timeouts();
    assert_eq!(timeouts.ReadIntervalTimeout, u32::MAX);
    assert_eq!(timeouts.ReadTotalTimeoutMultiplier, 0);
    assert_eq!(timeouts.ReadTotalTimeoutConstant, 0);
    assert_eq!(timeouts.WriteTotalTimeoutConstant, 2000);
}

#[test]
fn consent_expiry_and_baud_validation() {
    assert!(crate::desktop::ports::monitor::is_supported_baud(9600));
    assert!(crate::desktop::ports::monitor::is_supported_baud(115200));
    assert!(crate::desktop::ports::monitor::is_supported_baud(250000));
    assert!(crate::desktop::ports::monitor::is_supported_baud(74880));
    assert!(!crate::desktop::ports::monitor::is_supported_baud(31250));
    assert!(TTL == std::time::Duration::from_secs(30));
    let _ = Decision::ConfirmBoardResetAndMonitor;
    let _ = std::mem::size_of::<Review>();
}

#[test]
fn usb_lock_is_send_and_prevents_reuse_until_owner_exits() -> Result<()> {
    fn assert_send<T: Send>() {}
    assert_send::<UsbLock>();
    const USB_ID: &str = r"USB\VID_2341&PID_0043\TEST-LOCK-µ";
    if std::env::var_os("SIFLUX_WIN_LOCK_CHILD").is_some() {
        let _lock = acquire_lock(USB_ID)?;
        std::fs::write("ready", b"1")?;
        thread::sleep(std::time::Duration::from_secs(10));
        return Err("Child was never killed".into());
    }
    let lock = acquire_lock(USB_ID)?;
    assert!(acquire_lock(USB_ID).is_err(), "same-thread re-entry must fail");
    drop(lock);

    let dir = std::env::temp_dir().join(crate::live::new_id("win-lock")?);
    std::fs::create_dir_all(&dir)?;
    let mut child = Command::new(std::env::current_exe()?)
        .current_dir(&dir)
        .env("SIFLUX_WIN_LOCK_CHILD", "1")
        .args(["--exact", thread::current().name().unwrap()])
        .spawn()?;
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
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
        thread::sleep(std::time::Duration::from_millis(10));
    }
    let conflict = acquire_lock(USB_ID);
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(conflict.err().unwrap().to_string().contains("USB device busy"));

    // After the child exits, Windows closes the lock handle and deletes the file.
    let recovered = acquire_lock(USB_ID)?;
    drop(recovered);
    Ok(())
}

#[test]
fn successor_matches_same_physical_port_with_new_arrival() -> Result<()> {
    let before =
        build_snapshot(vec![record("COM3", r"USB\VID_2341&PID_8036\5&1&0&1", Some("usbser"), Some("100"))], false);
    let device = identify_in(&before, &before.entries[0].port)?;
    assert!(successor_in(&before, &device, |_| true)?.is_none());

    let mut other_port = record("COM4", r"USB\VID_2341&PID_0036\5&1&0&2", Some("usbser"), Some("101"));
    other_port.path = Some("PCIROOT(0)#PCI(1400)#USB(9)".into());
    let wrong_place = build_snapshot(vec![other_port], false);
    assert!(successor_in(&wrong_place, &device, |_| true)?.is_none());

    let bootloader =
        build_snapshot(vec![record("COM4", r"USB\VID_2341&PID_0036\5&1&0&1", Some("usbser"), Some("102"))], false);
    let err = successor_in(&bootloader, &device, |p| p.product == 0x9999).err().unwrap().to_string();
    assert!(err.contains("2341:0036"), "{err}");
    let next = successor_in(&bootloader, &device, |p| p.product == 0x0036)?.unwrap();
    assert_eq!(next.port.tty, "COM4");
    assert!(!device.same_lock(&next));

    // Same `usb_id` (e.g. an added Caterina board reusing VID:PID) keeps the same lock across reconnect.
    let same_id =
        build_snapshot(vec![record("COM4", r"USB\VID_2341&PID_8036\5&1&0&1", Some("usbser"), Some("103"))], false);
    let next_same = successor_in(&same_id, &device, |_| true)?.unwrap();
    assert!(device.same_lock(&next_same));

    // Without USB location/path metadata, never match another device by COM port number.
    let mut no_loc = record("COM3", r"USB\VID_2341&PID_8036\5&1&0&1", Some("usbser"), Some("100"));
    no_loc.location = None;
    no_loc.path = None;
    let unknown_before = build_snapshot(vec![no_loc.clone()], false);
    let unknown_device = identify_in(&unknown_before, &unknown_before.entries[0].port)?;
    no_loc.arrival = Some("104".into());
    let unknown_after = build_snapshot(vec![no_loc], false);
    assert!(successor_in(&unknown_after, &unknown_device, |_| true)?.is_none());
    Ok(())
}

#[test]
fn discover_runs_without_error() {
    let inv = crate::desktop::ports::discover().expect("SetupAPI discovery should succeed");
    assert!(inv.ports.len() <= PORT_LIMIT);
}
