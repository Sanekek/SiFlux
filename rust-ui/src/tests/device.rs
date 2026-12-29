use super::*;
use crate::project::After;

#[test]
fn upload_uses_separate_build_trust() {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    app.replace(Project::new("Sketch"), false).unwrap();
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
    for board in ["uno", "leonardo", "esp32", "d1-mini"] {
        app.select_board(named(board)).unwrap();
        dialog_click(&mut app, &ctx, "Upload");
        if embedded_lab::desktop::ports::upload::check_available(named(board)).is_err() {
            assert!(app.dialog.is_none() && app.notice.contains("needs Linux for now"), "{}", app.notice);
            continue;
        }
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
    // Without a selected port, clicking Upload opens the port picker when upload is available for the board.
    app.selected_port = None;
    app.select_board(named("uno")).unwrap();
    dialog_click(&mut app, &ctx, "Upload");
    if embedded_lab::desktop::ports::upload::check_available(app.board()).is_err() {
        assert!(app.dialog.is_none() && app.notice.contains("needs Linux for now"), "{}", app.notice);
        return;
    }
    assert!(matches!(app.dialog, Some(Dialog::Upload(_))));
    // Let the background port scan settle so the modal height stays fixed when clicking Cancel.
    let deadline = Instant::now() + Duration::from_secs(3);
    while dialog_labels(&mut app, &ctx).contains("Scanning…") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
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
