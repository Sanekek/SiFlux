//! Uploads that assistants ask for, in the chat or in an external app. SiFlux first checks the program as far as
//! it can. Then the user allows this one, or all of them until the board disconnects. Each assistant needs
//! its own permission.
use super::{calculate, runs::Action};
use crate::{
    App, Dialog, Project, Result,
    device::{ports::Ports, ports::serial_hint, serial::Status, upload},
    run::report::{Kind, Report, Uploaded},
};
use eframe::egui::Context;
use embedded_lab::desktop::{
    Board, check_simulate,
    ports::{Port, monitor::is_supported_baud},
};
use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Tells an app about Stop.
pub(super) const STOPPED: &str = "The user stopped this run. Ask them before you start another one.";
/// How long SiFlux reads what the board prints.
const READING: Duration = Duration::from_millis(if cfg!(test) { 1100 } else { 10_000 });
/// The port has to open within this time.
const OPENING: Duration = Duration::from_secs(20);

/// Tells the assistant about uploads, where they are possible.
pub const GUIDANCE: &str = "Action upload puts the program on the real board of the user. Ask for it only when the user wants the program there. SiFlux then checks the project in the simulator and the circuit for exceeded limits, builds it, asks the user unless they allowed uploads already, uploads it and reads for 10 seconds what the board prints. last_run then has that serial output. Write the rate in Serial.begin as a number. You see nothing else of the board, so ask the user what LEDs, motors or sensors do. The real parts must be wired as in the drawing.";

/// Limits that the circuit exceeds, and whether every state was checked.
type Checked = std::result::Result<(Vec<String>, bool), String>;

/// Who asks for uploads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    Chat,
    /// An external app, by its connection. The name that it reports proves nothing.
    App(u64),
}

/// The board that the user lets an assistant upload to. Never saved.
struct Allowed {
    asker: Asker,
    port: Port,
    /// Its USB connection, which ends when the board is unplugged.
    place: String,
    board: Board,
}

enum Step {
    /// Looks for exceeded limits.
    Circuit(JoinHandle<Checked>, Instant),
    /// `keep` allows the next ones too. With `held`, only the board with this connection may get it.
    Sending {
        keep: bool,
        held: Option<String>,
    },
    Reading(Reading),
}

/// What passed the checks: it ran in the simulator, if there is one, without an error and exceeded no limit.
struct Proven {
    project: Project,
    board: Board,
    /// The check covered every state of the circuit.
    complete: bool,
}

/// A program that is on the board.
pub(crate) struct Sent {
    pub board: Board,
    pub bytes: usize,
    /// The port of the board now, or why there is none to read from.
    pub port: std::result::Result<Port, &'static str>,
    /// Where the board is connected now.
    pub place: Option<String>,
    /// How to start the program, if the board did not.
    pub start: Option<&'static str>,
    /// The user stopped the upload, but it was done already.
    pub stopped: bool,
}

struct Reading {
    done: Uploaded,
    started: Instant,
    /// Since when the port is open.
    since: Option<Instant>,
}

#[derive(Default)]
pub struct Uploads {
    allowed: Vec<Allowed>,
    step: Option<(Asker, Step)>,
    proven: Option<Proven>,
    /// The last full run for an assistant. A shorter one of the user proves less.
    pub(super) ran: Option<u64>,
    /// The board that the chat was allowed to use is gone.
    pub unplugged: bool,
    /// The run that is on belongs to an upload of the chat.
    pub(super) waits: bool,
}

impl Uploads {
    /// Whether an upload, or what belongs to it, is on.
    pub fn busy(&self) -> bool {
        self.step.is_some()
    }

    /// Whether the chat's upload step can be interrupted to steer right now.
    /// Never interrupts an active board flash (`Step::Sending`).
    pub fn can_steer_now(&self) -> bool {
        matches!(self.step, Some((Asker::Chat, Step::Circuit(_, _) | Step::Reading(_))))
    }

    /// Who asked for the one that is on.
    pub(crate) fn asker(&self) -> Option<Asker> {
        self.step.as_ref().map(|(asker, _)| *asker)
    }

    /// Whether this assistant may upload again without asking.
    pub fn allowed(&self, asker: Asker) -> bool {
        self.held(asker).is_some()
            || matches!(&self.step, Some((by, Step::Sending { keep: true, .. })) if *by == asker)
    }

    /// Whether an external app may upload without asking.
    pub fn allowed_apps(&self) -> bool {
        let app = |asker: Asker| asker != Asker::Chat;
        self.allowed.iter().any(|allowed| app(allowed.asker))
            || self.asker().is_some_and(|asker| app(asker) && self.allowed(asker))
    }

    /// The connection of the board that this assistant may upload to.
    fn held(&self, asker: Asker) -> Option<&str> {
        self.allowed.iter().find(|allowed| allowed.asker == asker).map(|allowed| allowed.place.as_str())
    }

    /// Ends the permission of one assistant, or of all. An upload that is on goes on, see [`App::end_uploads`].
    pub(crate) fn revoke(&mut self, whose: Option<Asker>) {
        let ends = |asker: Asker| whose.is_none_or(|whose| whose == asker);
        self.allowed.retain(|allowed| !ends(allowed.asker));
        if let Some((asker, Step::Sending { keep, .. })) = &mut self.step
            && ends(*asker)
        {
            *keep = false;
        }
    }

    /// An upload restarted the board as a new USB connection, so nothing that was allowed fits any more.
    pub(crate) fn board_restarted(&mut self) {
        self.allowed.clear();
    }

    /// The board left its USB port.
    pub(crate) fn board_left(&mut self) {
        self.unplugged |= self.held(Asker::Chat).is_some();
        self.allowed.clear();
    }

    #[cfg(test)]
    pub(crate) fn forget_checks(&mut self) {
        (self.proven, self.ran) = (None, None);
    }

    /// A new chat. The permission is about the board and stays, and so does what is known about the program.
    pub(super) fn reset(&mut self) {
        self.step.take_if(|(asker, _)| *asker == Asker::Chat);
        self.waits = false;
    }

    /// Whether the upload that is on is one that an assistant asked for.
    pub(crate) fn sending(&self) -> bool {
        matches!(self.step, Some((_, Step::Sending { .. })))
    }

    /// Whether the board with this connection may get the upload that is on.
    pub(crate) fn covers(&self, place: Option<&str>) -> bool {
        match &self.step {
            Some((_, Step::Sending { held: Some(held), .. })) => place == Some(held.as_str()),
            _ => true,
        }
    }
}

/// Fails if the assistant cannot upload this project.
pub fn possible(project: &Project, board: Board) -> Result<()> {
    embedded_lab::desktop::ports::upload::check_available(board)?;
    if !board.uploads() {
        return Err("SiFlux cannot upload to this board. Build the sketch and save its program.".into());
    }
    if project.standalone_only() {
        return Err(
            "SiFlux cannot check this sketch in the simulator. Upload it yourself with the Upload button.".into(),
        );
    }
    Ok(())
}

/// The rate in the first `Serial.begin` that has a number.
fn rate(project: &Project) -> Option<u32> {
    let main = project.main();
    let mut files: Vec<_> = project.firmware().collect();
    files.sort_by_key(|(name, _)| **name != main);
    files.into_iter().flat_map(|(_, text)| text.lines()).find_map(|line| {
        let code = line.split("//").next().unwrap_or_default();
        let number = code.split_once("Serial.begin(")?.1.trim_start();
        let end = number.find(|c: char| !c.is_ascii_digit()).unwrap_or(number.len());
        number[..end].parse().ok().filter(|baud| is_supported_baud(*baud))
    })
}

/// What is left to do before an upload.
pub(super) enum Need {
    Simulation,
    Build,
    CircuitCheck,
    Nothing,
}

impl App {
    fn proven(&self) -> Option<&Proven> {
        let proven = self.agent.uploads.proven.as_ref();
        proven.filter(|proven| proven.board == self.board() && proven.project.builds_like(&self.project))
    }

    /// Whether SiFlux could check every state of the circuit. If not, the user decides about each upload.
    pub(crate) fn proven_fully(&self) -> bool {
        self.proven().is_some_and(|proven| proven.complete)
    }

    fn prove(&mut self, complete: bool) {
        let (project, board) = (self.project.clone(), self.board());
        self.agent.uploads.proven = Some(Proven { project, board, complete });
    }

    /// Whether the program that was built last can go on the board.
    pub(crate) fn ready_to_upload(&self) -> bool {
        self.proven().is_some() && !self.monitor.busy() && self.monitor.firmware.is_some() && !self.stale()
    }

    /// Why the program of this run can't go on the board.
    pub(super) fn upload_refusal(&self, report: &Report) -> Option<String> {
        if !report.ok {
            return Some("The project has to build and run without an error first.".into());
        }
        let missing = report.kind == Kind::Build && self.monitor.firmware.is_none();
        missing.then(|| {
            self.monitor.result["firmware_error"].as_str().unwrap_or("The build left no program.").to_owned()
        })
    }

    pub(super) fn upload_need(&self) -> Need {
        if self.ready_to_upload() {
            return Need::Nothing;
        }
        if self.proven().is_some() {
            return Need::Build;
        }
        let run = if check_simulate(self.board().id).is_ok() { Kind::Simulation } else { Kind::Build };
        let last = self.last_run().filter(|_| self.agent.uploads.ran == Some(self.monitor.number()));
        if last.is_some_and(|report| report.ok && report.kind == run) {
            Need::CircuitCheck
        } else if run == Kind::Simulation {
            Need::Simulation
        } else {
            Need::Build
        }
    }

    /// Whether the run that this wish needs next is a simulation.
    pub(crate) fn simulates(&self, wish: Action) -> bool {
        match wish {
            Action::Build => false,
            Action::Simulate => true,
            Action::Upload => self.proven().is_none() && check_simulate(self.board().id).is_ok(),
        }
    }

    /// Does what the assistant asked for, or the next step of it. An upload that the user has to allow
    /// waits below the chat.
    pub(super) fn advance(&mut self, ctx: &Context) -> Result<()> {
        let Some((_, _, wish)) = &self.agent.build else { return Ok(()) };
        if *wish != Action::Upload {
            return self.run_for_chat(ctx);
        }
        match self.upload_need() {
            Need::Simulation | Need::Build => self.run_for_chat(ctx),
            Need::CircuitCheck => {
                self.check_circuit(ctx, Asker::Chat)?;
                self.agent.count();
                self.agent.build = None;
                Ok(())
            }
            Need::Nothing => match self.may_upload(Asker::Chat).filter(|_| self.agent.auto.on) {
                Some(place) => self.begin_upload(ctx, Asker::Chat, true, Some(place)),
                None => Ok(()),
            },
        }
    }

    /// The connection of the board that this assistant may upload the program to without asking.
    pub(super) fn may_upload(&mut self, asker: Asker) -> Option<String> {
        self.check_permission();
        self.agent.uploads.held(asker).filter(|_| self.proven_fully()).map(str::to_owned)
    }

    pub(super) fn check_circuit(&mut self, ctx: &Context, asker: Asker) -> Result<()> {
        let graph = self.project.graph.clone();
        let wake = ctx.clone();
        let job = thread::Builder::new().name("circuit-check".into()).spawn(move || {
            // A project without wiring has nothing to check.
            let limits = graph.map_or(Ok((vec![], true)), |graph| calculate::limits(&graph));
            let limits = limits.map_err(|e| e.to_string());
            wake.request_repaint();
            limits
        })?;
        self.agent.uploads.step = Some((asker, Step::Circuit(job, Instant::now())));
        Ok(())
    }

    /// The circuit has too many states to check them all.
    #[cfg(test)]
    pub(crate) fn pretend_incomplete(&mut self) {
        self.prove(false);
    }

    /// The user allows the upload that waits, and with `keep` the next ones too.
    pub(crate) fn allow_upload(&mut self, ctx: &Context, keep: bool) -> Result<()> {
        self.agent.auto.restart();
        self.agent.counted = false;
        self.begin_upload(ctx, Asker::Chat, keep, None)
    }

    /// Starts an upload that passed the checks: with a click of the user, or for the connection that they
    /// allowed before.
    pub(crate) fn begin_upload(
        &mut self,
        ctx: &Context,
        asker: Asker,
        keep: bool,
        held: Option<String>,
    ) -> Result<()> {
        if self.ai_disabled {
            return Err("AI features are disabled".into());
        }
        let current = self.finish_fields()
            && match asker {
                Asker::Chat => {
                    let (base, board, _) = self.agent.build.as_ref().ok_or("The request for an upload expired")?;
                    *base == self.project && *board == self.board()
                }
                Asker::App(connection) => self.bridge.allowed(connection) && self.app_asks_upload(connection),
            };
        if !current {
            if asker == Asker::Chat {
                self.agent.build = None;
            }
            return Err("The project changed. Ask the assistant again.".into());
        }
        possible(&self.project, self.board())?;
        let firmware = self.monitor.firmware.clone().filter(|_| self.ready_to_upload() && self.trusts());
        let firmware = firmware.ok_or("Build the project again before the upload.")?;
        let chat = asker == Asker::Chat;
        if self.upload_busy() || self.agent.uploads.busy() || chat && !self.agent.ready() {
            return Err("Wait until the current request ends.".into());
        }
        // The port of an earlier choice does not count while the toolbar shows the simulator.
        let chosen = held.is_some() || self.on_board;
        let Some(port) = self.selected_port.clone().filter(|_| chosen) else {
            self.dialog =
                Some(Dialog::Upload(Box::new(upload::Flow::Pick(Ports::load(ctx), Some((asker, keep))))));
            return Ok(());
        };
        if chat {
            self.agent.count();
            self.agent.build = None;
            self.agent.status.clear();
            self.agent.uploads.unplugged = false;
        } else {
            (self.bridge.runs.asks, self.bridge.wary) = (None, false);
        }
        // An older session must not pass for what the new program prints.
        self.monitor.disconnect_physical();
        self.monitor.physical = None;
        self.agent.uploads.revoke(Some(asker));
        self.agent.uploads.step = Some((asker, Step::Sending { keep, held }));
        self.start_device_check(ctx, port, firmware);
        Ok(())
    }

    /// Ends the permission when the user picks another board, port or way to confirm.
    pub(super) fn check_permission(&mut self) {
        let (board, port, each) = (self.board(), &self.selected_port, self.confirm_hardware);
        self.agent
            .uploads
            .allowed
            .retain(|allowed| !each && allowed.board == board && port.as_ref() == Some(&allowed.port));
    }

    /// The user takes the permission of one assistant back, or of all. That also stops an upload that needs it
    /// and is not on the way yet.
    pub(crate) fn end_uploads(&mut self, whose: Option<Asker>) {
        let held = matches!(&self.agent.uploads.step, Some((asker, Step::Sending { held: Some(_), .. }))
            if whose.is_none_or(|whose| whose == *asker));
        self.agent.uploads.revoke(whose);
        if held && !self.upload_runs() {
            self.stop_asked_upload();
        }
    }

    /// Uploads of apps need a click again.
    pub(super) fn end_app_uploads(&mut self) {
        self.agent.uploads.allowed.retain(|allowed| allowed.asker == Asker::Chat);
        if let Some(asker @ Asker::App(_)) = self.agent.uploads.asker() {
            self.agent.uploads.revoke(Some(asker));
            if self.agent.uploads.sending() && !self.upload_runs() {
                self.stop_asked_upload();
            }
        }
    }

    /// Whether an external app may upload without a click.
    pub(crate) fn apps_may_upload(&self) -> bool {
        self.agent.uploads.allowed_apps() || self.app_uploads_allowed() && !self.bridge.approved.is_empty()
    }

    /// Ends what belongs to apps that are gone or may not use the project any more.
    pub(super) fn forget_lost_apps(&mut self) {
        self.end_lost_runs();
        let lost = |asker: Asker| matches!(asker, Asker::App(connection) if !self.bridge.allowed(connection));
        self.agent.uploads.allowed.retain(|allowed| !lost(allowed.asker));
        if let Some(asker) = self.agent.uploads.asker().filter(|asker| lost(*asker)) {
            self.agent.uploads.revoke(Some(asker));
            // To stop in the middle would leave the board without a program.
            if !self.upload_runs() {
                self.stop_asked_upload();
            }
        }
    }

    /// The upload that an assistant asked for failed or never started. The user has to allow the next one again.
    pub(crate) fn asked_upload_failed(&mut self, reason: &str, unplugged: bool) {
        let Some((asker, _)) = self.agent.uploads.step.take_if(|(_, step)| matches!(step, Step::Sending { .. }))
        else {
            return;
        };
        if unplugged {
            self.selected_port = None;
        }
        if asker != Asker::Chat {
            return self.answer_app(Report::upload_failed(reason));
        }
        self.agent.uploads.unplugged = unplugged;
        self.agent.counted = false;
        if !unplugged {
            self.agent.status = reason.into();
        }
        self.agent.extra = Some((self.monitor.number(), Report::upload_failed(reason)));
        self.agent.build = Some((self.project.clone(), self.board(), Action::Upload));
        self.agent.pause_queue();
    }

    /// The program is on the board. Reads what it prints.
    pub(crate) fn asked_upload_done(&mut self, ctx: &Context, sent: Sent) {
        let Some((asker, Step::Sending { keep, .. })) = self.agent.uploads.step.take() else { return };
        let Sent { board, bytes, port, place, start, stopped } = sent;
        let known = rate(&self.project);
        let baud = known.unwrap_or(if is_supported_baud(self.monitor.baud) { self.monitor.baud } else { 9600 });
        let mut notes = vec![];
        if let Some(start) = start {
            notes.push(format!("The board may still wait in upload mode. The user has to do this: {start}."));
        }
        if known.is_none() {
            notes.push(format!("The sketch has no Serial.begin with a number, so SiFlux read at {baud} baud."));
        }
        if let Ok(port) = &port
            && let Some(hint) = serial_hint(board, port)
        {
            notes.push(hint.into());
        }
        let mut done = Uploaded { board: board.name, bytes, baud, serial: vec![], seconds: 0, error: None, notes };
        if stopped {
            done.error = Some("The user stopped it after the upload.".into());
            self.upload_stopped(asker, done);
            return;
        }
        if matches!(asker, Asker::App(connection) if !self.bridge.allowed(connection)) {
            // Nobody waits for what the board prints.
            return;
        }
        if keep && let (Ok(port), Some(place)) = (port.clone(), place) {
            self.agent.uploads.allowed.push(Allowed { asker, port, place, board });
        }
        match port {
            Ok(_) if self.confirm_hardware => {
                done.error = Some("The user confirms each connection to the port themselves.".into());
            }
            Ok(port) => self.start_quick_serial(ctx, port, baud, true),
            Err(reason) => done.error = Some(reason.into()),
        }
        let reading = Reading { done, started: Instant::now(), since: None };
        self.agent.uploads.step = Some((asker, Step::Reading(reading)));
    }

    /// Whether a serial session for an assistant is still wanted.
    pub(crate) fn reads_board(&self) -> bool {
        matches!(self.agent.uploads.step, Some((_, Step::Reading(_))))
    }

    pub(crate) fn asked_serial_failed(&mut self, reason: String) {
        if let Some((_, Step::Reading(reading))) = &mut self.agent.uploads.step {
            reading.done.error = Some(reason);
        }
    }

    /// Interrupts a chat upload's circuit check or post-upload serial read to steer immediately,
    /// keeping any serial output already printed. Never aborts an active board flash.
    pub(super) fn steer_upload_now(&mut self, ctx: &Context) {
        match self.agent.uploads.step.take() {
            Some((Asker::Chat, Step::Circuit(_, _))) => {
                self.agent.counted = false;
                self.agent.build = None;
                self.dispatch_steered(None, false, ctx);
            }
            Some((Asker::Chat, Step::Reading(reading))) => {
                let report = Report::upload(self.read_board(reading));
                self.agent.counted = false;
                self.agent.extra = Some((self.monitor.number(), report.clone()));
                self.dispatch_steered(Some(report), false, ctx);
            }
            other => self.agent.uploads.step = other,
        }
    }

    /// Ends what is on for an upload. The program may be on the board by then.
    pub(crate) fn stop_asked_upload(&mut self) {
        match self.agent.uploads.step.take() {
            // Its outcome is still to come.
            step @ Some((_, Step::Sending { .. })) if self.stop_active_upload() => self.agent.uploads.step = step,
            None => {}
            Some((asker, Step::Reading(reading))) => {
                let done = self.read_board(reading);
                self.upload_stopped(asker, done);
            }
            Some((asker, step)) => {
                if matches!(step, Step::Sending { .. }) {
                    self.upload = None;
                    if matches!(self.dialog, Some(Dialog::Upload(_))) {
                        self.dialog = None;
                    }
                }
                if asker != Asker::Chat {
                    return self.fail_app(STOPPED);
                }
                self.agent.counted = false;
                self.agent.status = "Stopped".into();
                self.agent.pause_queue();
            }
        }
    }

    /// The user stopped, but the program is on the board. The assistant hears that with the next message.
    fn upload_stopped(&mut self, asker: Asker, mut done: Uploaded) {
        if asker != Asker::Chat {
            self.bridge.wary = true;
            done.notes.push("The user pressed Stop. Ask them before you upload again.".into());
            return self.answer_app(Report::upload(done));
        }
        let report = Report::upload(done);
        self.agent.counted = false;
        self.agent.status = format!("Stopped. {}", report.short);
        self.agent.extra = Some((self.monitor.number(), report));
        self.agent.pause_queue();
    }

    /// What the board printed so far. Closes the port.
    fn read_board(&mut self, reading: Reading) -> Uploaded {
        self.serial_connect = None;
        self.monitor.disconnect_physical();
        let mut done = reading.done;
        if let Some(port) = &self.monitor.physical {
            done.serial.clone_from(&port.data.1);
        }
        done.seconds = reading.since.map(|since| since.elapsed().as_secs()).unwrap_or_default();
        done
    }

    pub(super) fn poll_uploads(&mut self, ctx: &Context) {
        self.check_permission();
        let Some((asker, step)) = self.agent.uploads.step.take() else { return };
        match step {
            Step::Circuit(job, since) => {
                if !job.is_finished() {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    self.agent.uploads.step = Some((asker, Step::Circuit(job, since)));
                    return;
                }
                let found = job.join().unwrap_or_else(|_| Err("The check stopped unexpectedly.".into()));
                self.circuit_checked(asker, found, ctx);
            }
            step @ Step::Sending { .. } => {
                if self.upload_busy() || matches!(self.dialog, Some(Dialog::Upload(_))) {
                    self.agent.uploads.step = Some((asker, step));
                } else if asker != Asker::Chat {
                    self.fail_app(
                        "The user did not confirm this upload, or the project changed. Nothing was uploaded.",
                    );
                } else {
                    // The user closed the window with the details, or changed the project.
                    self.agent.counted = false;
                    self.agent.status = "Nothing was uploaded.".into();
                    self.agent.pause_queue();
                }
            }
            Step::Reading(mut reading) => {
                let status = self.monitor.physical.as_ref().map(|port| port.status.clone());
                match status {
                    Some(Status::Connected) => {
                        reading.since.get_or_insert_with(Instant::now);
                    }
                    Some(Status::Disconnected(reason)) => reading.done.error = Some(reason),
                    Some(Status::Opening) | None => {}
                }
                if reading.since.is_none() && reading.started.elapsed() >= OPENING {
                    reading.done.error = Some("The port did not open in time.".into());
                }
                if reading.done.error.is_none() && reading.since.is_none_or(|since| since.elapsed() < READING) {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    self.agent.uploads.step = Some((asker, Step::Reading(reading)));
                    return;
                }
                let report = Report::upload(self.read_board(reading));
                match asker {
                    Asker::Chat => self.deliver(report, ctx),
                    Asker::App(_) => self.answer_app(report),
                }
            }
        }
    }

    fn circuit_checked(&mut self, asker: Asker, found: Checked, ctx: &Context) {
        let report = matches!(self.upload_need(), Need::CircuitCheck).then(|| self.monitor.report()).flatten();
        let Some(mut report) = report else {
            if asker != Asker::Chat {
                // It finds out what is in the way when it goes on.
                return;
            }
            self.agent.counted = false;
            self.agent.status = "Stopped, because the project changed.".into();
            self.agent.pause_queue();
            return;
        };
        let refused = match found {
            Ok((limits, complete)) if limits.is_empty() => {
                self.prove(complete);
                if asker != Asker::Chat {
                    // It goes on in this frame, see `poll_app_upload`.
                    return;
                }
                if self.agent.has_pending_steer() && !self.ai_disabled {
                    self.deliver(report, ctx);
                    return;
                }
                self.agent.build = Some((self.project.clone(), self.board(), Action::Upload));
                self.go_on(ctx);
                return;
            }
            Ok((limits, _)) => format!("The circuit exceeds a limit: {}", limits.join(" ")),
            Err(error) => format!("The circuit could not be checked. {error}"),
        };
        report.refuse_upload(&refused);
        match asker {
            Asker::Chat => self.deliver(report, ctx),
            Asker::App(_) => self.answer_app(report),
        }
    }

    /// What Allow and Once mean, for this assistant.
    pub(crate) fn upload_hints(&self, who: &str) -> [String; 2] {
        let name = self.board().name;
        let port = self.selected_port.as_ref().filter(|_| self.on_board);
        let place = port
            .map(|port| format!(" on {}", embedded_lab::desktop::ports::port_path(&port.tty)))
            .unwrap_or_default();
        let reads = if self.confirm_hardware {
            String::new()
        } else {
            format!(" After an upload, SiFlux reads for 10 seconds what the board prints and sends it to {who}.")
        };
        let risk = "SiFlux only knows the wiring in the drawing. If yours is different, parts can break.";
        [
            format!(
                "Lets {who} upload this project to {name}{place} without asking. This ends when you unplug it, an upload fails, you change the board or open another project.{reads}\n\n{risk}"
            ),
            format!("Replaces the program on {name}{place} this time only.{reads}\n\n{risk}"),
        ]
    }

    /// What is on for an upload: its name, how long it takes already, the board and
    /// the progress in percent.
    pub(crate) fn upload_activity(&self) -> Option<(&'static str, Duration, String, Option<u8>)> {
        let board = self.board().name;
        let (_, step) = self.agent.uploads.step.as_ref()?;
        Some(match step {
            Step::Circuit(_, since) => ("Checking the circuit", since.elapsed(), board.into(), None),
            Step::Sending { .. } => {
                let (percent, time) = self.upload_progress();
                ("Uploading", time, format!("{board} · {percent}%"), Some(percent))
            }
            Step::Reading(reading) => {
                let time = reading.since.map(|since| since.elapsed()).unwrap_or_default();
                ("Reading Serial", time, board.into(), None)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_comes_from_the_sketch() {
        let mut project = Project::new("Blink");
        let mut rate_of = |text: &str| {
            project.files.insert(project.main(), text.into());
            rate(&project)
        };
        let known = Some(115200);
        assert_eq!(rate_of("void setup() {\r\n  Serial.begin( 115200 );\r\n}"), known);
        assert_eq!(rate_of("// Serial.begin(9600);\nSerial.begin(115200, SERIAL_8N1);"), known);
        assert_eq!(rate_of("Serial1.begin(9600);\nSerial.begin(BAUD);\n"), None);
        assert_eq!(rate_of("Serial.begin(12345);\nSerial.begin("), None);
    }
}
