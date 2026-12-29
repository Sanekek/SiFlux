//! Builds, simulations and uploads for external apps. An app gets the result as the answer to its call.
use super::{Call, UPLOAD, revision};
use crate::{
    App, Result,
    assistant::{
        calculate,
        hide::Cover,
        runs::{self, Action},
        uploads::{self, Asker, Need, STOPPED},
    },
    project::After,
    run::report::Report,
};
use eframe::egui::{Context, UserAttentionType, ViewportCommand};
use embedded_lab::{desktop, platform::limits_files};
use serde_json::{Value, json};
use std::{
    thread,
    time::{Duration, Instant},
};

pub const MOST_SECONDS: u64 = 60;
/// A call that takes longer gets an answer, before the app gives up. Many do after a minute. It can ask again.
const PATIENCE: Duration = Duration::from_secs(50);
const DECLINED: &str = "The user does not trust this project, so nothing was built. If they changed their mind, \
    they can build it in SiFlux once.";
/// How long a result waits for an app that did not wait for it.
const KEPT: Duration = Duration::from_secs(120);
const BUSY: &str = "SiFlux is busy with a run or an upload. Try again shortly.";
const CHANGED: &str = "The project changed since get_project. Read it again.";
const REPLACED: &str = "Another run took the place of this one. Start it again.";
const NO_RESULT: &str = "The run left no result. Ask the user to look at Output in SiFlux.";
const ENDED: &str = "The user ended the access of this app in SiFlux.";
const SKIPPED: &str = "The user did not allow this upload. Do not ask for it again unless they tell you to.";

/// What an app wants to run.
#[derive(Clone, PartialEq)]
struct Wish {
    connection: u64,
    client: String,
    revision: String,
    action: Action,
    seconds: u64,
}

/// What a run did.
struct Finished {
    data: Value,
    /// How the pins stood at the end, and the wiring that they drove.
    end: Option<(calculate::Case, Value)>,
}

impl Finished {
    fn of(report: Report, graph: Option<Value>, cover: &mut Cover) -> Self {
        let states = report.states.clone();
        Self { data: report.shared(cover), end: states.zip(graph) }
    }

    fn answer(self, call: Call) {
        let Self { mut data, end } = self;
        // Large circuits take seconds. Without a thread the call is dropped, and the connection reports that.
        let _ = thread::Builder::new().name("siflux-calculate".into()).spawn(move || {
            let circuit = end.and_then(|(states, graph)| calculate::moment(&graph, &states).ok());
            if let Some(circuit) = circuit {
                data["circuit_at_end"] = circuit;
            }
            call.ok(data);
        });
    }
}

/// The runs of external apps. There is one at a time.
#[derive(Default)]
pub struct Runs {
    asked: Vec<Call>,
    /// The user has not said yet whether they trust the project.
    undecided: Option<(Wish, Option<Call>)>,
    /// The window about trust is open for it.
    window: bool,
    /// The one that is on, with the call that waits for it. An upload includes the runs and checks before it.
    on: Option<(Wish, Option<Call>)>,
    /// Its number.
    number: u64,
    /// Since when the user is asked about its upload.
    pub(in crate::assistant) asks: Option<Instant>,
    /// The user allowed the upload, but its program has to be built again first. Whether the next ones too.
    answer: Option<bool>,
    /// The app of the last upload. It may be gone before the upload ends.
    uploader: String,
    /// The results of those whose calls were answered before they ended, and since when. One for each app.
    done: Vec<(Wish, Instant, std::result::Result<Finished, String>)>,
    /// Connections that the user did not trust the project for. They are not asked about again.
    refused: Vec<u64>,
}

impl Runs {
    pub fn asked(&mut self, call: Call) {
        self.asked.push(call);
    }

    /// The app that wants to run a project that the user does not trust yet.
    pub fn undecided(&self) -> Option<&str> {
        self.undecided.as_ref().filter(|_| !self.window).map(|(wish, _)| wish.client.as_str())
    }

    pub fn calls(self) -> impl Iterator<Item = Call> {
        let held = [self.undecided, self.on].into_iter().flatten().filter_map(|(_, call)| call);
        self.asked.into_iter().chain(held)
    }

    /// Another project is open. What an app asked about the last one is void.
    pub fn forget(&mut self) {
        for call in std::mem::take(self).calls() {
            call.fail(CHANGED);
        }
    }

    pub fn closed(&mut self, connection: u64) {
        self.refused.retain(|refused| *refused != connection);
        self.asked.retain(|call| call.connection != connection);
        self.undecided = self.undecided.take().filter(|(wish, _)| wish.connection != connection);
        self.done.retain(|(wish, ..)| wish.connection != connection);
        if let Some((wish, call)) = &mut self.on
            && wish.connection == connection
        {
            *call = None;
            if wish.action == Action::Upload {
                (self.on, self.asks, self.answer) = (None, None, None);
            }
        }
    }

    /// The next build asks again.
    pub fn forget_refusals(&mut self) {
        self.refused.clear();
    }

    fn upload(&self) -> Option<&Wish> {
        self.on.as_ref().map(|(wish, _)| wish).filter(|wish| wish.action == Action::Upload)
    }

    /// Whether an app's upload is on, or what belongs to it. While the user is asked, others can go on.
    pub fn uploading(&self) -> bool {
        self.upload().is_some() && self.asks.is_none()
    }

    /// The app that asks the user about its upload.
    pub fn upload_asks(&self) -> Option<(u64, &str)> {
        self.upload().filter(|_| self.asks.is_some()).map(|wish| (wish.connection, wish.client.as_str()))
    }

    /// The app of the last upload, as it calls itself.
    pub fn uploader(&self) -> &str {
        &self.uploader
    }

    /// Something goes on a board now, so results of older uploads say nothing about it any more.
    pub fn forget_uploads(&mut self) {
        self.done.retain(|(wish, ..)| wish.action != Action::Upload);
    }

    /// Keeps a result until the app asks again.
    fn keep(&mut self, wish: Wish, result: std::result::Result<Finished, String>) {
        self.done.retain(|(done, ..)| done.connection != wish.connection);
        self.done.push((wish, Instant::now(), result));
    }

    /// The result of this wish that waits, if it is not too old.
    fn take_done(&mut self, wish: &Wish) -> Option<std::result::Result<Finished, String>> {
        self.done.retain(|(_, since, _)| since.elapsed() < KEPT);
        let at = self.done.iter().position(|(done, ..)| done == wish)?;
        let (_, since, mut result) = self.done.swap_remove(at);
        if let Ok(finished) = &mut result
            && wish.action == Action::Upload
        {
            finished.data["finished"] =
                json!(format!("{} seconds ago. Call again to upload again.", since.elapsed().as_secs()));
        }
        Some(result)
    }
}

impl super::Bridge {
    /// Whether the run with this number is for an app.
    pub fn runs(&self, number: u64) -> bool {
        self.runs.on.is_some() && self.runs.asks.is_none() && self.runs.number == number
    }
}

impl App {
    pub(super) fn poll_app_runs(&mut self, ctx: &Context) {
        if self.bridge.runs.window && self.dialog.is_none() {
            // The user closed the window about trust.
            self.bridge.runs.window = false;
            self.decline_app_run();
        }
        self.collect_app_run();
        self.poll_app_upload(ctx);
        let asks = self.bridge.runs.undecided.as_ref().filter(|_| !self.bridge.runs.window);
        if asks.is_some_and(|(wish, _)| wish.revision != revision(&self.project, self.board())) {
            self.lose_app_run();
        }
        let state = if self.bridge.runs.asks.is_some() {
            "The user has not answered yet whether to upload."
        } else {
            "Not done yet."
        };
        for held in [&mut self.bridge.runs.on, &mut self.bridge.runs.undecided] {
            if let Some((_, call)) = held
                && let Some(late) = call.take_if(|call| call.age() >= PATIENCE)
            {
                let next = format!("Call {} again with the same arguments to wait for the result.", late.tool);
                late.ok(json!({"state":state,"next":next}));
            } else if let Some((_, Some(call))) = held {
                ctx.request_repaint_after(PATIENCE.saturating_sub(call.age()));
            }
        }
        for call in std::mem::take(&mut self.bridge.runs.asked) {
            let wish = match self.app_wish(&call) {
                Ok(wish) => wish,
                Err(e) => {
                    call.fail(e.to_string());
                    continue;
                }
            };
            if let Some(result) = self.bridge.runs.take_done(&wish) {
                match result {
                    Ok(result) => result.answer(call),
                    Err(reason) => call.fail(reason),
                }
                continue;
            }
            let runs = &mut self.bridge.runs;
            let same = [&mut runs.on, &mut runs.undecided].into_iter().flatten();
            if let Some((_, waits)) = same.into_iter().find(|(held, waits)| *held == wish && waits.is_none()) {
                *waits = Some(call);
                continue;
            }
            if let Err(e) = self.check_app_run() {
                call.fail(e.to_string());
                continue;
            }
            let trusted = self.trusted_record();
            if !trusted && self.bridge.runs.refused.contains(&wish.connection) {
                call.fail(DECLINED);
                continue;
            }
            self.bridge.runs.undecided = Some((wish, Some(call)));
            if trusted {
                self.run_for_app(ctx);
            }
        }
        self.trust_own_project(ctx);
    }

    /// Hands over the result of a run that has ended.
    pub(crate) fn collect_app_run(&mut self) {
        if !self.monitor.busy() && self.bridge.runs.on.is_some() && self.bridge.runs.upload().is_none() {
            match self.app_report() {
                Ok(report) => self.answer_app(report),
                Err(reason) => {
                    self.notice = "Ready".into();
                    self.fail_app(reason);
                }
            }
        }
    }

    /// What the run of an app did, once it has ended.
    fn app_report(&self) -> std::result::Result<Report, &'static str> {
        if self.monitor.number() != self.bridge.runs.number {
            Err(REPLACED)
        } else if self.monitor.was_cancelled() {
            Err(STOPPED)
        } else if self.stale() {
            Err(CHANGED)
        } else {
            self.monitor.report().ok_or(NO_RESULT)
        }
    }

    /// Whether this app waits for an upload of the project as it is now.
    pub(in crate::assistant) fn app_asks_upload(&self, connection: u64) -> bool {
        let wish = self.bridge.runs.upload();
        wish.is_some_and(|wish| {
            wish.connection == connection && wish.revision == revision(&self.project, self.board())
        })
    }

    /// Goes on with the upload of an app, once the step before it has ended.
    fn poll_app_upload(&mut self, ctx: &Context) {
        let Some(wish) = self.bridge.runs.upload() else { return };
        let connection = wish.connection;
        // Nothing starts behind a window, or while the user moves a part.
        let held = self.dialog.is_some() || self.canvas.holds(ctx);
        if held || self.monitor.busy() || self.upload_busy() || self.agent.uploads.busy() {
            return;
        }
        if !self.app_asks_upload(connection) {
            return self.fail_app(CHANGED);
        }
        if self.bridge.runs.asks.is_some() {
            if self.apps_upload_freely() {
                // The user turned the question off, or chose the board that was missing.
                self.bridge.runs.asks = None;
                self.advance_app_upload(ctx);
            }
            return;
        }
        let mut report = match self.app_report() {
            Ok(report) => report,
            Err(reason) => return self.fail_app(reason),
        };
        if let Some(reason) = self.upload_refusal(&report) {
            report.refuse_upload(&reason);
            return self.answer_app(report);
        }
        self.advance_app_upload(ctx);
    }

    /// Does what is next before an upload, starts it, or asks the user.
    fn advance_app_upload(&mut self, ctx: &Context) {
        let Some(wish) = self.bridge.runs.upload() else { return };
        let asker = Asker::App(wish.connection);
        let started = match self.upload_need() {
            _ if !self.trusted_record() => Err(DECLINED.into()),
            Need::Simulation => self.start_app_run(ctx, true, runs::LENGTH),
            Need::Build => self.start_app_run(ctx, false, runs::LENGTH),
            Need::CircuitCheck => {
                // The run before it can be one of the chat.
                self.bridge.runs.number = self.monitor.number();
                self.check_circuit(ctx, asker)
            }
            Need::Nothing => match (self.may_upload(asker), self.bridge.runs.answer.take()) {
                // The device check refuses another board than the one that the user chose.
                _ if self.apps_upload_freely() => self.begin_upload(ctx, asker, false, None),
                (Some(place), _) => self.begin_upload(ctx, asker, true, Some(place)),
                (None, Some(keep)) => self.begin_upload(ctx, asker, keep, None),
                (None, None) => {
                    self.bridge.runs.asks = Some(Instant::now());
                    // The user may be looking at the app.
                    let attention = ViewportCommand::RequestUserAttention(UserAttentionType::Informational);
                    ctx.send_viewport_cmd(attention);
                    ctx.request_repaint();
                    Ok(())
                }
            },
        };
        if let Err(e) = started {
            self.fail_app(&e.to_string());
        }
    }

    /// The user allows the upload that an app asks for, and with `keep` its next ones too.
    pub(crate) fn allow_app_upload(&mut self, ctx: &Context, keep: bool) {
        let Some((connection, _)) = self.bridge.runs.upload_asks() else { return };
        if !self.ready_to_upload() {
            // Another run took the place of the program.
            (self.bridge.runs.asks, self.bridge.runs.answer) = (None, Some(keep));
            return self.advance_app_upload(ctx);
        }
        if let Err(e) = self.begin_upload(ctx, Asker::App(connection), keep, None) {
            self.notice = e.to_string();
        }
    }

    pub(crate) fn skip_app_upload(&mut self) {
        self.fail_app(SKIPPED);
    }

    /// Stops the upload of an app, or the run or check before it.
    pub(crate) fn stop_app_upload(&mut self) {
        if self.agent.uploads.busy() {
            self.stop_asked_upload();
        } else if self.monitor.busy() && self.bridge.runs(self.monitor.number()) {
            self.cancel_run();
        } else {
            // The run that is on is one of the user.
            self.fail_app(STOPPED);
        }
    }

    /// Ends the runs of connected apps that may not use the project any more.
    pub(in crate::assistant) fn end_lost_runs(&mut self) {
        let bridge = &mut self.bridge;
        let lost: Vec<u64> =
            bridge.clients.iter().map(|(id, _)| *id).filter(|id| !bridge.approved.contains(id)).collect();
        for call in bridge.runs.asked.extract_if(.., |call| lost.contains(&call.connection)) {
            call.fail(ENDED);
        }
        if let Some((_, Some(call))) = bridge.runs.undecided.take_if(|(wish, _)| lost.contains(&wish.connection)) {
            call.fail(ENDED);
        }
        if bridge.runs.on.as_ref().is_some_and(|(wish, _)| lost.contains(&wish.connection)) {
            let runs = self.monitor.busy() && self.bridge.runs(self.monitor.number());
            self.fail_app(ENDED);
            if runs {
                self.monitor.cancel();
            }
        }
    }

    /// Ends what an app waits for without a result.
    pub(in crate::assistant) fn fail_app(&mut self, reason: &str) {
        (self.bridge.runs.asks, self.bridge.runs.answer) = (None, None);
        self.bridge.wary |= reason == STOPPED && self.bridge.runs.upload().is_some();
        match self.bridge.runs.on.take() {
            Some((_, Some(call))) => call.fail(reason),
            // It hears that when it asks again.
            Some((wish, None)) => self.bridge.runs.keep(wish, Err(reason.into())),
            None => {}
        }
    }

    /// Gives an app the result that it waits for.
    pub(in crate::assistant) fn answer_app(&mut self, report: Report) {
        self.bridge.runs.asks = None;
        let Some((wish, call)) = self.bridge.runs.on.take() else { return };
        self.notice = format!("{} {} got the result.", report.short, wish.client);
        let mut cover = self.agent.hidden.cover(self.agent.keys.in_use().collect(), !self.agent.hides_secrets());
        self.project.shared_files().for_each(|(_, text)| cover.learn(text));
        let result = Finished::of(report, self.project.graph.clone(), &mut cover);
        match call {
            Some(call) => result.answer(call),
            None => self.bridge.runs.keep(wish, Ok(result)),
        }
    }

    fn app_wish(&self, call: &Call) -> Result<Wish> {
        let mut fields = self.current(&call.arguments)?;
        let fields = fields.as_object_mut().ok_or("Give a revision")?;
        let upload = call.tool == UPLOAD;
        let word = if upload { None } else { fields.remove("action") };
        let action = match word.as_ref().and_then(Value::as_str) {
            _ if upload => Action::Upload,
            Some("build") => Action::Build,
            Some("simulate") => Action::Simulate,
            _ => return Err("run_project takes the action build or simulate.".into()),
        };
        let seconds = match if upload { None } else { fields.remove("seconds") } {
            None => runs::LENGTH,
            Some(seconds) => seconds
                .as_u64()
                .filter(|seconds| (1..=MOST_SECONDS).contains(seconds))
                .ok_or_else(|| format!("seconds is a whole number from 1 to {MOST_SECONDS}."))?,
        };
        if let Some(name) = fields.keys().next() {
            return Err(format!("{} takes no {name}.", call.tool).into());
        }
        let board = self.board().id;
        desktop::check_build(board)?;
        if upload {
            uploads::possible(&self.project, self.board())?;
        }
        let simulate = action == Action::Simulate;
        if simulate && !desktop::can_simulate(board) {
            return Err("SiFlux has no simulator for this board. Use the action build.".into());
        }
        if simulate {
            desktop::check_simulate(board)?;
        }
        if simulate && self.project.standalone_only() {
            return Err(crate::project::ESP_ADC_SIMULATION_LIMIT.into());
        }
        let revision = revision(&self.project, self.board());
        Ok(Wish { connection: call.connection, client: call.client.clone(), revision, action, seconds })
    }

    fn check_app_run(&mut self) -> Result<()> {
        self.close_app_setup();
        let asks = self.bridge.runs.undecided.is_some() || self.bridge.runs.on.is_some();
        if asks || self.dialog.is_some() || !self.agent.ready() || self.monitor.busy() || self.upload_busy() {
            return Err("SiFlux is busy with a dialog, a question to the user, another assistant, a run or an \
                upload. Try again shortly."
                .into());
        }
        if !self.finish_fields() {
            return Err("Finish the circuit edit in SiFlux first.".into());
        }
        if !self.tools_ready(self.board()) {
            return Err(
                "SiFlux has no compiler for this board yet. Ask the user to open Tools → Compiler setup.".into()
            );
        }
        Ok(())
    }

    /// Whether uploads of apps start without a question: the user allowed that, chose the board, and nothing
    /// speaks against it.
    fn apps_upload_freely(&self) -> bool {
        let chosen = self.on_board && self.selected_port.is_some();
        self.app_uploads_allowed() && !self.bridge.wary && chosen && self.proven_fully()
    }

    /// Whether the user turned the question before uploads of apps off. Confirming each one goes first.
    pub(crate) fn app_uploads_allowed(&self) -> bool {
        self.bridge.rules.upload && !self.confirm_hardware
    }

    /// Trusts a project that was made here for the app that waits, if the user allowed that for all apps.
    fn trust_own_project(&mut self, ctx: &Context) {
        let waits = self.bridge.runs.undecided.is_some() && self.dialog.is_none();
        if waits && self.bridge.rules.build && self.made_here() {
            self.trust_app_run(ctx);
            // Without an end here it would try again in the next frame.
            if let Some((_, Some(call))) = self.bridge.runs.undecided.take_if(|_| self.dialog.is_none()) {
                call.fail("SiFlux could not save that the user trusts this project. Ask them to look there.");
            }
        }
    }

    /// The user trusts the project, so the app can run it from now on.
    pub fn trust_app_run(&mut self, ctx: &Context) {
        let Some((wish, _)) = &self.bridge.runs.undecided else { return };
        if wish.revision != revision(&self.project, self.board()) {
            return self.lose_app_run();
        }
        let snapshot = match runs::snapshot(&self.project, self.board(), self.simulates(wish.action)) {
            Ok(snapshot) => snapshot,
            Err(e) => {
                self.notice = e.to_string();
                return self.lose_app_run();
            }
        };
        if !limits_files() || !snapshot.warnings.is_empty() {
            // There is more to read than fits into the bar.
            self.bridge.runs.window = true;
            self.dialog = Some(crate::Dialog::Build(
                crate::project::Snapshot { after: After::ExternalApp, ..snapshot },
                None,
            ));
            return;
        }
        if let Err(e) = self.book.trust(&self.project) {
            self.notice = format!("Could not save trust. {e}");
            return;
        }
        self.vouch();
        self.run_for_app(ctx);
    }

    pub fn decline_app_run(&mut self) {
        let Some((wish, call)) = self.bridge.runs.undecided.take() else { return };
        self.bridge.runs.refused.push(wish.connection);
        if let Some(call) = call {
            call.fail(DECLINED);
        }
    }

    fn lose_app_run(&mut self) {
        if let Some((_, Some(call))) = self.bridge.runs.undecided.take() {
            call.fail(CHANGED);
        }
    }

    pub(crate) fn run_for_app(&mut self, ctx: &Context) {
        self.bridge.runs.window = false;
        let Some((wish, call)) = self.bridge.runs.undecided.take() else { return };
        let (action, seconds) = (wish.action, wish.seconds);
        if action == Action::Upload {
            self.bridge.runs.uploader.clone_from(&wish.client);
        }
        self.bridge.runs.on = Some((wish, call));
        if self.monitor.busy() || self.upload_busy() || self.agent.uploads.busy() {
            return self.fail_app(BUSY);
        }
        if action == Action::Upload {
            return self.advance_app_upload(ctx);
        }
        if let Err(e) = self.start_app_run(ctx, action == Action::Simulate, seconds) {
            self.fail_app(&e.to_string());
        }
    }

    fn start_app_run(&mut self, ctx: &Context, simulate: bool, seconds: u64) -> Result<()> {
        self.keep_trust();
        let snapshot = runs::snapshot(&self.project, self.board(), simulate)?;
        let number = self.monitor.start_for_assistant(snapshot, Duration::from_secs(seconds), ctx.clone())?;
        self.bridge.runs.number = number;
        if seconds >= runs::LENGTH {
            self.agent.uploads.ran = Some(number);
        }
        if let Some((wish, _)) = &self.bridge.runs.on {
            let what = if simulate { "simulates" } else { "builds" };
            self.notice = format!("{} {what} your project.", wish.client);
        }
        Ok(())
    }
}
