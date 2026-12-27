//! Builds and simulations for external apps. An app gets the result as the answer to its call.
use super::{Call, revision};
use crate::{
    App, Result,
    assistant::{calculate, runs},
    project::After,
};
use eframe::egui::Context;
use embedded_lab::{desktop, platform::limits_files};
use serde_json::{Value, json};
use std::{thread, time::Duration};

pub const MOST_SECONDS: u64 = 60;
/// A call that takes longer gets an answer, before the app gives up. Many do after a minute. It can ask again.
const PATIENCE: Duration = Duration::from_secs(50);
const DECLINED: &str = "The user does not trust this project, so nothing was built. If they changed their mind, \
    they can build it in SiFlux once.";
const CHANGED: &str = "The project changed since get_project. Read it again.";

/// What an app wants to run.
#[derive(Clone, PartialEq)]
struct Wish {
    connection: u64,
    client: String,
    revision: String,
    simulate: bool,
    seconds: u64,
}

/// What a run did.
struct Finished {
    data: Value,
    /// How the pins stood at the end, and the wiring that they drove.
    end: Option<(calculate::Case, Value)>,
}

impl Finished {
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
    /// The one that is on, with the call that waits for it.
    on: Option<(Wish, Option<Call>)>,
    /// Its number.
    number: u64,
    /// The result of one whose call was answered before it ended.
    done: Option<(Wish, Finished)>,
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
        self.done = self.done.take().filter(|(wish, _)| wish.connection != connection);
        if let Some((wish, call)) = &mut self.on
            && wish.connection == connection
        {
            *call = None;
        }
    }
}

impl super::Bridge {
    /// Whether the run that is on is for an app.
    pub fn runs(&self) -> bool {
        self.runs.on.is_some()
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
        let asks = self.bridge.runs.undecided.as_ref().filter(|_| !self.bridge.runs.window);
        if asks.is_some_and(|(wish, _)| wish.revision != revision(&self.project, self.board())) {
            self.lose_app_run();
        }
        for held in [&mut self.bridge.runs.on, &mut self.bridge.runs.undecided] {
            if let Some((_, call)) = held
                && let Some(late) = call.take_if(|call| call.age() >= PATIENCE)
            {
                late.ok(json!({"state":"Not done yet.",
                    "next":"Call run_project again with the same arguments to wait for the result."}));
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
            if let Some((_, result)) = self.bridge.runs.done.take_if(|(done, _)| *done == wish) {
                result.answer(call);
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
            let trusted = self.trusts();
            if !trusted && self.bridge.runs.refused.contains(&wish.connection) {
                call.fail(DECLINED);
                continue;
            }
            self.bridge.runs.undecided = Some((wish, Some(call)));
            if trusted {
                self.run_for_app(ctx);
            }
        }
    }

    /// Hands over the result of a run that has ended.
    pub(crate) fn collect_app_run(&mut self) {
        if !self.monitor.busy()
            && let Some((wish, call)) = self.bridge.runs.on.take()
        {
            self.end_app_run(wish, call);
        }
    }

    fn app_wish(&self, call: &Call) -> Result<Wish> {
        let mut fields = self.current(&call.arguments)?;
        let fields = fields.as_object_mut().ok_or("Give a revision and an action")?;
        let action = fields.remove("action");
        let simulate = match action.as_ref().and_then(Value::as_str) {
            Some("build") => false,
            Some("simulate") => true,
            _ => return Err("run_project takes the action build or simulate.".into()),
        };
        let seconds = match fields.remove("seconds") {
            None => runs::LENGTH,
            Some(seconds) => seconds
                .as_u64()
                .filter(|seconds| (1..=MOST_SECONDS).contains(seconds))
                .ok_or_else(|| format!("seconds is a whole number from 1 to {MOST_SECONDS}."))?,
        };
        if let Some(name) = fields.keys().next() {
            return Err(format!("run_project takes no {name}.").into());
        }
        let board = self.board().id;
        desktop::check_build(board)?;
        if simulate && !desktop::can_simulate(board) {
            return Err("SiFlux has no simulator for this board. Use the action build.".into());
        }
        if simulate && self.project.standalone_only() {
            return Err(crate::project::ESP_ADC_SIMULATION_LIMIT.into());
        }
        let revision = revision(&self.project, self.board());
        Ok(Wish { connection: call.connection, client: call.client.clone(), revision, simulate, seconds })
    }

    fn check_app_run(&mut self) -> Result<()> {
        self.close_app_setup();
        let asks = self.bridge.runs.undecided.is_some();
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

    /// The user trusts the project, so the app can run it from now on.
    pub fn trust_app_run(&mut self, ctx: &Context) {
        let Some((wish, _)) = &self.bridge.runs.undecided else { return };
        if wish.revision != revision(&self.project, self.board()) {
            return self.lose_app_run();
        }
        let snapshot = match runs::snapshot(&self.project, self.board(), wish.simulate) {
            Ok(snapshot) => snapshot,
            Err(e) => {
                self.notice = e.to_string();
                return self.lose_app_run();
            }
        };
        if !limits_files() || !snapshot.warnings.is_empty() {
            // There is more to read than fits into the bar.
            self.bridge.runs.window = true;
            return self.approve_build(ctx, crate::project::Snapshot { after: After::ExternalApp, ..snapshot });
        }
        if let Err(e) = self.book.trust(&self.project, self.board()) {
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
        self.keep_trust();
        let length = Duration::from_secs(wish.seconds);
        let started = runs::snapshot(&self.project, self.board(), wish.simulate)
            .and_then(|snapshot| self.monitor.start_for_assistant(snapshot, length, ctx.clone()));
        match started {
            Ok(number) => {
                let what = if wish.simulate { "simulates" } else { "builds" };
                self.notice = format!("{} {what} your project.", wish.client);
                self.bridge.runs.on = Some((wish, call));
                self.bridge.runs.number = number;
            }
            Err(e) => {
                if let Some(call) = call {
                    call.fail(e.to_string());
                }
            }
        }
    }

    fn end_app_run(&mut self, wish: Wish, call: Option<Call>) {
        let refuse = |call: Option<Call>, message: &str| {
            if let Some(call) = call {
                call.fail(message);
            }
        };
        self.notice = "Ready".into();
        if self.monitor.number() != self.bridge.runs.number {
            return refuse(call, "Another run took the place of this one. Start it again.");
        }
        if self.monitor.was_cancelled() {
            return refuse(call, "The user stopped this run. Ask them before you start another one.");
        }
        if self.stale() {
            return refuse(call, "The project changed during the run. Read it again with get_project.");
        }
        let Some(report) = self.monitor.report() else {
            return refuse(call, "The run left no result. Ask the user to look at Output in SiFlux.");
        };
        self.notice = format!("{} {} got the result.", report.short, wish.client);
        let states = report.states.clone();
        let mut cover = self.agent.hidden.cover(self.agent.keys.in_use().collect(), !self.agent.hides_secrets());
        self.project.shared_files().for_each(|(_, text)| cover.learn(text));
        let data = report.shared(&mut cover);
        let result = Finished { data, end: states.zip(self.project.graph.clone()) };
        match call {
            Some(call) => result.answer(call),
            None => self.bridge.runs.done = Some((wish, result)),
        }
    }
}
