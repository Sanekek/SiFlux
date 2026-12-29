use super::*;

#[test]
fn watch_keeps_the_last_list_until_a_rescan_finishes() {
    let ctx = Context::default();
    let list = |tty: &str| {
        Ok(Inventory {
            ports: vec![Port {
                tty: tty.into(),
                vendor: 1,
                product: 2,
                driver: Some("d".into()),
                serial: None,
                connection: None,
            }],
            skipped: 0,
            truncated: false,
        })
    };
    let shown = |watch: &Watch| match &watch.shown {
        Some(Ok(rows)) => rows.ports.first().map(|p| p.tty.clone()),
        Some(Err(error)) => Some(error.clone()),
        None => None,
    };
    let (tx, rx) = mpsc::sync_channel(1);
    let far = Instant::now() + Duration::from_secs(3600);
    let mut watch = Watch { shown: Some(list("ttyUSB0")), scan: Some(rx), due: far };
    // A scan in flight keeps the old rows and never starts a second scan.
    watch.tick(&ctx);
    assert_eq!(shown(&watch).as_deref(), Some("ttyUSB0"));
    assert!(watch.scan.is_some());
    assert!(tx.send(list("ttyACM0")).is_ok());
    watch.tick(&ctx);
    assert_eq!(shown(&watch).as_deref(), Some("ttyACM0"));
    assert!(watch.scan.is_none());
    let wait = watch.due.saturating_duration_since(Instant::now());
    assert!(wait > Duration::from_millis(900) && wait <= RESCAN, "{wait:?}");
    // Before the deadline nothing is scanned.
    watch.tick(&ctx);
    assert!(watch.scan.is_none());
    // A finished scanner that never answered is reported, then retried later.
    let (tx, rx) = mpsc::sync_channel::<Scan>(1);
    drop(tx);
    watch.scan = Some(rx);
    watch.tick(&ctx);
    assert_eq!(shown(&watch).as_deref(), Some("Scan interrupted"));
    assert!(watch.scan.is_none() && watch.due > Instant::now());
    watch.rescan_now();
    assert!(watch.due <= Instant::now());
}

#[test]
fn port_picker_highlights_hides_missing_serial_and_blocks_driverless_ports() {
    let ctx = Context::default();
    theme::setup(&ctx);
    let ch340 = Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    };
    let esp = Port {
        tty: "ttyACM0".into(),
        vendor: 0x303a,
        product: 0x1001,
        driver: Some("cdc_acm".into()),
        serial: Some("34:85:18:A1:2C:04".into()),
        connection: None,
    };
    let no_driver = Port {
        tty: "ttyUSB1".into(),
        vendor: 0x067b,
        product: 0x2303,
        driver: None,
        serial: None,
        connection: None,
    };
    let mut ports = Ports::from_scan(Ok(Inventory {
        ports: vec![ch340.clone(), esp.clone(), no_driver.clone()],
        skipped: 0,
        truncated: false,
    }));
    let mut selected = Some(ch340.clone());
    let run = |ports: &mut Ports, selected: &mut Option<Port>, events: Vec<Event>| {
        let mut keep = true;
        let output = ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 600.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    keep = ports.show(ui, selected);
                });
            },
        );
        let texts: Vec<(String, Rect)> = output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) if !t.galley.elided => {
                    Some((t.galley.text().into(), Rect::from_min_size(t.pos, t.galley.size())))
                }
                _ => None,
            })
            .collect();
        (keep, texts)
    };
    let (_, labels) = run(&mut ports, &mut selected, vec![]);
    let joined: String = labels.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join("\n");
    for expected in
        ["USB serial ports", "3 ports", "CH340 USB-Serial", "34:85:18:A1:2C:04", "No driver", "Clear target"]
    {
        assert!(joined.contains(expected), "{expected} missing from {joined}");
    }
    assert!(!joined.contains("Unavailable"), "missing serial numbers stay hidden: {joined}");

    // Clicking the driverless row highlights it and disables Select.
    let bad_pos = labels.iter().find(|(s, _)| s == "Prolific USB-Serial").unwrap().1.center();
    let (keep, labels) = run(&mut ports, &mut selected, crate::tests::click_events(bad_pos).to_vec());
    assert!(keep);
    let sel_pos = labels.iter().find(|(s, _)| s == "Select").unwrap().1.center();
    let (keep, _) = run(&mut ports, &mut selected, crate::tests::click_events(sel_pos).to_vec());
    assert!(keep && selected.as_ref() == Some(&ch340), "driverless port cannot be selected");

    // ArrowUp moves highlight to ESP32 built-in USB, and Enter picks it.
    let (keep, _) = run(&mut ports, &mut selected, vec![crate::tests::key(Key::ArrowUp, Modifiers::NONE)]);
    assert!(keep);
    let (keep, _) = run(&mut ports, &mut selected, vec![crate::tests::key(Key::Enter, Modifiers::NONE)]);
    assert!(!keep && selected.as_ref() == Some(&esp));

    // Clear target clears the active port.
    let (keep, labels) = run(&mut ports, &mut selected, vec![]);
    assert!(keep);
    let clear_pos = labels.iter().find(|(s, _)| s == "Clear target").unwrap().1.center();
    let (keep, _) = run(&mut ports, &mut selected, crate::tests::click_events(clear_pos).to_vec());
    assert!(keep && selected.is_none());
}

#[test]
fn friendly_bridge_maps_windows_and_macos_drivers() {
    for (driver, expected) in [
        ("CH341SER", "CH340 USB-Serial"),
        ("CH341SER_A64", "CH340 USB-Serial"),
        ("AppleUSBCHCOM", "CH340 USB-Serial"),
        ("silabser", "CP210x USB-UART"),
        ("SiLabsUSBDriver", "CP210x USB-UART"),
        ("FTDIBUS", "FTDI USB-Serial"),
        ("AppleUSBFTDI", "FTDI USB-Serial"),
        ("usbser", "USB-CDC Serial"),
        ("AppleUSBACMData", "USB-CDC Serial"),
        ("Ser2pl", "Prolific USB-Serial"),
        ("AppleUSBPL2303", "Prolific USB-Serial"),
    ] {
        let port = Port {
            tty: "COM3".into(),
            vendor: 0x1234,
            product: 0x5678,
            driver: Some(driver.into()),
            serial: None,
            connection: None,
        };
        assert_eq!(friendly_bridge(&port), expected, "{driver}");
    }
}
