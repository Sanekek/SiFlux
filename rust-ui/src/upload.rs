//! Operator-only flow. Build trust never grants device consent.
use crate::{App, Dialog, Result, ports::Ports, theme};
use eframe::egui::*;
use embedded_lab::desktop::ports::{
    Port,
    upload::{
        Decision, Firmware, Interrupted, Review,
        avrdude::{Outcome, Progress, Upload},
        recover_upload,
    },
};
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub(super) type Recovery = Receiver<std::result::Result<Option<Interrupted>, String>>;

impl App {
    pub(super) fn check_upload_recovery(&mut self, root: std::path::PathBuf, ctx: Context) {
        let (tx, rx) = mpsc::sync_channel(1);
        self.recovery = Some(rx);
        let _ = thread::Builder::new().name("upload-recovery".into()).spawn(move || {
            let result = recover_upload(&root).map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_upload_recovery(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let Some(rx) = &self.recovery else { return };
        self.dialog = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Ok(None)) => None,
            Ok(Ok(Some(attempt))) => Some(Dialog::InterruptedUpload(attempt)),
            _ => Some(Dialog::Info(
                "Upload recovery unavailable",
                "The tool folder is busy or could not be checked safely. Let any active upload finish, then restart SiFlux. If an upload was interrupted, treat firmware as uncertain.",
            )),
        };
        self.recovery = None;
    }

    pub(super) fn ask_upload(&mut self, ctx: &Context) {
        if self.monitor.busy() || !self.agent.ready() || !self.finish_fields() {
            return;
        }
        if !embedded_lab::desktop::supports_upload(&self.board) {
            self.dialog = Some(Dialog::Info(
                "Upload unavailable",
                "Choose a supported classic AVR or ESP32 board in the board picker.",
            ));
            return;
        }
        if self.monitor.release_physical() {
            self.notice = "Released serial monitor before upload.".into();
        }
        if self.monitor.firmware.is_some() && self.monitor.source.is_some() && !self.stale() {
            self.dialog = Some(Dialog::Upload(Box::new(Flow::Pick(Ports::load(ctx)))));
            return;
        }
        match self.project.snapshot(&self.board, false, None) {
            Ok(mut snapshot) => {
                snapshot.for_upload = true;
                self.approve_build(ctx, snapshot);
            }
            Err(error) => self.notice = error.to_string(),
        }
    }
}

pub(super) enum Flow {
    Building,
    Pick(Ports),
    Checking(JoinHandle<std::result::Result<Review, String>>),
    Confirm(Box<Review>, bool),
    Running(Job),
    Finished(Outcome),
}

pub(super) struct Job {
    upload: Arc<Upload>,
    progress: Receiver<Progress>,
    stage: Progress,
    stopping: bool,
    handle: Option<JoinHandle<Outcome>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // Normal completion takes the handle before dropping the dialog.
        if let Some(handle) = self.handle.take() {
            self.upload.cancel();
            let _ = handle.join();
        }
    }
}

impl Job {
    fn start(review: Review, firmware: Arc<Firmware>, ctx: Context) -> Result<Self> {
        let grant = review.decide(Decision::ConfirmBoardResetAndUpload)?;
        let upload = Arc::new(Upload::default());
        let task = upload.clone();
        let (tx, progress) = mpsc::sync_channel(3);
        let handle = thread::Builder::new().name("siflux-upload".into()).spawn(move || {
            let result = crate::setup::tools().and_then(|root| {
                let lease = firmware.begin(grant)?;
                Ok(task.run(&root, lease, |stage| {
                    let _ = tx.try_send(stage);
                    ctx.request_repaint();
                }))
            });
            result.unwrap_or_else(|err| Outcome::NotStarted(err.to_string()))
        })?;
        Ok(Self { upload, progress, stage: Progress::Preparing, stopping: false, handle: Some(handle) })
    }

    fn stop(&mut self) {
        self.upload.cancel();
        self.stopping = true;
    }
}

#[derive(PartialEq, Debug)]
enum Choice {
    Wait,
    Cancel,
    Back,
    Approve,
}

fn confirmation(
    ui: &mut Ui,
    port: &Port,
    location: &str,
    manifest: &serde_json::Value,
    checked: &mut bool,
) -> Choice {
    let regions = manifest["regions"].as_array().map(Vec::as_slice).unwrap_or_default();
    let esp = manifest["chip_id"].is_u64();
    ui.strong("Confirm the physical board");
    Grid::new("upload-target").max_col_width((ui.available_width() - 145.).max(100.)).spacing([20., 5.]).show(
        ui,
        |ui| {
            let summary = if esp {
                format!("{} regions   ·   No chip erase", regions.len())
            } else {
                let end = regions.first().and_then(|r| r["bytes_half_open"][1].as_u64()).unwrap_or(0);
                format!("{end} bytes from address 0   ·   No chip erase")
            };
            for (label, value) in [
                ("Port", format!("/dev/{}   ·   USB {}", port.tty, location)),
                (
                    "Bridge",
                    format!(
                        "{:04x}:{:04x}   ·   {}",
                        port.vendor,
                        port.product,
                        port.driver.as_deref().unwrap_or("Unknown")
                    ),
                ),
                ("Serial number", port.serial.clone().unwrap_or_else(|| "Unavailable".into())),
                ("Processor", manifest["mcu"].as_str().unwrap_or_default().into()),
                (if esp { "Flash" } else { "Application" }, summary),
            ] {
                ui.label(label);
                ui.add(Label::new(RichText::new(&value).monospace()).wrap()).on_hover_text(value);
                ui.end_row();
            }
        },
    );
    if port.serial.is_none() {
        ui.colored_label(theme::rgb(0xdfbf93), "No USB serial number. Check the cable and physical USB location.");
    }
    if esp {
        ScrollArea::vertical().max_height(140.).show(ui, |ui| {
            for region in regions {
                let role = region["role"].as_str().unwrap_or("region");
                let start = region["bytes_half_open"][0].as_u64().unwrap_or(0);
                let end = region["bytes_half_open"][1].as_u64().unwrap_or(0);
                let len = end.saturating_sub(start);
                ui.label(RichText::new(format!("{role} · 0x{start:x} · {len} bytes")).small());
                ui.add(
                    Label::new(RichText::new(region["sha256"].as_str().unwrap_or_default()).monospace().size(11.))
                        .wrap(),
                );
            }
        });
    } else {
        let region = regions.first().unwrap_or(&serde_json::Value::Null);
        for (name, hash) in [("Flash", &region["sha256"]), ("HEX", &manifest["hex_sha256"])] {
            ui.label(RichText::new(format!("{name} SHA-256")).small());
            ui.add(Label::new(RichText::new(hash.as_str().unwrap_or_default()).monospace().size(11.)).wrap());
        }
    }
    ui.separator();
    ui.label("Opening a serial port can reset the board. Flashing replaces its sketch.");
    ui.checkbox(checked, "I checked the board, USB location, wiring and firmware.");
    ui.label(RichText::new("Approval lasts 30 seconds and applies only to this attempt.").small());
    ui.horizontal(|ui| {
        let cancel = ui.button("Cancel").clicked();
        let back = ui.button("Change port").clicked();
        let approve = ui.add_enabled(*checked, Button::new("Reset and upload")).clicked();
        if cancel {
            Choice::Cancel
        } else if back {
            Choice::Back
        } else if approve {
            Choice::Approve
        } else {
            Choice::Wait
        }
    })
    .inner
}

fn outcome_text(outcome: &Outcome) -> (Color32, String) {
    match outcome {
        Outcome::NotStarted(reason) => (Color32::LIGHT_RED, format!("Upload did not start. {reason}")),
        Outcome::ToolVerified { bytes, .. } => (crate::TEAL, format!("Uploader verified {bytes} bytes of flash.")),
        Outcome::Uncertain(reason) => (
            Color32::LIGHT_RED,
            format!(
                "Flash state uncertain. {reason}\nCheck the board before deciding whether to recover it. No automatic retry."
            ),
        ),
    }
}

impl Flow {
    pub(super) fn stop_active(&mut self) -> bool {
        if let Self::Running(job) = self {
            job.stop();
            return true;
        }
        false
    }

    fn take(&mut self) -> Self {
        std::mem::replace(self, Self::Building)
    }

    fn finish(&mut self, app: &mut App, outcome: Outcome) {
        app.notice = outcome_text(&outcome).1;
        *self = Self::Finished(outcome);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        ui.heading("Upload sketch");
        ui.label(format!("{}   ·   {}", app.project.main(), app.board_name()));
        ui.colored_label(theme::rgb(0xdfbf93), "Physical upload · Close other serial tools before approving.");
        ui.separator();
        if !matches!(self, Self::Finished(_) | Self::Running(_)) && (app.stale() || app.monitor.source.is_none()) {
            app.notice = "Project or board changed. Start a new upload review.".into();
            return false;
        }
        match self {
            Self::Building if app.monitor.busy() => {
                ui.label("Building the approved sketch…");
                if escape || ui.button("Cancel build").clicked() {
                    app.monitor.cancel();
                    return false;
                }
                return true;
            }
            Self::Finished(outcome) => {
                let (color, text) = outcome_text(outcome);
                ui.colored_label(color, text);
                ui.separator();
                return !escape && !ui.button("Close").clicked();
            }
            Self::Running(job) => {
                for stage in job.progress.try_iter() {
                    job.stage = stage;
                }
                let label = match job.stage {
                    Progress::Preparing => "Checking device, firmware and uploader…",
                    Progress::WritingAndVerifying => "Writing and verifying flash…",
                    Progress::CheckingReport => "Checking the verification report…",
                };
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(if job.stopping { "Cancelling…" } else { label });
                });
                if escape || ui.add_enabled(!job.stopping, Button::new("Cancel")).clicked() {
                    job.stop();
                }
                if job.handle.as_ref().is_some_and(JoinHandle::is_finished)
                    && let Some(handle) = job.handle.take()
                {
                    let outcome = handle
                        .join()
                        .unwrap_or_else(|_| Outcome::Uncertain("Upload worker stopped unexpectedly.".into()));
                    self.finish(app, outcome);
                    ui.ctx().request_repaint();
                } else {
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                }
                return true;
            }
            _ => {}
        }
        let Some(firmware) = app.monitor.firmware.clone() else {
            let reason = app.monitor.result["firmware_error"]
                .as_str()
                .or_else(|| app.monitor.result["error"].as_str())
                .unwrap_or("No validated application image.")
                .to_owned();
            self.finish(app, Outcome::NotStarted(format!("{reason} See Build output.")));
            ui.ctx().request_repaint();
            return true;
        };
        if escape {
            return false;
        }
        match self {
            Self::Building => *self = Self::Pick(Ports::load(ui.ctx())),
            Self::Pick(ports) => {
                ui.strong("Choose a USB serial port");
                let selected = ports.list(ui, true);
                ui.separator();
                if ui
                    .horizontal(|ui| {
                        ports.refresh(ui);
                        ui.button("Cancel").clicked()
                    })
                    .inner
                {
                    return false;
                }
                let Some(port) = selected else { return true };
                match thread::Builder::new()
                    .name("upload-review".into())
                    .spawn(move || firmware.review(&port).map_err(|error| error.to_string()))
                {
                    Ok(handle) => *self = Self::Checking(handle),
                    Err(e) => self.finish(app, Outcome::NotStarted(e.to_string())),
                }
            }
            Self::Checking(handle) => {
                ui.label("Checking the selected USB connection…");
                if ui.button("Cancel").clicked() {
                    return false;
                }
                if !handle.is_finished() {
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                    return true;
                }
                if let Self::Checking(handle) = self.take() {
                    match handle.join().unwrap_or_else(|_| Err("Device check failed.".into())) {
                        Ok(review) => *self = Self::Confirm(Box::new(review), false),
                        Err(message) => self.finish(app, Outcome::NotStarted(message)),
                    }
                }
            }
            Self::Confirm(review, checked) => {
                let (port, location, manifest) = review.target();
                match confirmation(ui, port, location, manifest, checked) {
                    Choice::Wait => return true,
                    Choice::Cancel => return false,
                    Choice::Back => *self = Self::Pick(Ports::load(ui.ctx())),
                    Choice::Approve => {
                        if let Self::Confirm(review, true) = self.take() {
                            match Job::start(*review, firmware, ui.ctx().clone()) {
                                Ok(job) => *self = Self::Running(job),
                                Err(e) => self.finish(app, Outcome::NotStarted(e.to_string())),
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        ui.ctx().request_repaint();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_lab::desktop::ports::Inventory;
    use serde_json::json;

    fn port() -> Port {
        Port { tty: "ttyUSB0".into(), vendor: 0x1a86, product: 0x7523, driver: Some("ch341".into()), serial: None }
    }

    // Render real widgets into a minimum-size headless viewport. No USB inventory
    // or tool process is involved in these input events.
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
                    ui.set_width(510.);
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
            let mut ports = Ports::Ready(Ok(Inventory { ports: vec![port()], skipped, truncated: false }));
            let mut selected = None;
            let mut draw = |ui: &mut Ui| selected = ports.list(ui, true);
            frame(&ctx, None, &mut draw);
            let labels = frame(&ctx, None, &mut draw);
            let pos = labels.iter().find(|(text, _)| text == "Review…").unwrap().1.center();
            frame(&ctx, Some(pos), &mut draw);
            assert_eq!(selected, (skipped == 0).then(port));
        }
    }

    #[test]
    fn confirmation_shows_both_hashes_and_needs_a_separate_click() {
        let ctx = Context::default();
        theme::setup(&ctx);
        let manifest = json!({"mcu":"atmega2560","hex_sha256":"a".repeat(64),
            "regions":[{"bytes_half_open":[0,253952],"sha256":"b".repeat(64)}]});
        let mut checked = false;
        let mut draw = |click| {
            let mut choice = Choice::Wait;
            let labels = frame(&ctx, click, |ui| {
                ui.heading("Upload sketch");
                ui.label("Sketch.ino · Arduino Mega 2560");
                ui.label("Physical upload · Close other serial tools before approving.");
                ui.separator();
                choice = confirmation(ui, &port(), "1-2", &manifest, &mut checked);
            });
            (choice, labels)
        };
        draw(None);
        let (_, labels) = draw(None);
        let pos = |label: &str| {
            labels
                .iter()
                .find(|(s, _)| s.contains(label))
                .unwrap_or_else(|| panic!("{label} missing in {labels:?}"))
                .1
                .center()
        };
        for label in [
            "ttyUSB0",
            "1a86:7523",
            "USB 1-2",
            "atmega2560",
            "253952",
            "No USB serial number",
            "30 seconds",
            "reset",
        ] {
            assert!(pos(label).y < 520.);
        }
        for digest in ["a".repeat(64), "b".repeat(64)] {
            assert!(labels.iter().any(|(s, _)| s == &digest));
        }
        let approve = pos("Reset and upload");
        assert!(approve.y < 520.);
        assert_eq!(draw(Some(approve)).0, Choice::Wait);
        assert_eq!(draw(Some(pos("I checked"))).0, Choice::Wait);
        assert_eq!(draw(Some(approve)).0, Choice::Approve);
    }

    #[test]
    fn stop_and_worker_exit_keep_uncertain_status_visible() {
        let (_fixture, mut app, ctx) = crate::tests::desktop();
        let (tx, progress) = mpsc::sync_channel(3);
        let (finish, wait) = mpsc::sync_channel(1);
        let mut flow = Flow::Running(Job {
            upload: Arc::new(Upload::default()),
            progress,
            stage: Progress::Preparing,
            stopping: false,
            handle: Some(thread::spawn(move || {
                let _ = wait.recv_timeout(Duration::from_secs(3));
                Outcome::Uncertain("cancelled after launch".into())
            })),
        });
        tx.send(Progress::WritingAndVerifying).unwrap();
        let labels = frame(&ctx, None, |ui| assert!(flow.show(ui, &mut app)));
        assert!(labels.iter().any(|(s, _)| s.contains("Writing and verifying")));
        assert!(flow.stop_active());
        let labels = frame(&ctx, None, |ui| assert!(flow.show(ui, &mut app)));
        assert!(labels.iter().any(|(s, _)| s.contains("Cancelling")));
        finish.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !matches!(flow, Flow::Finished(_)) && std::time::Instant::now() < deadline {
            frame(&ctx, None, |ui| assert!(flow.show(ui, &mut app)));
        }
        assert!(app.notice.contains("Flash state uncertain"));
    }

    #[test]
    fn cancellation_and_interrupted_write_are_distinct_from_verification() {
        let (_, error) = outcome_text(&Outcome::NotStarted("cancelled".into()));
        assert!(error.contains("did not start"));
        let (_, error) = outcome_text(&Outcome::Uncertain("connection lost".into()));
        assert!(error.contains("uncertain") && error.contains("No automatic retry"));
        let (_, ok) = outcome_text(&Outcome::ToolVerified { bytes: 222, mega_marker: None });
        assert!(ok.contains("verified 222 bytes"));
    }

    #[test]
    fn esp32_confirmation_lists_all_four_regions() {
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
        let labels = frame(&ctx, None, |ui| {
            let _ = confirmation(ui, &port(), "1-2", &manifest, &mut checked);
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
        ] {
            assert!(labels.iter().any(|(s, _)| s.contains(expected)), "{expected} missing in {labels:?}");
        }
    }
}
