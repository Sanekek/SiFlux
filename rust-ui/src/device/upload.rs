//! Uploads to physical boards. Trust in a project never allows one. The user approves each, or lets an
//! assistant go on with one board, see `assistant::uploads`.
use crate::{
    App, Dialog, Result,
    assistant::uploads::{Asker, Sent},
    device::ports::{
        HeaderIcon, MODAL_WIDTH, PickerResult, Ports, action_button, friendly_bridge, identity_hint, modal_footer,
        modal_header, serial_hint, target_card,
    },
    project::{After, Snapshot},
    theme::{INK, MUTED, PAPER, SEP, TEAL, rgb},
};
use eframe::egui::*;
use embedded_lab::desktop::{
    Board,
    ports::{
        Port, attachment, port_path,
        upload::{
            self, Decision, Firmware, Interrupted, Outcome, Progress, Review, Upload, after_upload,
            recover_upload, settled,
        },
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

pub(crate) type Recovery = Receiver<std::result::Result<Option<Interrupted>, String>>;

impl App {
    pub(crate) fn check_upload_recovery(&mut self, root: std::path::PathBuf, ctx: Context) {
        let (tx, rx) = mpsc::sync_channel(1);
        self.recovery = Some(rx);
        let _ = thread::Builder::new().name("upload-recovery".into()).spawn(move || {
            let result = recover_upload(&root).map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(crate) fn poll_upload_recovery(&mut self) {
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

    pub(crate) fn upload_busy(&self) -> bool {
        matches!(
            self.upload,
            Some(InlineUpload::Building(_) | InlineUpload::Checking { .. } | InlineUpload::Running { .. })
        )
    }

    /// Whether the uploader works on a board.
    pub(crate) fn upload_runs(&self) -> bool {
        matches!(self.upload, Some(InlineUpload::Running { .. }))
    }

    pub(crate) fn stop_active_upload(&mut self) -> bool {
        if let Some(InlineUpload::Running { job, .. }) = &mut self.upload {
            job.stop();
            return true;
        }
        false
    }

    pub(crate) fn ask_upload(&mut self, ctx: &Context) {
        if self.saves_program() {
            self.ask_program(ctx);
            return;
        }
        if let Err(error) = upload::check_available(self.board()) {
            self.notice = error.to_string();
            return;
        }
        if self.monitor.busy() || self.upload_busy() || !self.agent.ready() || !self.finish_fields() {
            return;
        }
        if self.monitor.release_physical() {
            self.notice = "Released serial monitor before upload.".into();
        }
        if self.selected_port.is_none() {
            self.dialog = Some(Dialog::Upload(Box::new(Flow::Pick(Ports::load(ctx), None))));
            return;
        }
        self.continue_upload_with_port(ctx);
    }

    pub(crate) fn continue_upload_with_port(&mut self, ctx: &Context) {
        if let Err(error) = upload::check_available(self.board()) {
            self.notice = error.to_string();
            return;
        }
        if self.upload_busy() || self.agent.uploads.busy() {
            self.notice = "Wait until the current upload ends, or stop it.".into();
            return;
        }
        let Some(port) = self.selected_port.clone() else {
            self.dialog = Some(Dialog::Upload(Box::new(Flow::Pick(Ports::load(ctx), None))));
            return;
        };
        if let Some(firmware) = self.monitor.firmware.clone()
            && self.monitor.source.is_some()
            && !self.stale()
        {
            self.start_device_check(ctx, port, firmware);
            return;
        }
        let snapshot = self.project.snapshot(self.board(), false);
        self.begin_snapshot(ctx, snapshot.map(|snapshot| Snapshot { after: After::Upload, ..snapshot }));
    }

    /// Fails the upload that is on. One that an assistant asked for has its own place for the reason.
    fn upload_failed(&mut self, message: String, unplugged: bool) {
        self.asked_upload_failed(&message, unplugged);
        self.agent.uploads.revoke(None);
        self.bridge.wary = true;
        self.notice.clone_from(&message);
        self.upload = Some(InlineUpload::Failed(message));
    }

    /// How far the upload is, in percent, and how long it takes already.
    pub(crate) fn upload_progress(&self) -> (u8, Duration) {
        match &self.upload {
            Some(InlineUpload::Running { job, .. }) => (job.progress().0, job.started.elapsed()),
            _ => (0, Duration::ZERO),
        }
    }

    pub(crate) fn start_device_check(&mut self, ctx: &Context, port: Port, firmware: Arc<Firmware>) {
        self.bridge.runs.forget_uploads();
        let asked = self.agent.uploads.sending();
        if !asked {
            self.monitor.show = true;
            self.monitor.tab = 0;
        }
        let check_port = port.clone();
        let wake = ctx.clone();
        match thread::Builder::new().name("upload-review".into()).spawn(move || {
            let review = firmware.review(&check_port).map_err(|error| error.to_string());
            // After the review, which only goes on with the device that it found.
            let place = attachment(&check_port);
            wake.request_repaint();
            Checked { review, place }
        }) {
            Ok(handle) => {
                self.notice = format!("Checking {}…", port_path(&port.tty));
                self.upload = Some(InlineUpload::Checking { port, asked, handle });
            }
            Err(error) => self.upload_failed(format!("Upload did not start. {error}"), false),
        }
    }

    pub(crate) fn start_upload_job(&mut self, ctx: &Context, review: Review, firmware: Arc<Firmware>) {
        let tty = review.target().0.tty.clone();
        let reconnects = review.may_reconnect();
        let asked = self.agent.uploads.sending();
        if !asked {
            self.monitor.show = true;
            self.monitor.tab = 0;
        }
        match Job::start(review, firmware, asked, ctx.clone()) {
            Ok(job) => {
                self.notice = format!("Uploading to {}…", port_path(&tty));
                if reconnects {
                    self.notice += " The board may reconnect once.";
                }
                self.upload = Some(InlineUpload::Running { tty, job });
            }
            Err(error) => self.upload_failed(format!("Upload did not start. {error}"), false),
        }
    }

    pub(crate) fn poll_inline_upload(&mut self, ctx: &Context) {
        let Some(state) = self.upload.take() else {
            return;
        };
        match state {
            InlineUpload::Building(after) => {
                if self.monitor.busy() {
                    self.upload = Some(InlineUpload::Building(after));
                    return;
                }
                if self.stale() || self.monitor.source.is_none() {
                    self.notice = "Project or board changed. Start a new upload.".into();
                    return;
                }
                if after == After::Save {
                    // The build says itself what went wrong.
                    if !self.monitor.program.is_empty() {
                        self.show_program();
                    }
                    return;
                }
                let Some(firmware) = self.monitor.firmware.clone() else {
                    let reason = self.monitor.result["firmware_error"]
                        .as_str()
                        .or_else(|| self.monitor.result["error"].as_str())
                        .unwrap_or("No validated application image.")
                        .to_owned();
                    let message = format!("Upload did not start. {reason}");
                    self.notice.clone_from(&message);
                    self.upload = Some(InlineUpload::Failed(message));
                    self.monitor.show = true;
                    return;
                };
                if let Some(port) = self.selected_port.clone() {
                    self.start_device_check(ctx, port, firmware);
                } else {
                    self.dialog = Some(Dialog::Upload(Box::new(Flow::Pick(Ports::load(ctx), None))));
                }
            }
            InlineUpload::Checking { port, asked, handle } => {
                if !handle.is_finished() {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    self.upload = Some(InlineUpload::Checking { port, asked, handle });
                    return;
                }
                if asked && !self.agent.uploads.sending() {
                    // It was stopped meanwhile.
                    return;
                }
                if asked && !(self.on_board && self.selected_port.as_ref() == Some(&port)) {
                    let message = "Upload did not start. You chose another place for it meanwhile.";
                    self.upload_failed(message.into(), false);
                    return;
                }
                if self.stale() || self.monitor.source.is_none() {
                    self.notice = "Project or board changed. Start a new upload.".into();
                    return;
                }
                let Some(firmware) = self.monitor.firmware.clone() else {
                    self.upload_failed("No validated application image.".into(), false);
                    return;
                };
                let checked = handle.join();
                let Checked { review, place } = checked
                    .unwrap_or_else(|_| Checked { review: Err("Device check failed.".into()), place: None });
                if !self.agent.uploads.covers(place.as_deref()) {
                    let message = format!("Upload did not start. {} was unplugged.", self.board().name);
                    self.upload_failed(message, true);
                    return;
                }
                match review {
                    Ok(review) => {
                        if self.confirm_hardware {
                            self.dialog = Some(Dialog::Upload(Box::new(Flow::Confirm {
                                review: Box::new(review),
                                checked: false,
                                details: false,
                            })));
                        } else {
                            self.start_upload_job(ctx, review, firmware);
                        }
                    }
                    Err(message) => {
                        if asked {
                            // The next attempt asks for the port.
                            self.selected_port = None;
                        }
                        self.upload_failed(format!("Upload did not start. {message}"), false);
                    }
                }
            }
            InlineUpload::Running { tty, mut job } => {
                for stage in job.progress.try_iter() {
                    job.stage = stage;
                }
                if job.handle.as_ref().is_some_and(JoinHandle::is_finished)
                    && let Some(handle) = job.handle.take()
                {
                    let done = handle.join().unwrap_or_else(|_| Done {
                        outcome: Outcome::Uncertain("Upload worker stopped unexpectedly.".into()),
                        port: None,
                        place: None,
                    });
                    let port = if self.selected_port.as_ref() == Some(&job.port) {
                        self.selected_port.clone_from(&done.port);
                        done.port.ok_or("The board did not come back after its restart.")
                    } else {
                        Err("The user chose another port meanwhile.")
                    };
                    self.finish_inline_upload(ctx, tty, &job, done.outcome, port, done.place);
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    self.upload = Some(InlineUpload::Running { tty, job });
                }
            }
            other @ (InlineUpload::Verified { .. } | InlineUpload::Failed(_)) => {
                self.upload = Some(other);
            }
        }
    }

    fn finish_inline_upload(
        &mut self,
        ctx: &Context,
        tty: String,
        job: &Job,
        outcome: Outcome,
        port: std::result::Result<Port, &'static str>,
        place: Option<String>,
    ) {
        let board = job.board;
        self.notice = outcome_text(&outcome).1;
        match outcome {
            Outcome::ToolVerified { bytes, running, .. } => {
                let start = (!running).then(|| start_by_hand(board));
                if let Some(start) = start {
                    self.notice += &format!(" {start}.");
                }
                self.upload = Some(InlineUpload::Verified { tty, bytes, start });
                if job.reconnects {
                    self.agent.uploads.board_restarted();
                }
                self.asked_upload_done(ctx, Sent { board, bytes, port, place, start, stopped: job.stopping });
            }
            Outcome::NotStarted(reason) => {
                self.upload_failed(format!("Upload did not start. {reason}"), false);
            }
            // The chat shows it, if it is there.
            Outcome::Uncertain(_)
                if self.agent.uploads.asker() == Some(Asker::Chat) && self.panes.layout.right =>
            {
                self.upload_failed(self.notice.clone(), false);
            }
            outcome @ Outcome::Uncertain(_) => {
                self.upload_failed(self.notice.clone(), false);
                self.upload = None;
                self.dialog = Some(Dialog::Upload(Box::new(Flow::Finished(outcome))));
            }
        }
    }

    /// The device was checked, and an upload to the selected port runs until the sender says so.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn pretend_upload(&mut self, outcome: Outcome, place: Option<&str>) -> mpsc::SyncSender<()> {
        let (finish, wait) = mpsc::sync_channel(1);
        let port = self.selected_port.clone().unwrap();
        let done = Done { outcome, port: Some(port.clone()), place: place.map(str::to_owned) };
        let tty = port.tty.clone();
        self.upload = Some(InlineUpload::Running { tty, job: Job::pretend(self.board(), port, done, wait) });
        finish
    }

    pub(crate) fn apply_inline_action(&mut self, ctx: &Context, action: InlineAction) {
        match action {
            InlineAction::None => {}
            InlineAction::CancelBuild => {
                self.monitor.cancel();
                self.upload = None;
                self.notice = "Build cancelled.".into();
            }
            InlineAction::Dismiss => {
                if self.agent.uploads.sending() && !self.upload_runs() {
                    self.stop_asked_upload();
                }
                self.upload = None;
            }
            InlineAction::PickPort => {
                self.upload = None;
                self.dialog = Some(Dialog::Upload(Box::new(Flow::Pick(Ports::load(ctx), None))));
            }
        }
    }
}

pub(crate) enum InlineAction {
    None,
    CancelBuild,
    Dismiss,
    PickPort,
}

pub(crate) fn show_inline_banner(
    ui: &mut Ui,
    upload: &mut Option<InlineUpload>,
    sketch: &str,
    selected_port: Option<&Port>,
    build_progress: (u8, String),
    build_elapsed: Option<Duration>,
) -> InlineAction {
    let Some(state) = upload.as_mut() else {
        return InlineAction::None;
    };
    let mut action = InlineAction::None;
    match state {
        InlineUpload::Building(_) => {
            let (pct, stage) = if build_progress.1.is_empty() {
                (build_progress.0.max(5), format!("Building {sketch}…"))
            } else {
                build_progress
            };
            let meta = selected_port
                .map(|p| format!("{sketch} · {}", port_path(&p.tty)))
                .unwrap_or_else(|| sketch.to_owned());
            if crate::run::build_view::progress_banner(
                ui,
                pct,
                crate::theme::SIM,
                &stage,
                &meta,
                build_elapsed,
                true,
            ) {
                action = InlineAction::CancelBuild;
            }
            return action;
        }
        InlineUpload::Checking { port, .. } => {
            let stage = format!("Checking {}…", port_path(&port.tty));
            let meta = friendly_bridge(port);
            if crate::run::build_view::progress_banner(ui, 5, TEAL, &stage, meta, None, true) {
                action = InlineAction::Dismiss;
            }
            return action;
        }
        InlineUpload::Running { tty, job } => {
            let (pct, stage) = if job.stopping { (0, "Cancelling upload…") } else { job.progress() };
            let meta = port_path(tty);
            if crate::run::build_view::progress_banner(
                ui,
                pct,
                TEAL,
                stage,
                &meta,
                Some(job.started.elapsed()),
                !job.stopping,
            ) {
                job.stop();
            }
            return action;
        }
        _ => {}
    }
    if let InlineUpload::Verified { tty, bytes, start } = state {
        let size = crate::run::build_view::fmt_bytes(*bytes as u64);
        ui.horizontal(|ui| {
            Frame::NONE
                .fill(rgb(0x18211f))
                .stroke(Stroke::new(1_f32, rgb(0x2a453f)))
                .corner_radius(2)
                .inner_margin(Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.set_height(20.);
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.;
                        let path = port_path(tty);
                        ui.label(RichText::new(format!("✔ Uploaded {size} · {path}")).color(TEAL))
                            .on_hover_text(format!("Verified {bytes} bytes on {path}"));
                        if let Some(start) = start {
                            ui.label(RichText::new(*start).color(INK));
                        }
                        let (x_rect, x_res) = ui.allocate_exact_size(vec2(18., 18.), Sense::click());
                        let x_res = x_res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Dismiss");
                        let c = x_rect.center();
                        let stroke = Stroke::new(1.4_f32, if x_res.hovered() { INK } else { MUTED });
                        let d = 4.5;
                        ui.painter().line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
                        ui.painter().line_segment([c + vec2(d, -d), c + vec2(-d, d)], stroke);
                        if x_res.clicked() {
                            action = InlineAction::Dismiss;
                        }
                    });
                });
        });
        ui.add_space(6.);
        return action;
    }
    let (fill, stroke) = match state {
        InlineUpload::Failed(_) => (rgb(0x2a1b1d), Stroke::new(1_f32, rgb(0x69373c))),
        _ => (rgb(0x1c1f24), Stroke::new(1_f32, rgb(0x35414f))),
    };
    Frame::NONE.fill(fill).stroke(stroke).corner_radius(2).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width().min(560.));
        ui.horizontal(|ui| {
            if let InlineUpload::Failed(reason) = state {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if ui.button("×").on_hover_text("Dismiss").clicked() {
                        action = InlineAction::Dismiss;
                    }
                    if ui.button("Change port").clicked() {
                        action = InlineAction::PickPort;
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.add(Label::new(RichText::new(reason.as_str()).color(Color32::LIGHT_RED)).wrap());
                    });
                });
            }
        });
    });
    ui.add_space(6.);
    action
}

/// What can be known about a port without opening it.
pub(crate) struct Checked {
    review: std::result::Result<Review, String>,
    /// Where the board is connected.
    place: Option<String>,
}

pub(crate) enum InlineUpload {
    Building(After),
    Checking {
        port: Port,
        /// An assistant asked for it.
        asked: bool,
        handle: JoinHandle<Checked>,
    },
    Running {
        tty: String,
        job: Job,
    },
    /// `start` says how to start the sketch, if the board did not.
    Verified {
        tty: String,
        bytes: usize,
        start: Option<&'static str>,
    },
    Failed(String),
}

pub(crate) enum Flow {
    /// For an upload that an assistant asked for, who it is and whether the user allows the next ones too.
    Pick(Ports, Option<(Asker, bool)>),
    Confirm {
        review: Box<Review>,
        checked: bool,
        details: bool,
    },
    Finished(Outcome),
}

pub(crate) struct Job {
    board: Board,
    upload: Arc<Upload>,
    progress: Receiver<Progress>,
    stage: Progress,
    started: std::time::Instant,
    stopping: bool,
    /// The board restarts as a new USB connection.
    reconnects: bool,
    port: Port,
    handle: Option<JoinHandle<Done>>,
}

struct Done {
    outcome: Outcome,
    /// The one to keep selected.
    port: Option<Port>,
    /// Where the board is connected, for an upload that an assistant asked for.
    place: Option<String>,
}

impl Drop for Job {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.upload.cancel();
            let _ = handle.join();
        }
    }
}

impl Job {
    /// How far it is, in percent, and with what.
    fn progress(&self) -> (u8, &'static str) {
        match self.stage {
            Progress::Preparing => (5, "Preparing device and uploader…"),
            Progress::WritingAndVerifying => (10, "Writing and verifying flash…"),
            Progress::Flashing { percent } => (percent, "Flashing…"),
            Progress::Verifying { percent } => (percent, "Verifying flash…"),
            Progress::CheckingReport => (98, "Checking verification report…"),
        }
    }

    fn start(review: Review, firmware: Arc<Firmware>, asked: bool, ctx: Context) -> Result<Self> {
        let board = review.board();
        let port = review.target().0.clone();
        let reconnects = review.may_reconnect();
        let before = port.clone();
        let grant = review.decide(Decision::ConfirmBoardResetAndUpload)?;
        let upload = Arc::new(Upload::default());
        let task = upload.clone();
        let (tx, progress) = mpsc::sync_channel(32);
        let handle = thread::Builder::new().name("siflux-upload".into()).spawn(move || {
            let from = attachment(&before);
            let result = crate::setup::tools().and_then(|root| {
                let lease = firmware.begin(grant)?;
                Ok(task.run(&root, lease, |stage| {
                    let _ = tx.try_send(stage);
                    ctx.request_repaint();
                }))
            });
            let outcome = result.unwrap_or_else(|err| Outcome::NotStarted(err.to_string()));
            let verified = matches!(outcome, Outcome::ToolVerified { .. });
            let restarted = reconnects && verified;
            let port = after_upload(&before, board, restarted);
            let place = port
                .as_ref()
                .filter(|_| asked && verified)
                .and_then(|port| if restarted { settled(port, from.as_deref()?) } else { attachment(port) });
            ctx.request_repaint();
            Done { outcome, port, place }
        })?;
        Ok(Self {
            board,
            upload,
            progress,
            stage: Progress::Preparing,
            started: std::time::Instant::now(),
            stopping: false,
            reconnects,
            port,
            handle: Some(handle),
        })
    }

    /// One that ends like this, without a device.
    #[cfg(test)]
    fn pretend(board: Board, port: Port, done: Done, wait: Receiver<()>) -> Self {
        let (_, progress) = mpsc::sync_channel(1);
        Self {
            board,
            upload: Arc::new(Upload::default()),
            progress,
            stage: Progress::Flashing { percent: 45 },
            started: std::time::Instant::now(),
            stopping: false,
            reconnects: false,
            port,
            handle: Some(thread::spawn(move || {
                let _ = wait.recv_timeout(Duration::from_secs(3));
                done
            })),
        }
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

struct ConfirmTarget<'a> {
    sketch: &'a str,
    board: Board,
    port: &'a Port,
    location: &'a str,
    reconnects: bool,
    manifest: &'a serde_json::Value,
}

fn confirmation(
    ui: &mut Ui,
    width: f32,
    target: &ConfirmTarget<'_>,
    checked: &mut bool,
    details: &mut bool,
) -> Choice {
    let ConfirmTarget { sketch, board, port, location, reconnects, manifest } = *target;
    let regions = manifest["regions"].as_array().map(Vec::as_slice).unwrap_or_default();
    let esp = manifest["chip_id"].is_u64();
    let mcu = manifest["mcu"].as_str().unwrap_or_default();
    let size_summary = if esp {
        format!("{} regions · No chip erase", regions.len())
    } else {
        let end = regions.first().and_then(|r| r["bytes_half_open"][1].as_u64()).unwrap_or(0);
        format!("{end} bytes · No chip erase")
    };

    Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.set_width(width - 32.);
        ui.spacing_mut().item_spacing = vec2(8., 10.);
        let mut rows = vec![
            ("Sketch", format!("{sketch} · {size_summary}"), true),
            ("Port", format!("{} · {} (USB {location})", port_path(&port.tty), friendly_bridge(port)), false),
        ];
        rows.extend(board.summary().map(|settings| ("Settings", settings, false)));
        target_card(ui, &rows);

        let restart = if reconnects { "board, which may reconnect once on this USB port" } else { "board" };
        let replaces = format!(
            "Replaces the sketch on {} and restarts the {restart}. Close other serial tools first.",
            board.label()
        );
        for note in std::iter::once(replaces.as_str()).chain(serial_hint(board, port)) {
            ui.add(Label::new(RichText::new(note).color(MUTED).size(11.5)).wrap());
        }

        let toggle_label = format!(
            "Firmware & USB details ({mcu}, SHA-256{})",
            if esp { format!(", {} regions", regions.len()) } else { String::new() }
        );
        let toggle = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let (place, arrow) = ui.allocate_exact_size(vec2(9., 18.), Sense::click());
            crate::theme::paint_fold(ui.painter(), place.center(), *details, MUTED);
            let label = Button::new(RichText::new(toggle_label).color(MUTED).size(11.5)).frame(false);
            arrow.union(ui.add(label)).on_hover_cursor(CursorIcon::PointingHand)
        });
        if toggle.inner.clicked() {
            *details = !*details;
        }

        if *details {
            Frame::new().fill(PAPER).stroke(SEP).corner_radius(3).inner_margin(Margin::symmetric(10, 8)).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical().max_height(150.).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.;
                        ui.label(
                            RichText::new(format!(
                                "USB: {:04x}:{:04x} · {} · Serial: {}",
                                port.vendor,
                                port.product,
                                port.driver.as_deref().unwrap_or("Unknown"),
                                port.serial.as_deref().unwrap_or("Unavailable")
                            ))
                            .color(MUTED)
                            .size(11.),
                        );
                        if esp {
                            for region in regions {
                                let role = region["role"].as_str().unwrap_or("region");
                                let start = region["bytes_half_open"][0].as_u64().unwrap_or(0);
                                let end = region["bytes_half_open"][1].as_u64().unwrap_or(0);
                                let len = end.saturating_sub(start);
                                ui.label(
                                    RichText::new(format!("{role} · 0x{start:x} · {len} bytes"))
                                        .color(INK)
                                        .size(11.),
                                );
                                ui.add(
                                    Label::new(
                                        RichText::new(region["sha256"].as_str().unwrap_or_default())
                                            .monospace()
                                            .color(MUTED)
                                            .size(10.5),
                                    )
                                    .wrap(),
                                );
                            }
                        } else {
                            let region = regions.first().unwrap_or(&serde_json::Value::Null);
                            for (name, hash) in
                                [("Flash SHA-256", &region["sha256"]), ("HEX SHA-256", &manifest["hex_sha256"])]
                            {
                                // Only the programs for AVR boards come from a HEX file.
                                let Some(hash) = hash.as_str() else { continue };
                                ui.label(RichText::new(name).color(INK).size(11.));
                                ui.add(Label::new(RichText::new(hash).monospace().color(MUTED).size(10.5)).wrap());
                            }
                        }
                    });
                },
            );
        }

        ui.checkbox(checked, "Confirmed board, USB port and wiring");
    });

    modal_footer(ui, width, |ui| {
        let back = action_button(ui, "Change port", false, true).clicked();
        let (cancel, approve) = ui
            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let approve = action_button(ui, "Upload", true, *checked).clicked();
                let cancel = action_button(ui, "Cancel", false, true).clicked();
                (cancel, approve)
            })
            .inner;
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
}

/// For a board that may still wait in upload mode.
fn start_by_hand(board: Board) -> &'static str {
    match board.id {
        "nodemcu" => "Press RST on the board to start the sketch",
        "d1-mini" => "Disconnect D3 from GND and press RESET to start the sketch",
        "esp8266" => "Disconnect GPIO0 from GND and restart the module to start the sketch",
        "nano-esp32" => "Disconnect B1 from GND and press RST to start the sketch",
        _ => "Press RESET on the board to start the sketch",
    }
}

fn outcome_text(outcome: &Outcome) -> (Color32, String) {
    match outcome {
        Outcome::NotStarted(reason) => (Color32::LIGHT_RED, format!("Upload did not start. {reason}")),
        Outcome::ToolVerified { bytes, .. } => (TEAL, format!("Uploader verified {bytes} bytes of flash.")),
        Outcome::Uncertain(reason) => (
            Color32::LIGHT_RED,
            format!(
                "Flash state uncertain. {reason}\nCheck the board before deciding whether to recover it. No automatic retry."
            ),
        ),
    }
}

impl Flow {
    fn take(&mut self) -> Self {
        std::mem::replace(self, Self::Finished(Outcome::NotStarted(String::new())))
    }

    fn finish(&mut self, app: &mut App, outcome: Outcome) {
        app.notice = outcome_text(&outcome).1;
        *self = Self::Finished(outcome);
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if let Self::Pick(ports, asked) = self {
            let sketch = app.project.main();
            return match ports.show_picker(
                ui,
                "Upload sketch",
                Some(&sketch),
                HeaderIcon::Upload,
                "Continue",
                app.selected_port.as_ref(),
                identity_hint,
            ) {
                PickerResult::Keep => true,
                PickerResult::Cancel => false,
                PickerResult::Picked(port) => {
                    app.selected_port = Some(port);
                    app.on_board = true;
                    match *asked {
                        Some((asker, keep)) => {
                            if let Err(e) = app.begin_upload(ui.ctx(), asker, keep, None) {
                                match asker {
                                    Asker::Chat => app.agent.status = e.to_string(),
                                    Asker::App(_) => app.notice = e.to_string(),
                                }
                            }
                        }
                        None => app.continue_upload_with_port(ui.ctx()),
                    }
                    false
                }
            };
        }

        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        ui.set_width(MODAL_WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let (title, icon) = match self {
            Self::Confirm { .. } => (format!("Upload to {}", app.board_name()), HeaderIcon::Upload),
            Self::Finished(Outcome::Uncertain(_)) => ("Flash state uncertain".into(), HeaderIcon::Warning),
            _ => ("Upload sketch".into(), HeaderIcon::Upload),
        };
        let (_, closed) = modal_header(ui, MODAL_WIDTH, &title, Some(&app.project.main()), icon, true);

        match self {
            Self::Finished(outcome) => {
                let (color, text) = outcome_text(outcome);
                Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
                    ui.set_width(MODAL_WIDTH - 32.);
                    ui.add(Label::new(RichText::new(text).color(color).size(12.)).wrap());
                });
                let close = modal_footer(ui, MODAL_WIDTH, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        action_button(ui, "Close", true, true).clicked()
                    })
                    .inner
                });
                return !closed && !escape && !close;
            }
            Self::Confirm { review, checked, details } => {
                if app.stale() || app.monitor.source.is_none() {
                    app.notice = "Project or board changed. Start a new upload.".into();
                    return false;
                }
                let Some(firmware) = app.monitor.firmware.clone() else {
                    self.finish(app, Outcome::NotStarted("No validated application image.".into()));
                    return true;
                };
                if closed || escape {
                    return false;
                }
                let (port, location, manifest) = review.target();
                let sketch = app.project.main();
                let target = ConfirmTarget {
                    sketch: &sketch,
                    board: review.board(),
                    port,
                    location,
                    reconnects: review.may_reconnect(),
                    manifest,
                };
                match confirmation(ui, MODAL_WIDTH, &target, checked, details) {
                    Choice::Wait => return true,
                    Choice::Cancel => return false,
                    Choice::Back => *self = Self::Pick(Ports::load(ui.ctx()), None),
                    Choice::Approve => {
                        if let Self::Confirm { review, checked: true, .. } = self.take() {
                            app.start_upload_job(ui.ctx(), *review, firmware);
                            return false;
                        }
                    }
                }
            }
            Self::Pick(..) => unreachable!("handled above"),
        }
        ui.ctx().request_repaint();
        true
    }
}

#[cfg(test)]
mod tests;
