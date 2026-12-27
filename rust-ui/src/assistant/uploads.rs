//! Uploads that the assistant in the chat asks for. SiFlux first checks the program as far as it can. Then the
//! user allows this one, or all of them until the board disconnects. External apps never get here.
use super::{calculate, runs::Action};
use crate::{
    App, Dialog, Project, Result,
    device::{ports::Ports, ports::serial_hint, serial::Status, upload},
    run::report::{Kind, Report, Uploaded},
};
use eframe::egui::Context;
use embedded_lab::{
    desktop::{
        Board, can_simulate,
        ports::{Port, monitor::is_supported_baud},
    },
    platform::linux_only,
};
use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// How long SiFlux reads what the board prints.
const READING: Duration = Duration::from_millis(if cfg!(test) { 1100 } else { 10_000 });
/// The port has to open within this time.
const OPENING: Duration = Duration::from_secs(20);

/// Tells the assistant about uploads, where they are possible.
pub const GUIDANCE: &str = "Action upload puts the program on the real board of the user. Ask for it only when the user wants the program there. SiFlux then checks the project in the simulator and the circuit for exceeded limits, builds it, asks the user unless they allowed uploads already, uploads it and reads for 10 seconds what the board prints. last_run then has that serial output. Write the rate in Serial.begin as a number. You see nothing else of the board, so ask the user what LEDs, motors or sensors do. The real parts must be wired as in the drawing.";

/// Limits that the circuit exceeds, and whether every state was checked.
type Checked = std::result::Result<(Vec<String>, bool), String>;

/// The board that the user lets the assistant upload to. Never saved.
struct Allowed {
    port: Port,
    /// Its USB connection, which ends when the board is unplugged.
    place: String,
    board: Board,
}

enum Step {
    /// Looks for exceeded limits.
    Circuit(JoinHandle<Checked>, Instant),
    /// `keep` allows the next ones too. An upload without a click needs the connection that was allowed.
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
    allowed: Option<Allowed>,
    step: Option<Step>,
    proven: Option<Proven>,
    /// The last run that the chat started. A shorter one of the user proves less.
    pub(super) ran: Option<u64>,
    /// The allowed board is gone.
    pub unplugged: bool,
    /// The run that is on belongs to an upload.
    pub(super) waits: bool,
}

impl Uploads {
    /// Whether an upload, or what belongs to it, is on.
    pub fn busy(&self) -> bool {
        self.step.is_some()
    }

    /// Whether the assistant may upload again without asking.
    pub fn allowed(&self) -> bool {
        self.allowed.is_some() || matches!(self.step, Some(Step::Sending { keep: true, .. }))
    }

    /// Ends the permission. An upload that is on goes on, see [`App::end_uploads`].
    pub(crate) fn revoke(&mut self) {
        self.allowed = None;
        if let Some(Step::Sending { keep, .. }) = &mut self.step {
            *keep = false;
        }
    }

    /// The board left its USB port.
    pub(crate) fn board_left(&mut self) {
        self.unplugged |= self.allowed.take().is_some();
    }

    /// A new chat. The permission is about the board and stays.
    pub(super) fn reset(&mut self) {
        (self.step, self.proven, self.ran, self.waits) = (None, None, None, false);
    }

    /// Whether the upload that is on is one of the chat.
    pub(crate) fn sending(&self) -> bool {
        matches!(self.step, Some(Step::Sending { .. }))
    }

    /// Whether the board with this connection may get the upload that is on.
    pub(crate) fn covers(&self, place: Option<&str>) -> bool {
        match &self.step {
            Some(Step::Sending { held: Some(held), .. }) => place == Some(held.as_str()),
            _ => true,
        }
    }
}

/// Fails if the assistant cannot upload this project.
pub fn possible(project: &Project, board: Board) -> Result<()> {
    linux_only("Uploading")?;
    if !board.uploads() {
        return Err("SiFlux cannot upload to this board. Build the sketch and save its program.".into());
    }
    if project.standalone_only() {
        return Err("SiFlux cannot check this sketch in the simulator. Upload it yourself with Ctrl+U.".into());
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
enum Need {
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

    fn upload_need(&self) -> Need {
        if self.ready_to_upload() {
            return Need::Nothing;
        }
        if self.proven().is_some() {
            return Need::Build;
        }
        let run = if can_simulate(self.board().id) { Kind::Simulation } else { Kind::Build };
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
            Action::Upload => self.proven().is_none() && can_simulate(self.board().id),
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
            Need::CircuitCheck => self.check_circuit(ctx),
            Need::Nothing => {
                self.check_permission();
                let free = self.agent.auto.on && self.proven_fully();
                let held = self.agent.uploads.allowed.as_ref().filter(|_| free);
                match held.map(|allowed| allowed.place.clone()) {
                    Some(place) => self.begin_upload(ctx, true, Some(place)),
                    None => Ok(()),
                }
            }
        }
    }

    fn check_circuit(&mut self, ctx: &Context) -> Result<()> {
        let Some(graph) = self.project.graph.clone() else {
            self.prove(true);
            return self.advance(ctx);
        };
        let wake = ctx.clone();
        let job = thread::Builder::new().name("circuit-check".into()).spawn(move || {
            let limits = calculate::limits(&graph).map_err(|e| e.to_string());
            wake.request_repaint();
            limits
        })?;
        self.agent.count();
        self.agent.build = None;
        self.agent.uploads.step = Some(Step::Circuit(job, Instant::now()));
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
        self.begin_upload(ctx, keep, None)
    }

    /// Starts an upload that passed the checks: with a click of the user, or for the connection that they
    /// allowed before.
    pub(crate) fn begin_upload(&mut self, ctx: &Context, keep: bool, held: Option<String>) -> Result<()> {
        let (base, board, _) = self.agent.build.as_ref().ok_or("The request for an upload expired")?;
        if self.ai_disabled {
            return Err("AI features are disabled".into());
        }
        if *base != self.project || *board != self.board() || !self.finish_fields() {
            self.agent.build = None;
            return Err("The project changed. Ask the assistant again.".into());
        }
        possible(&self.project, self.board())?;
        let firmware = self.monitor.firmware.clone().filter(|_| self.ready_to_upload() && self.trusts());
        let firmware = firmware.ok_or("Build the project again before the upload.")?;
        if self.upload_busy() || !self.agent.ready() {
            return Err("Wait until the current request ends.".into());
        }
        // The port of an earlier choice does not count while the toolbar shows the simulator.
        let chosen = held.is_some() || self.on_board;
        let Some(port) = self.selected_port.clone().filter(|_| chosen) else {
            self.dialog = Some(Dialog::Upload(Box::new(upload::Flow::Pick(Ports::load(ctx), Some(keep)))));
            return Ok(());
        };
        self.agent.count();
        self.agent.build = None;
        self.agent.status.clear();
        // An older session must not pass for what the new program prints.
        self.monitor.disconnect_physical();
        self.monitor.physical = None;
        self.agent.uploads.allowed = None;
        self.agent.uploads.unplugged = false;
        self.agent.uploads.step = Some(Step::Sending { keep, held });
        self.start_device_check(ctx, port, firmware);
        Ok(())
    }

    /// Ends the permission when the user picks another board, port or way to confirm.
    pub(super) fn check_permission(&mut self) {
        let Some(allowed) = &self.agent.uploads.allowed else { return };
        if allowed.board != self.board()
            || self.selected_port.as_ref() != Some(&allowed.port)
            || self.confirm_hardware
        {
            self.agent.uploads.allowed = None;
        }
    }

    /// The user takes the permission back. That also stops an upload that needs it and is not on the way yet.
    pub(crate) fn end_uploads(&mut self) {
        let held = matches!(self.agent.uploads.step, Some(Step::Sending { held: Some(_), .. }));
        self.agent.uploads.revoke();
        if held && !self.upload_runs() {
            self.stop_chat_upload();
        }
    }

    /// The upload of the chat failed or never started. The user has to allow the next one again.
    pub(crate) fn chat_upload_failed(&mut self, reason: &str, unplugged: bool) {
        if !self.agent.uploads.sending() {
            return;
        }
        self.agent.uploads.step = None;
        self.agent.uploads.unplugged = unplugged;
        self.agent.counted = false;
        if unplugged {
            self.selected_port = None;
        } else {
            self.agent.status = reason.into();
        }
        self.agent.extra = Some((self.monitor.number(), Report::upload_failed(reason)));
        self.agent.build = Some((self.project.clone(), self.board(), Action::Upload));
    }

    /// The program is on the board. Reads what it prints.
    pub(crate) fn chat_uploaded(&mut self, ctx: &Context, sent: Sent) {
        let Some(Step::Sending { keep, .. }) = self.agent.uploads.step.take() else { return };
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
            self.chat_stopped(done);
            return;
        }
        if keep && let (Ok(port), Some(place)) = (port.clone(), place) {
            self.agent.uploads.allowed = Some(Allowed { port, place, board });
        }
        match port {
            Ok(_) if self.confirm_hardware => {
                done.error = Some("The user confirms each connection to the port themselves.".into());
            }
            Ok(port) => self.start_quick_serial(ctx, port, baud, true),
            Err(reason) => done.error = Some(reason.into()),
        }
        self.agent.uploads.step = Some(Step::Reading(Reading { done, started: Instant::now(), since: None }));
    }

    /// Whether a serial session for the chat is still wanted.
    pub(crate) fn chat_reads(&self) -> bool {
        matches!(self.agent.uploads.step, Some(Step::Reading(_)))
    }

    pub(crate) fn chat_serial_failed(&mut self, reason: String) {
        if let Some(Step::Reading(reading)) = &mut self.agent.uploads.step {
            reading.done.error = Some(reason);
        }
    }

    /// Ends what is on for an upload. The program may be on the board by then.
    pub(crate) fn stop_chat_upload(&mut self) {
        match self.agent.uploads.step.take() {
            // Its outcome is still to come.
            step @ Some(Step::Sending { .. }) if self.stop_active_upload() => self.agent.uploads.step = step,
            None => {}
            Some(step) => {
                if matches!(step, Step::Sending { .. }) {
                    self.upload = None;
                }
                if let Step::Reading(reading) = step {
                    let done = self.read_board(reading);
                    self.chat_stopped(done);
                    return;
                }
                self.agent.counted = false;
                self.agent.status = "Stopped".into();
            }
        }
    }

    /// The user stopped, but the program is on the board. The assistant hears that with the next message.
    fn chat_stopped(&mut self, done: Uploaded) {
        let report = Report::upload(done);
        self.agent.counted = false;
        self.agent.status = format!("Stopped. {}", report.short);
        self.agent.extra = Some((self.monitor.number(), report));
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
        match self.agent.uploads.step.take() {
            None => {}
            Some(Step::Circuit(job, since)) => {
                if !job.is_finished() {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    self.agent.uploads.step = Some(Step::Circuit(job, since));
                    return;
                }
                let found = job.join().unwrap_or_else(|_| Err("The check stopped unexpectedly.".into()));
                self.circuit_checked(found, ctx);
            }
            Some(step @ Step::Sending { .. }) => {
                if self.upload_busy() || matches!(self.dialog, Some(Dialog::Upload(_))) {
                    self.agent.uploads.step = Some(step);
                } else {
                    // The user closed the window with the details, or changed the project.
                    self.agent.counted = false;
                    self.agent.status = "Nothing was uploaded.".into();
                }
            }
            Some(Step::Reading(mut reading)) => {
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
                    self.agent.uploads.step = Some(Step::Reading(reading));
                    return;
                }
                let report = Report::upload(self.read_board(reading));
                self.deliver(report, ctx);
            }
        }
    }

    fn circuit_checked(&mut self, found: Checked, ctx: &Context) {
        let report = matches!(self.upload_need(), Need::CircuitCheck).then(|| self.monitor.report()).flatten();
        let Some(mut report) = report else {
            self.agent.counted = false;
            self.agent.status = "Stopped, because the project changed.".into();
            return;
        };
        let refused = match found {
            Ok((limits, complete)) if limits.is_empty() => {
                self.prove(complete);
                self.agent.build = Some((self.project.clone(), self.board(), Action::Upload));
                self.go_on(ctx);
                return;
            }
            Ok((limits, _)) => format!("The circuit exceeds a limit: {}", limits.join(" ")),
            Err(error) => format!("The circuit could not be checked. {error}"),
        };
        report.refuse_upload(&refused);
        self.deliver(report, ctx);
    }

    /// What is on for an upload, for the box in the chat: its name, how long it takes already, the board and
    /// the progress in percent.
    pub(crate) fn upload_activity(&self) -> Option<(&'static str, Duration, String, Option<u8>)> {
        let board = self.board().name;
        Some(match self.agent.uploads.step.as_ref()? {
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
        let known = if cfg!(target_os = "linux") { Some(115200) } else { None };
        assert_eq!(rate_of("void setup() {\r\n  Serial.begin( 115200 );\r\n}"), known);
        assert_eq!(rate_of("// Serial.begin(9600);\nSerial.begin(115200, SERIAL_8N1);"), known);
        assert_eq!(rate_of("Serial1.begin(9600);\nSerial.begin(BAUD);\n"), None);
        assert_eq!(rate_of("Serial.begin(12345);\nSerial.begin("), None);
    }
}
