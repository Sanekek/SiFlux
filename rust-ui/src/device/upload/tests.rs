use super::*;
use crate::tests::named;
use crate::theme;
use embedded_lab::desktop::ports::Inventory;
use serde_json::json;

fn port() -> Port {
    Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    }
}

fn frame(ctx: &Context, click: Option<Pos2>, mut draw: impl FnMut(&mut Ui)) -> Vec<(String, Rect)> {
    let events = click.map(|pos| crate::tests::click_events(pos).to_vec()).unwrap_or_default();
    let output = ctx.run(
        RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 550.))),
            ..Default::default()
        },
        |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ui.set_width(476.);
                draw(ui);
            });
        },
    );
    output
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            Shape::Text(t) if !t.galley.elided => {
                Some((t.galley.text().into(), Rect::from_min_size(t.pos, t.galley.size())))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn explicit_port_choice_requires_complete_inventory() {
    for skipped in [0, 1] {
        let ctx = Context::default();
        theme::setup(&ctx);
        let mut ports = Ports::from_scan(Ok(Inventory { ports: vec![port()], skipped, truncated: false }));
        let mut selected = None;
        let mut draw = |ui: &mut Ui| {
            if let PickerResult::Picked(p) =
                ports.show_picker(ui, "Upload sketch", None, HeaderIcon::Upload, "Select", None, |_| {})
            {
                selected = Some(p);
            }
        };
        frame(&ctx, None, &mut draw);
        let labels = frame(&ctx, None, &mut draw);
        let pos = labels.iter().find(|(text, _)| text == "Select").unwrap().1.center();
        frame(&ctx, Some(pos), &mut draw);
        assert_eq!(selected, (skipped == 0).then(port));
    }
}

#[test]
fn confirmation_shows_hashes_when_expanded_and_needs_a_separate_click() {
    let ctx = Context::default();
    theme::setup(&ctx);
    let manifest = json!({"mcu":"atmega2560","hex_sha256":"a".repeat(64),
        "regions":[{"bytes_half_open":[0,253952],"sha256":"b".repeat(64)}]});
    let mut checked = false;
    let mut details = false;
    let mut draw = |click| {
        let mut choice = Choice::Wait;
        let p = port();
        let target = ConfirmTarget {
            sketch: "Sketch.ino",
            board: named("mega2560"),
            port: &p,
            location: "1-2",
            reconnects: false,
            manifest: &manifest,
        };
        let labels = frame(&ctx, click, |ui| {
            choice = confirmation(ui, MODAL_WIDTH, &target, &mut checked, &mut details);
        });
        (choice, labels)
    };
    draw(None);
    let (_, labels) = draw(None);
    let find = |labels: &[(String, Rect)], needle: &str| {
        labels
            .iter()
            .find(|(s, _)| s.contains(needle))
            .unwrap_or_else(|| panic!("{needle} missing in {labels:?}"))
            .1
            .center()
    };
    for expected in ["ttyUSB0", "CH340", "USB 1-2", "253952", "atmega2560"] {
        assert!(find(&labels, expected).y < 520.);
    }
    assert!(labels.iter().all(|(s, _)| s != "Settings" && !s.contains("reconnect") && !s.contains("Serial goes")));
    // Expand details to inspect both SHA-256 digests.
    let toggle = find(&labels, "Firmware & USB details");
    let _ = draw(Some(toggle));
    let (_, expanded) = draw(None);
    for digest in ["a".repeat(64), "b".repeat(64)] {
        assert!(expanded.iter().any(|(s, _)| s == &digest), "missing {digest} in {expanded:?}");
    }
    let approve = expanded.iter().find(|(s, _)| s == "Upload").unwrap().1.center();
    assert_eq!(draw(Some(approve)).0, Choice::Wait);
    assert_eq!(draw(Some(find(&expanded, "Confirmed"))).0, Choice::Wait);
    assert_eq!(draw(Some(approve)).0, Choice::Approve);
}

#[test]
fn stop_and_worker_exit_keep_uncertain_status_visible() {
    let (_fixture, mut app, ctx) = crate::tests::desktop();
    let (tx, progress) = mpsc::sync_channel(3);
    let (finish, wait) = mpsc::sync_channel(1);
    app.selected_port = Some(port());
    let uncertain = Outcome::Uncertain("cancelled after launch".into());
    let done = Done { outcome: uncertain, port: None, place: None };
    let mut job = Job::pretend(named("uno"), port(), done, wait);
    job.progress = progress;
    app.upload = Some(InlineUpload::Running { tty: "ttyUSB0".into(), job });
    tx.send(Progress::WritingAndVerifying).unwrap();
    app.poll_inline_upload(&ctx);
    let labels = frame(&ctx, None, |ui| {
        let _ = show_inline_banner(ui, &mut app.upload, "Sketch.ino", None, (0, String::new()), None);
    });
    assert!(labels.iter().any(|(s, _)| s.contains("Writing and verifying")));
    assert!(app.stop_active_upload());
    let labels = frame(&ctx, None, |ui| {
        let _ = show_inline_banner(ui, &mut app.upload, "Sketch.ino", None, (0, String::new()), None);
    });
    assert!(labels.iter().any(|(s, _)| s.contains("Cancelling")));
    finish.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while app.dialog.is_none() && std::time::Instant::now() < deadline {
        app.poll_inline_upload(&ctx);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(matches!(app.dialog, Some(Dialog::Upload(_))));
    assert!(app.notice.contains("Flash state uncertain"));
    assert!(app.selected_port.is_none(), "the board is gone");
}

#[test]
fn esp32_confirmation_lists_all_four_regions_when_expanded() {
    let ctx = Context::default();
    theme::setup(&ctx);
    let manifest = json!({
        "mcu": "esp32",
        "chip_id": 0,
        "regions": [
            {"role": "bootloader", "bytes_half_open": [0x1000, 0x5000], "sha256": "1".repeat(64)},
            {"role": "partitions", "bytes_half_open": [0x8000, 0x8c00], "sha256": "2".repeat(64)},
            {"role": "ota", "bytes_half_open": [0xe000, 0x10000], "sha256": "3".repeat(64)},
            {"role": "application", "bytes_half_open": [0x10000, 0x20000], "sha256": "4".repeat(64)}
        ]
    });
    let mut checked = false;
    let mut details = true;
    let p = port();
    let target = ConfirmTarget {
        sketch: "Sketch.ino",
        board: named("esp32:PSRAM=enabled,PartitionScheme=no_ota"),
        port: &p,
        location: "1-2",
        reconnects: false,
        manifest: &manifest,
    };
    let labels = frame(&ctx, None, |ui| {
        let _ = confirmation(ui, MODAL_WIDTH, &target, &mut checked, &mut details);
    });
    for expected in [
        "ttyUSB0",
        "USB 1-2",
        "1a86:7523",
        "esp32",
        "4 regions",
        "No chip erase",
        "bootloader",
        "partitions",
        "ota",
        "application",
        "Settings",
        "PSRAM On, App space 2 MB · 1.9 MB files",
    ] {
        assert!(labels.iter().any(|(s, _)| s.contains(expected)), "{expected} missing in {labels:?}");
    }
}

#[test]
fn esp8266_confirmation_shows_the_one_program_and_its_hash() {
    let ctx = Context::default();
    theme::setup(&ctx);
    let region = json!({"role":"application","bytes_half_open":[0,268192],"sha256":"c".repeat(64)});
    let manifest = json!({"mcu":"esp8266","regions":[region]});
    let p = port();
    let target = ConfirmTarget {
        sketch: "Sketch.ino",
        board: named("d1-mini"),
        port: &p,
        location: "1-2",
        reconnects: false,
        manifest: &manifest,
    };
    let labels = frame(&ctx, None, |ui| {
        let _ = confirmation(ui, MODAL_WIDTH, &target, &mut false, &mut true);
    });
    let text = labels.into_iter().map(|(text, _)| text).collect::<Vec<_>>().join("\n");
    for expected in ["268192 bytes · No chip erase", "(esp8266, SHA-256)", "D1 mini", &"c".repeat(64)] {
        assert!(text.contains(expected), "{expected} missing in {text}");
    }
    assert!(!text.contains("HEX") && !text.contains("Serial goes") && !text.contains("reconnect"), "{text}");
}

#[test]
fn built_in_usb_says_what_the_approval_covers_and_where_serial_goes() {
    let ctx = Context::default();
    theme::setup(&ctx);
    let manifest = json!({"mcu": "esp32s3", "chip_id": 9, "regions": []});
    let native = Port { vendor: 0x303a, product: 0x1001, driver: Some("cdc_acm".into()), ..port() };
    let labels = |board: &str, port: &Port| {
        let target = ConfirmTarget {
            sketch: "Sketch.ino",
            board: named(board),
            port,
            location: "3-1",
            reconnects: port.vendor == 0x303a,
            manifest: &manifest,
        };
        let labels = frame(&ctx, None, |ui| {
            let _ = confirmation(ui, MODAL_WIDTH, &target, &mut false, &mut false);
        });
        labels.into_iter().map(|(text, _)| text).collect::<Vec<_>>().join("\n")
    };
    let text = labels("esp32s3", &native);
    assert!(text.contains("may reconnect once on this USB port") && text.contains("ESP32 built-in USB"), "{text}");
    assert!(text.contains("Serial goes to the USB-UART chip, not to this port"), "{text}");
    assert!(!labels("esp32s3:CDCOnBoot=cdc", &native).contains("Serial goes"));
    assert!(!labels("esp32s3", &port()).contains("Serial goes"));
    assert!(labels("esp32s3:CDCOnBoot=cdc", &port()).contains("Serial goes to the built-in USB"));
    assert!(!labels("esp32", &port()).contains("Serial goes"));
    // Without a USB-UART chip there is no setting to change.
    assert!(!labels("xiao-c3", &native).contains("Serial goes"));
    let adapter = labels("xiao-c3", &port());
    assert!(adapter.contains("Use Serial0") && !adapter.contains("board settings"), "{adapter}");
    // The port of a sketch from another program is still the USB of the board.
    let own = Port { vendor: 0x2341, product: 0x0070, ..port() };
    assert!(!labels("nano-esp32", &own).contains("Serial0"));
}
