//! AI assistant: providers, prompts, replies, chats and the MCP bridge.
//!
//! Submodules: `activity` (streaming/thinking state), `prompt` (context and prompt building)
//! and `flow` (`App` request, steering, polling and build-loop orchestration).
mod activity;
pub mod api;
pub mod bridge;
pub mod calculate;
pub mod chats;
pub mod clients;
mod correct;
mod flow;
pub mod hide;
pub mod images;
pub mod keys;
pub mod mcp;
#[cfg(test)]
mod placement;
mod prompt;
pub mod provider;
pub mod runs;
pub mod stream;
pub mod uploads;
pub mod usage;

pub use activity::{Activity, Thought};
use prompt::MAX_PROMPT;
pub(crate) use prompt::{context, sensitive};

use crate::{
    App, Project, Result,
    assistant::{
        calculate::Circuit,
        keys::State,
        provider::{Catalog, Choice, Model, Progress, Provider},
    },
    project::{Edit, store::chats::Build},
    run::report::Report,
};
use eframe::egui::Context;
use embedded_lab::desktop::Board;
use serde_json::{Value, json};

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

struct Job {
    activity: Arc<Mutex<Activity>>,
    base: Option<(Project, Board, bool)>,
    /// Index of the user message in `Agent::messages` that started this job, if any.
    message_index: Option<usize>,
    stop: Arc<AtomicBool>,
    /// Set when a new steering follow-up arrives while this job is running, so multi-round
    /// calculations or wiring corrections stop at the next checkpoint.
    steer: Arc<AtomicBool>,
    /// Set when the user explicitly interrupts this in-flight request to steer immediately.
    /// Cleared if the user presses manual Stop before the job unwinds.
    interrupt: Arc<AtomicBool>,
    handle: JoinHandle<std::result::Result<calculate::Turn, String>>,
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.cancel();
        if let Some(job) = self.job.take() {
            let _ = job.handle.join();
        }
    }
}

#[derive(Default)]
pub struct Agent {
    pub usage: crate::assistant::usage::Usage,
    job: Option<Job>,
    /// Replies for tests, one per line and request.
    #[cfg(test)]
    pub scripted: Option<String>,
    /// Optional thinking chunks emitted before the scripted reply in tests.
    #[cfg(test)]
    pub scripted_thinking: Option<String>,
    /// Optional gate blocking the scripted worker until released by a test.
    #[cfg(test)]
    pub scripted_wait: Option<Arc<AtomicBool>>,
    pub provider: Provider,
    pub catalog: Catalog,
    pub keys: crate::assistant::keys::Keys,
    hidden: hide::Hidden,
    /// Sends passwords and keys as they are.
    open: bool,
    /// What the last prompt hid.
    hid: Option<String>,
    /// What was hidden from these messages on, by the index of the user's message.
    pub notes: std::collections::BTreeMap<usize, Option<String>>,
    /// Command-line agents not found when the menu was last opened.
    pub missing: Vec<Provider>,
    pub model: usize,
    /// The user picked this model. Otherwise the provider's default is followed.
    picked: bool,
    /// The thinking level the user picked, kept while a model does not accept it.
    pub effort: Option<&'static str>,
    pub chat_only: bool,
    /// Never sends another request to calculate what a reply asks for.
    single: bool,
    /// Keep the collapsible Thinking section after a reply finishes.
    pub keep_thinking: bool,
    /// Builds and simulations that start without a click.
    pub auto: runs::Auto,
    pub messages: Vec<(String, String)>,
    /// Normalized image attachments per user message index.
    pub attachments: std::collections::BTreeMap<usize, Vec<images::Attachment>>,
    /// Composer pending images, lazy thumbnail cache, and full-res preview overlay.
    pub images: images::ImageStore,
    /// Reasoning/thinking text kept for completed replies, by message index.
    pub thoughts: std::collections::BTreeMap<usize, Thought>,
    /// Follow-up prompts queued while the assistant is busy.
    pub queued: Vec<String>,
    /// True after a stop or error so queued follow-ups wait for the user instead of auto-sending.
    pub queued_paused: bool,
    /// First message index of an active interrupted/steered user prompt chain, cleared on reply,
    /// manual stop, error, or reset so stopped/failed prompts are never resurrected.
    steered_from: Option<usize>,
    /// True while a cancelled build/simulation is unwinding after `Steer now`.
    pub steering_run: bool,
    /// Suggested terminal commands, by the index of the reply they belong to.
    pub commands: std::collections::BTreeMap<usize, Vec<crate::project::Suggestion>>,
    /// Replies that changed the project, by index. Older saved chats do not say what changed.
    pub edits: std::collections::BTreeMap<usize, Option<Edit>>,
    /// How the project built after these replies, by index.
    pub builds: std::collections::BTreeMap<usize, Build>,
    /// The reply that waits for a build, with the exact project and board it left behind.
    unbuilt: Option<(usize, Project, Board)>,
    /// The user's messages sent in Chat only, by index. The others and their replies can quote
    /// the project, so Chat only never sends them.
    pub chat_questions: std::collections::BTreeSet<usize>,
    /// The saved copy of this chat. A new chat has none until its first message.
    pub chat: Option<crate::project::store::chats::Entry>,
    /// Antigravity's own conversation for this chat, while SiFlux runs.
    session: Arc<Mutex<Option<crate::assistant::clients::antigravity::Session>>>,
    pub status: String,
    pub build: Option<(Project, Board, runs::Action)>,
    /// The number of the run that the assistant waits for.
    pub run: Option<u64>,
    /// What it asked for counts as a try already.
    counted: bool,
    /// What the assistant got to know last, with the number of the run before it.
    extra: Option<(u64, Report)>,
    pub uploads: uploads::Uploads,
}

/// Who a message is from that SiFlux sends by itself.
pub const SIFLUX: &str = "SiFlux";

/// Whether an assistant answers a message from this one.
pub fn asks(role: &str) -> bool {
    role == "You" || role == SIFLUX
}

impl Agent {
    pub fn activity(&self) -> Option<Activity> {
        let job = self.job.as_ref()?;
        let mut activity = job.activity.lock().ok()?.clone();
        if job.stop.load(Ordering::Relaxed) {
            activity.stage = if job.interrupt.load(Ordering::Relaxed) { "Steering" } else { "Stopping" };
            activity.updates.clear();
        }
        Some(activity)
    }
    #[cfg(test)]
    pub fn push_progress(&self, event: Progress<'_>) {
        if let Some(job) = &self.job
            && let Ok(mut activity) = job.activity.lock()
        {
            activity.record(event);
        }
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn ready(&self) -> bool {
        !self.busy() && !self.verifying() && !self.uploads.busy()
    }
    /// Counts what the assistant asked for, once.
    fn count(&mut self) {
        if !std::mem::replace(&mut self.counted, true) {
            self.auto.used += 1;
        }
    }
    /// Whether the assistant waits for a build or simulation.
    pub fn verifying(&self) -> bool {
        self.run.is_some()
    }
    fn mark_edited(&mut self, edit: Edit) {
        self.edits.extend(self.messages.len().checked_sub(1).map(|last| (last, Some(edit))));
    }
    /// What the last message changed, if it is a reply with a known change.
    pub fn latest_edit(&self) -> Option<&Edit> {
        self.edits.get(&self.messages.len().checked_sub(1)?)?.as_ref()
    }
    /// Forgets the change of the last message after it was undone.
    pub fn forget_edit(&mut self) -> bool {
        let Some(last) = self.messages.len().checked_sub(1) else { return false };
        let known = self.edits.remove(&last).is_some();
        if known {
            self.builds.remove(&last);
            self.unbuilt = None;
        }
        known
    }
    /// Uses the other mode from the next message on. The conversation stays.
    pub fn set_chat_only(&mut self, chat_only: bool) {
        if chat_only != self.chat_only {
            self.chat_only = chat_only;
            // Antigravity's own conversation can hold project files.
            self.session = Arc::default();
        }
    }
    /// Whether replies may ask for calculations, which cost more requests.
    pub fn calculates(&self) -> bool {
        !self.single
    }
    pub fn set_calculates(&mut self, calculates: bool) {
        if calculates != self.calculates() {
            self.single = !calculates;
            // Antigravity's own conversation knows the earlier instructions.
            self.session = Arc::default();
        }
    }
    /// Whether assistants and external apps get stars instead of passwords and keys.
    pub fn hides_secrets(&self) -> bool {
        !self.open
    }
    pub fn set_hides_secrets(&mut self, hides: bool) {
        if hides != self.hides_secrets() {
            self.open = !hides;
            // Antigravity's own conversation can hold what was sent before.
            self.session = Arc::default();
        }
    }
    pub fn cancel(&self) {
        if let Some(job) = &self.job {
            job.interrupt.store(false, Ordering::Relaxed);
            job.stop.store(true, Ordering::Relaxed);
        }
    }
    /// Whether an unpaused follow-up is waiting to steer the next checkpoint.
    pub fn has_pending_steer(&self) -> bool {
        !self.queued.is_empty() && !self.queued_paused
    }
    /// Keeps the active worker's checkpoint-steer flag in sync when pending follow-ups are cleared
    /// or paused.
    pub fn sync_steer(&self) {
        if let Some(job) = &self.job {
            job.steer.store(self.has_pending_steer(), Ordering::Relaxed);
        }
    }
    /// Interrupts the in-flight LLM request so a pending follow-up can steer immediately.
    pub fn interrupt_for_steer(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        job.interrupt.store(true, Ordering::Relaxed);
        job.steer.store(true, Ordering::Relaxed);
        job.stop.store(true, Ordering::Relaxed);
        self.queued_paused = false;
        true
    }
    /// Appends a follow-up prompt to steer the assistant at the next checkpoint.
    pub fn queue(&mut self, text: String) {
        if !text.trim().is_empty() {
            self.queued.push(text);
            self.queued_paused = false;
            self.sync_steer();
        }
    }
    /// Removes a pending follow-up and updates the worker's steer flag.
    pub fn remove_queued(&mut self, index: usize) -> Option<String> {
        if index >= self.queued.len() {
            return None;
        }
        let text = self.queued.remove(index);
        if self.queued.is_empty() {
            self.queued_paused = false;
        }
        self.sync_steer();
        Some(text)
    }
    /// Pauses auto-sending pending follow-ups after a stop, error, or interrupted step.
    pub fn pause_queue(&mut self) {
        if !self.queued.is_empty() {
            self.queued_paused = true;
            self.sync_steer();
        }
    }
    /// Builds the prompt task when steering interrupts an unanswered user message, keeping only
    /// the active steered prompt chain (never previously stopped or failed messages).
    fn steer_task(&self, steering: &str) -> String {
        let Some(start) = self.steered_from else {
            return steering.to_owned();
        };
        let mut original = Vec::new();
        for (index, (role, body)) in self.messages.iter().enumerate().skip(start) {
            if role != "You" {
                continue;
            }
            if self.chat_only && !self.chat_questions.contains(&index) {
                continue;
            }
            original.push(body.as_str());
        }
        if original.is_empty() {
            return steering.to_owned();
        }
        format!(
            "Original request:\n{}\n\nSteering update from the user (follow this instead where it conflicts):\n{steering}",
            original.join("\n\n")
        )
    }
    pub fn reset(&mut self) {
        self.cancel();
        self.messages.clear();
        self.attachments.clear();
        self.images.reset();
        self.thoughts.clear();
        self.queued.clear();
        self.queued_paused = false;
        self.steered_from = None;
        self.steering_run = false;
        self.commands.clear();
        self.edits.clear();
        self.builds.clear();
        self.unbuilt = None;
        self.chat_questions.clear();
        self.notes.clear();
        self.chat = None;
        self.session = Arc::default();
        self.status.clear();
        self.build = None;
        self.run = None;
        (self.counted, self.extra) = (false, None);
        self.uploads.reset();
        self.auto.restart();
    }
    /// Switching backends starts a fresh conversation with its defaults.
    /// Checks the fixed package locations. Runs only on demand, never polled.
    pub fn detect_clients(&mut self) {
        self.missing = Provider::ALL.iter().copied().filter(|p| !p.installed()).collect();
    }
    pub fn select(&mut self, provider: Provider) {
        if provider != self.provider {
            self.reset();
            self.usage.reset();
            (self.provider, self.model, self.picked, self.effort) = (provider, 0, false, None);
            self.catalog = Catalog::default();
        }
    }
    /// Models offered for the current backend: reported ones, or built-in ones until then.
    pub fn choices(&self) -> Vec<Model> {
        if !self.catalog.models.is_empty() {
            return self.catalog.models.clone();
        }
        let builtin = self.provider.builtin();
        // Wait for a remembered model only the client knows, instead of sending to another one.
        let wanted = &self.catalog.wanted;
        if !self.catalog.checked() && !wanted.is_empty() && builtin.iter().all(|m| m.id != *wanted) {
            return Vec::new();
        }
        builtin
    }
    pub fn model_name(&self) -> Option<String> {
        self.choices().into_iter().nth(self.model).map(|m| m.id)
    }
    /// The thinking level to show and send with `model`, if it has any.
    pub fn level(&self, model: &Model) -> Option<&'static str> {
        self.effort.filter(|effort| model.accepts(effort)).or_else(|| model.default_level())
    }
    /// The choice to remember, or nothing to follow the provider's default.
    /// A failed detection does not forget the wanted model.
    pub fn remembered_model(&self) -> String {
        if !self.catalog.wanted.is_empty() {
            return self.catalog.wanted.clone();
        }
        let current = self.choices().into_iter().nth(self.model);
        current.filter(|m| self.picked || !m.preferred).map(|m| m.id).unwrap_or_default()
    }
    pub fn restore_model(&mut self, name: String) {
        let builtin = self.provider.builtin().iter().position(|m| m.id == name);
        (self.model, self.picked) = (builtin.unwrap_or_default(), builtin.is_some());
        if builtin.is_none() && name.len() <= 200 {
            self.catalog.wanted = name;
        }
    }
    pub fn choose_model(&mut self, index: usize) {
        self.model = index;
        self.picked = true;
        self.catalog.wanted.clear();
    }
    pub fn key(&self) -> Option<&crate::assistant::keys::Secret> {
        self.keys.get(self.provider)
    }
    /// Starts model detection when the panel first needs a list.
    pub fn ensure_models(&mut self, ctx: &Context) {
        self.keys.ensure(self.provider, ctx);
        let key = self.keys.get(self.provider);
        self.catalog.ensure(self.provider, key, ctx);
    }
    pub fn refresh_models(&mut self, ctx: &Context) {
        let key = self.keys.get(self.provider);
        self.catalog.refresh(self.provider, key, ctx);
    }
    /// Checks again where models come and go while SiFlux runs, and after a failed check.
    /// The list already shown stays usable meanwhile.
    pub fn model_list_opened(&mut self, ctx: &Context) {
        if matches!(self.provider, Provider::Ollama | Provider::LmStudio | Provider::OpenCode)
            || self.catalog.error.is_some()
        {
            self.refresh_models(ctx);
        }
    }
    /// Guidance while a backend offers no usable model.
    pub fn setup_hint(&self) -> Option<String> {
        if self.provider.needs_key() {
            let label = self.provider.label();
            match self.keys.state(self.provider) {
                State::Missing => {
                    return Some(format!("Add your {label} API key with the API key button above."));
                }
                State::Failed(error) => {
                    return Some(format!("Your saved {label} key is not available. {error}"));
                }
                // The password store asks for its password in a window of its own.
                State::Waiting => return None,
                State::Session | State::Remembered => (),
            }
        }
        if let Some(path) = self.provider.client().filter(|_| self.missing.contains(&self.provider)) {
            let label = self.provider.label();
            let message = if cfg!(target_os = "linux") {
                format!(
                    "{label} was not found at {path}. Install it from your distribution's package, then choose it again."
                )
            } else {
                format!("{label} was not found. Install the official {label} CLI, then choose it again.")
            };
            return Some(message);
        }
        if !self.choices().is_empty() || !self.catalog.checked() {
            return None;
        }
        let action = match self.provider {
            Provider::Ollama => "Pull a model with `ollama pull <model>`, then press Detect models.",
            Provider::LmStudio => {
                "Download a model in LM Studio and start the local server, then press Detect models."
            }
            Provider::OpenCode => {
                "Connect a provider with `opencode auth login` in a terminal, then press Detect models."
            }
            _ => "Check the API key and connection, then press Detect models.",
        };
        Some(match &self.catalog.error {
            Some(error) => format!("{error} {action}"),
            None => format!("No chat models found. {action}"),
        })
    }
    /// Keeps the picked or remembered model selected when a new list arrives.
    /// Without one the provider's default is selected.
    pub fn poll_models(&mut self, ctx: &Context) {
        let current = self.model_name();
        if self.catalog.poll(self.provider, ctx).is_some() {
            let choices = self.choices();
            let find = |name: &str| choices.iter().position(|m| m.id == name);
            let wanted = find(&self.catalog.wanted);
            let kept = current.as_deref().and_then(find);
            let picked = wanted.or(kept.filter(|_| self.picked));
            let lost = picked.is_none() && (self.picked || choices.is_empty());
            self.picked = picked.is_some();
            self.model = picked
                .or_else(|| choices.iter().position(|m| m.preferred))
                .or(kept)
                .or_else(|| self.provider.default_model().and_then(find))
                .unwrap_or(0);
            if wanted.is_some() || self.catalog.error.is_none() {
                self.catalog.wanted.clear();
            } else if self.catalog.wanted.is_empty() && lost {
                // Select it again when a stopped server or the client's list is back.
                self.catalog.wanted = current.unwrap_or_default();
            }
        }
    }
    /// Whether the currently selected backend and model accept image attachments.
    pub fn current_model_supports_images(&self) -> bool {
        self.provider.supports_images() && self.choices().get(self.model).is_some_and(|m| m.vision)
    }

    /// Plain-language reason why attaching/sending images is currently unavailable, or `None` if supported.
    pub fn image_disabled_reason(&self) -> Option<String> {
        if !self.provider.supports_images() {
            return Some(format!("{} does not support image attachments yet.", self.provider.label()));
        }
        let choices = self.choices();
        let Some(model) = choices.get(self.model) else {
            return Some("Select a vision-capable model first.".into());
        };
        (!model.vision).then(|| format!("{} does not support image attachments.", model.display()))
    }

    /// Hashes currently referenced by pending composer images or the open chat.
    pub fn keep_image_hashes(&self) -> std::collections::BTreeSet<String> {
        self.images
            .pending
            .iter()
            .map(|p| p.meta.hash.clone())
            .chain(self.attachments.values().flatten().map(|a| a.hash.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests;
