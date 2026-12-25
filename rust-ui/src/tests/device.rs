use super::*;
use crate::project::After;

#[test]
fn usb_inventory_shows_partial_results_and_handles_worker_loss() {
    use embedded_lab::desktop::ports::{Inventory, Port};
    use ports::Ports;
    let (_fixture, mut app, ctx) = desktop();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.dialog = Some(Dialog::Ports(Ports::Loading(rx)));
    assert!(dialog_labels(&mut app, &ctx).contains("Reading Linux"));
    let port = Port {
        tty: "ttyACM0".into(),
        vendor: 0x2341,
        product: 0x43,
        driver: Some("cdc_acm".into()),
        serial: None,
        connection: None,
    };
    assert!(tx.send(Ok(Inventory { ports: vec![port], skipped: 1, truncated: true })).is_ok());
    let labels = dialog_labels(&mut app, &ctx);
    for text in ["Skipped 1", "incomplete", "/dev/ttyACM0", "2341:0043", "cdc_acm", "Unavailable"] {
        assert!(labels.contains(text), "{labels}");
    }
    app.dialog = Some(Dialog::Ports(Ports::Ready(Ok(Inventory::default()))));
    assert!(dialog_labels(&mut app, &ctx).contains("No ttyACM"));
    let (_, rx) = std::sync::mpsc::sync_channel(1);
    app.dialog = Some(Dialog::Ports(Ports::Loading(rx)));
    assert!(dialog_labels(&mut app, &ctx).contains("Scan interrupted"));
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none());
}

#[test]
fn upload_uses_separate_build_trust() {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    // Pre-select a USB board destination so Upload proceeds directly to build trust.
    app.on_board = true;
    app.selected_port = Some(embedded_lab::desktop::ports::Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    });
    for board in [
        "uno",
        "nano",
        "nano-old",
        "nano168",
        "mega2560",
        "mega1280",
        "leonardo",
        "micro",
        "esp32",
        "esp32s2",
        "esp32s3",
        "esp32c3",
        "esp32c6",
        "esp32cam",
        "nodemcu-32s",
        "esp32doit-devkit-v1",
        "lolin32",
        "c3-supermini",
        "c6-supermini",
        "xiao-c3",
        "xiao-c6",
        "xiao-s3",
        "nano-esp32",
        "nodemcu",
        "d1-mini",
        "esp8266",
    ] {
        app.select_board(named(board)).unwrap();
        dialog_click(&mut app, &ctx, "Upload");
        if embedded_lab::desktop::family(board) == Some(Family::Esp32) && !BUILDS_ESP32 {
            assert!(app.dialog.is_none() && app.notice.contains("needs Linux for now"), "{}", app.notice);
            continue;
        }
        let text = dialog_labels(&mut app, &ctx);
        assert!(text.contains("Build for upload review") && text.contains("Build once"), "{text}");
        assert!(matches!(&app.dialog, Some(Dialog::Build(snapshot, _))
            if snapshot.after == After::Upload && !snapshot.simulate && snapshot.board.id == board));
        dialog_click(&mut app, &ctx, "Cancel");
        assert!(!app.monitor.busy() && app.dialog.is_none());
    }
    // Without a selected port, clicking Upload opens the port picker first.
    app.selected_port = None;
    app.select_board(named("uno")).unwrap();
    dialog_click(&mut app, &ctx, "Upload");
    assert!(matches!(app.dialog, Some(Dialog::Upload(_))));
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none());
}

#[test]
fn upload_rejects_stale_and_failed_builds_without_scanning() {
    let (_fixture, mut app, ctx) = desktop();
    app.monitor.source = Some((app.project.clone(), named("mega2560")));
    app.upload = Some(upload::InlineUpload::Building(After::Upload));
    app.poll_inline_upload(&ctx);
    assert!(app.upload.is_none() && app.notice.contains("changed"));
    app.monitor.source = Some((app.project.clone(), app.board()));
    app.monitor.result = json!({"firmware_error":"Invalid HEX checksum"});
    app.upload = Some(upload::InlineUpload::Building(After::Upload));
    app.poll_inline_upload(&ctx);
    assert!(
        matches!(&app.upload, Some(upload::InlineUpload::Failed(msg)) if msg.contains("Invalid HEX checksum"))
    );
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Upload did not start") && text.contains("Invalid HEX checksum"), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn upload_recovery_waits_for_dialog_and_acknowledgement() {
    use std::os::unix::fs::MetadataExt;
    let (fixture, mut app, ctx) = desktop();
    let dir = fixture.0.join(".siflux-upload-v1");
    create_dir(&dir).unwrap();
    let inode = dir.metadata().unwrap().ino();
    fs::write(dir.join(".writing"), format!("SiFlux upload v1 {inode}\n")).unwrap();
    fs::write(dir.join("application.hex"), b"fixture").unwrap();
    app.dialog = Some(Dialog::Info("Existing dialog", "Keep this"));
    app.check_upload_recovery(fixture.0.clone(), ctx.clone());
    app.poll_upload_recovery();
    assert!(matches!(app.dialog, Some(Dialog::Info("Existing dialog", _))));
    app.dialog = None;
    let end = Instant::now() + Duration::from_secs(3);
    while app.recovery.is_some() {
        assert!(Instant::now() < end);
        app.poll_upload_recovery();
        std::thread::sleep(Duration::from_millis(2));
    }
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Upload interrupted") && text.contains("Firmware state is uncertain"), "{text}");
    assert!(!dir.join("application.hex").exists() && dir.join(".writing").exists());
    dialog_click(&mut app, &ctx, "Acknowledge");
    assert!(app.dialog.is_none() && !dir.exists() && !app.monitor.busy());
}

#[test]
fn destination_picker_switches_primary_action_and_serial_controls() {
    let (_fixture, mut app, ctx) = desktop();
    app.select_board(named("esp32")).unwrap();
    app.monitor.tab = 2;
    app.monitor.show = true;
    let sim = dialog_labels(&mut app, &ctx);
    for text in ["Simulator", "Run", "F5", "9600 baud"] {
        assert!(sim.contains(text), "{text} in {sim}");
    }
    assert!(!sim.contains("Upload") && !sim.contains("Connect"), "{sim}");

    // A board destination without a port asks for one.
    app.on_board = true;
    let board = dialog_labels(&mut app, &ctx);
    for text in ["No port", "Upload", "Connect…", "Not connected", "Choose a USB port in the toolbar to send"] {
        assert!(board.contains(text), "{text} in {board}");
    }
    assert!(!board.contains("F5"), "{board}");
    app.selected_port = Some(embedded_lab::desktop::ports::Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    });
    let board = dialog_labels(&mut app, &ctx);
    assert!(board.contains("ttyUSB0") && board.contains("Connect to /dev/ttyUSB0 to send"), "{board}");
    assert!(matches!(&app.monitor.destination, crate::run::Destination::Board(Some(tty)) if tty == "ttyUSB0"));

    // F5 returns to the simulator; Ctrl+U returns to the board. Neither forgets the port.
    let press = |app: &mut App, key_event: Event| {
        let _ = ctx.run(RawInput { events: vec![key_event], ..Default::default() }, |ctx| app.shortcuts(ctx));
        app.dialog = None;
    };
    press(&mut app, key(Key::F5, Modifiers::NONE));
    assert!(!app.on_board && app.selected_port.is_some());
    press(&mut app, key(Key::U, Modifiers::CTRL));
    assert!(app.on_board);
}

#[test]
fn destination_menu_keeps_port_details_in_hover_text() {
    use embedded_lab::desktop::ports::{Inventory, Port};
    let ctx = context();
    let ready = Port {
        tty: "ttyUSB0".into(),
        vendor: 0x10c4,
        product: 0xea60,
        driver: Some("cp210x".into()),
        serial: Some("0001".into()),
        connection: Some("3-1:14".into()),
    };
    let missing = Port {
        tty: "ttyUSB1".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: None,
        serial: None,
        connection: None,
    };
    let render = |ports: Vec<Port>| {
        let mut menu = crate::device::ports::Watch::fixed(Ok(Inventory { ports, skipped: 0, truncated: false }));
        let out = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| menu.popover(ui, true, true, None));
        });
        text_shapes(out).map(|(text, ..)| text).collect::<Vec<_>>().join("|")
    };
    let menu = render(vec![ready, missing]);
    for text in ["Simulator", "CP210x USB-UART", "ttyUSB0", "CH340 USB-Serial", "No driver"] {
        assert!(menu.contains(text), "{text} in {menu}");
    }
    for clutter in ["10c4:ea60", "cp210x", "0001", "/dev/", "Offline", "Ports stay closed", "Selected", "Refresh"]
    {
        assert!(!menu.contains(clutter), "{clutter} in {menu}");
    }
    assert!(render(vec![]).contains("No USB boards"));
}
