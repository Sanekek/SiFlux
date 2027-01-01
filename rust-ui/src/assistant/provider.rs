//! Assistant backends behind the chat panel. Every backend receives the same
//! bounded prompt and must return one reply matching `reply.json`. The shared
//! review in `assistant.rs` validates that reply before anything is applied.
use crate::{
    Result,
    assistant::api::{self, Api},
    assistant::clients,
    assistant::clients::codex,
    assistant::keys::Secret,
};
use eframe::egui::Context;
use std::{
    iter,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub enum Progress<'a> {
    Stage(&'static str),
    Commentary(&'a str),
    Thinking(&'a str),
    Reply(&'a str),
    ResetReply,
    ResetStream,
}

pub type Report<'a> = &'a (dyn Fn(Progress<'_>) + Sync);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderGroup {
    Cli,
    Local,
    Api,
}

impl ProviderGroup {
    pub const ALL: &[Self] = &[Self::Cli, Self::Local, Self::Api];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cli => "CLI AGENTS",
            Self::Local => "LOCAL SERVERS",
            Self::Api => "CLOUD API",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Codex,
    ClaudeCode,
    Antigravity,
    OpenCode,
    Copilot,
    Ollama,
    LmStudio,
    Anthropic,
    OpenAi,
    Gemini,
    OpenRouter,
}

/// All five command-line agents are confined on Linux; macOS and Windows currently offer Codex and
/// Claude Code. Tests script their replies, so they cover the shared panel with every backend on
/// every system.
const CLIENTS: bool = cfg!(any(target_os = "linux", test));

impl Default for Provider {
    fn default() -> Self {
        Self::first(Self::Codex.offered())
    }
}

/// What a request uses. Fixed lists are indexed; detected models are named.
pub struct Choice {
    pub effort: Option<&'static str>,
    pub name: String,
    pub key: Option<Secret>,
    /// The conversation Antigravity keeps for this chat.
    pub session: Arc<Mutex<Option<clients::antigravity::Session>>>,
}

/// One entry of a model list.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    /// Name reported by the client. Otherwise it is derived from the ID.
    label: Option<String>,
    /// Thinking levels this model accepts. Without any, none is shown or sent.
    efforts: Vec<String>,
    /// The level the provider uses for this model unless told otherwise, when it says so.
    default_effort: Option<String>,
    /// The provider uses this model unless told otherwise.
    pub preferred: bool,
    /// Whether this model accepts image attachments.
    pub vision: bool,
}

/// Thinking levels SiFlux can ask for, from off/least to most.
pub const LEVELS: &[&str] = &["off", "on", "low", "medium", "high", "xhigh", "max"];
/// Named reasoning effort tiers (excluding binary `off`/`on` toggles).
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

impl<T: Into<String>> From<T> for Model {
    fn from(id: T) -> Self {
        Self {
            id: id.into(),
            label: None,
            efforts: Vec::new(),
            default_effort: None,
            preferred: false,
            vision: false,
        }
    }
}

impl Model {
    /// An entry reported by a command-line client. The ID becomes a command argument,
    /// so unusual ones are dropped rather than quoted.
    pub fn reported(id: &str, label: Option<&str>, efforts: Vec<String>) -> Option<Self> {
        let safe = (1..=128).contains(&id.len())
            && id.starts_with(|c: char| c.is_ascii_alphanumeric())
            && id.bytes().all(|c| c.is_ascii_alphanumeric() || b"/._:@+-[]".contains(&c));
        let label = label
            .map(str::trim)
            .filter(|l| !l.is_empty() && l.chars().count() <= 60 && !l.chars().any(char::is_control));
        safe.then(|| Self { label: label.map(str::to_owned), efforts, ..Self::from(id) })
    }

    /// Stands for the client's own default while the client has not named it.
    pub fn unnamed_default(id: &str) -> Self {
        Self { preferred: true, ..Self::from(id) }
    }

    pub fn with_efforts(self, efforts: &[&str]) -> Self {
        Self { efforts: efforts.iter().map(|&e| e.to_owned()).collect(), ..self }
    }

    pub fn with_default_effort(self, effort: Option<&str>) -> Self {
        Self { default_effort: effort.map(str::to_owned), ..self }
    }

    pub fn with_vision(self, vision: bool) -> Self {
        Self { vision, ..self }
    }

    pub fn display(&self) -> String {
        self.label.clone().unwrap_or_else(|| Provider::display_model(&self.id))
    }

    pub fn accepts(&self, effort: &str) -> bool {
        self.efforts.iter().any(|e| e == effort)
    }

    /// The level used until the user picks one: the provider's own, or else medium/on.
    pub fn default_level(&self) -> Option<&'static str> {
        let own = LEVELS.iter().find(|&&level| self.default_effort.as_deref() == Some(level));
        own.into_iter()
            .chain(&["medium", "on", "high", "low", "xhigh", "max", "off"])
            .copied()
            .find(|level| self.accepts(level))
    }
}

impl Provider {
    pub const ALL: &[Self] = &[
        Self::Codex,
        Self::ClaudeCode,
        Self::Antigravity,
        Self::OpenCode,
        Self::Copilot,
        Self::Ollama,
        Self::LmStudio,
        Self::Anthropic,
        Self::OpenAi,
        Self::Gemini,
        Self::OpenRouter,
    ];

    /// Stable identifier for preferences.
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeCode => "claude-code",
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Copilot => "copilot",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
            Self::OpenRouter => "openrouter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::ClaudeCode => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::OpenCode => "OpenCode",
            Self::Copilot => "GitHub Copilot",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::Gemini => "Gemini",
            Self::OpenRouter => "OpenRouter",
        }
    }

    /// Embedded 64 px brand icon. See `assets/providers`.
    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::Codex => include_bytes!("../../assets/providers/codex.png"),
            Self::ClaudeCode => include_bytes!("../../assets/providers/claude-code.png"),
            Self::Antigravity => include_bytes!("../../assets/providers/antigravity.png"),
            Self::OpenCode => include_bytes!("../../assets/providers/opencode.png"),
            Self::Copilot => include_bytes!("../../assets/providers/copilot.png"),
            Self::Ollama => include_bytes!("../../assets/providers/ollama.png"),
            Self::LmStudio => include_bytes!("../../assets/providers/lmstudio.png"),
            Self::Anthropic => include_bytes!("../../assets/providers/anthropic.png"),
            Self::OpenAi => include_bytes!("../../assets/providers/openai.png"),
            Self::Gemini => include_bytes!("../../assets/providers/gemini.png"),
            Self::OpenRouter => include_bytes!("../../assets/providers/openrouter.png"),
        }
    }

    pub fn group(self) -> ProviderGroup {
        match self {
            Self::Codex | Self::ClaudeCode | Self::Antigravity | Self::OpenCode | Self::Copilot => {
                ProviderGroup::Cli
            }
            Self::Ollama | Self::LmStudio => ProviderGroup::Local,
            Self::Anthropic | Self::OpenAi | Self::Gemini | Self::OpenRouter => ProviderGroup::Api,
        }
    }

    /// Human-readable full model name for UI display without repeating the
    /// provider name (`Codex default` → `Default`, `gpt-6.3-astra` → `Astra 6.3`,
    /// `opus` → `Opus 5.6`, `anthropic/claude-sonnet-4.5` → `claude-sonnet-4.5`).
    pub fn display_model(raw: &str) -> String {
        let bare = raw.rsplit_once('/').map_or(raw, |(_, tail)| tail);
        let mapped = match bare {
            codex::DEFAULT
            | clients::claude::DEFAULT
            | clients::antigravity::DEFAULT
            | clients::copilot::DEFAULT => Some("Default"),
            "gpt-6.3-astra" => Some("Astra 6.3"),
            "gpt-6.2-sol" => Some("Sol 6.2"),
            "gpt-6.1-terra" => Some("Terra 6.1"),
            // Aliases as of Claude Code 2.1.354. The installed client reports its own.
            "opus" => Some("Opus 5.6"),
            "sonnet" => Some("Sonnet 5.6"),
            "haiku" => Some("Haiku 5.5"),
            "fable" => Some("Fable 5.2"),
            _ => None,
        };
        mapped
            .map(str::to_owned)
            .or_else(|| Self::claude_name(bare))
            .or_else(|| Self::gemini_name(bare))
            .unwrap_or_else(|| bare.to_owned())
    }

    /// `claude-opus-5-6` → `Opus 5.6`, for current and future versions, with or without a date.
    pub fn claude_name(id: &str) -> Option<String> {
        let mut parts = id.strip_prefix("claude-")?.split('-');
        let family = parts.next().filter(|f| f.len() > 1 && f.bytes().all(|c| c.is_ascii_lowercase()))?;
        let mut version: Vec<_> = parts.collect();
        if version.len() > 1 && version.last().is_some_and(|v| v.len() == 8) {
            version.pop();
        }
        let number = |v: &&str| (1..=2).contains(&v.len()) && v.bytes().all(|c| c.is_ascii_digit());
        ((1..=2).contains(&version.len()) && version.iter().all(number))
            .then(|| format!("{}{} {}", family[..1].to_ascii_uppercase(), &family[1..], version.join(".")))
    }

    /// `gemini-4-carbon` → `Carbon 4`, `gemini-3.5-flash-lite` → `Flash Lite 3.5`, `gemini-helium` → `Helium`.
    fn gemini_name(id: &str) -> Option<String> {
        let mut words = id.strip_prefix("gemini-")?.split('-').peekable();
        let version = words.next_if(|v| {
            v.starts_with(|c: char| c.is_ascii_digit()) && v.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        });
        let mut name = String::new();
        for word in words {
            if word.is_empty() || !word.bytes().all(|c| c.is_ascii_lowercase()) {
                return None;
            }
            name += &format!("{}{} ", word[..1].to_ascii_uppercase(), &word[1..]);
        }
        (!name.is_empty()).then(|| format!("{name}{}", version.unwrap_or_default()).trim_end().to_owned())
    }

    /// Thinking levels Google documents per model. Its model list does not report them,
    /// and an unsupported level is an error.
    fn gemini_efforts(id: &str) -> &'static [&'static str] {
        match id {
            "gemini-helium" | "gemini-4-neon" | "gemini-4-hydrogen" => &["low", "medium", "high", "xhigh"],
            _ if id.starts_with("gemini-2") => &[],
            _ => &["low", "medium", "high"],
        }
    }

    /// Human-readable label for a reasoning effort level.
    pub fn display_effort(raw: &'static str) -> &'static str {
        match raw {
            "off" => "Off",
            "on" => "On",
            "low" => "Low",
            "medium" => "Medium",
            "high" => "High",
            "xhigh" => "Extra",
            "max" => "Max",
            _ => raw,
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.offered() && p.id() == id)
    }

    pub fn api(self) -> Option<Api> {
        match self {
            Self::Codex | Self::ClaudeCode | Self::Antigravity | Self::OpenCode | Self::Copilot => None,
            Self::Ollama => Some(Api::Ollama),
            Self::LmStudio => Some(Api::LmStudio),
            Self::Anthropic => Some(Api::Anthropic),
            Self::OpenAi => Some(Api::OpenAi),
            Self::Gemini => Some(Api::Gemini),
            Self::OpenRouter => Some(Api::OpenRouter),
        }
    }

    /// Whether this backend supports multimodal image attachments in Phase 1.
    pub fn supports_images(self) -> bool {
        self.api().is_some()
    }

    /// The fixed package binary of a command-line agent.
    pub fn client(self) -> Option<&'static str> {
        match self {
            Self::Codex => Some(codex::LOCATION),
            Self::ClaudeCode => Some(clients::claude::LOCATION),
            Self::Antigravity => Some(clients::antigravity::LOCATION),
            Self::OpenCode => Some(clients::opencode::LOCATION),
            Self::Copilot => Some(clients::copilot::LOCATION),
            _ => None,
        }
    }

    fn first(clients: bool) -> Self {
        if clients { Self::Codex } else { Self::Anthropic }
    }

    pub fn offered(self) -> bool {
        if cfg!(any(target_os = "macos", windows)) && matches!(self, Self::Codex | Self::ClaudeCode) {
            return true;
        }
        self.offered_with(CLIENTS)
    }

    fn offered_with(self, clients: bool) -> bool {
        clients || self.client().is_none()
    }

    /// Command-line agents count as installed only as root-owned packages.
    /// HTTP backends are always offered.
    pub fn installed(self) -> bool {
        match self {
            Self::Codex => codex::installed(),
            Self::ClaudeCode => clients::claude::installed(),
            Self::Antigravity => clients::antigravity::installed(),
            Self::OpenCode => clients::opencode::installed(),
            Self::Copilot => clients::copilot::installed(),
            _ => true,
        }
    }

    /// Direct API access with a key the user enters in SiFlux.
    pub fn needs_key(self) -> bool {
        self.api().is_some_and(Api::remote)
    }

    /// The web page where the user creates a key.
    pub fn key_page(self) -> &'static str {
        match self {
            Self::Anthropic => "https://platform.claude.com/settings/keys",
            Self::OpenAi => "https://platform.openai.com/api-keys",
            Self::Gemini => "https://aistudio.google.com/apikey",
            Self::OpenRouter => "https://openrouter.ai/settings/keys",
            _ => "",
        }
    }

    /// Selected when nothing is remembered and the list offers it.
    pub fn default_model(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("claude-opus-5-6"),
            Self::OpenAi => Some("gpt-6.3-astra"),
            // Has a free tier, unlike Carbon and Neon.
            Self::Gemini => Some("gemini-helium"),
            _ => None,
        }
    }

    /// Where project data goes, for the scope tooltip.
    pub fn destination(self) -> String {
        match self.api().map(Api::host) {
            None if self == Self::ClaudeCode => {
                "the installed Claude Code CLI and the account you signed in with there. Anthropic's policies apply.".into()
            }
            None if self == Self::Antigravity => "the installed Antigravity CLI, which edits a private copy \
                of the shared files, and the Google account you signed in with there. Google's policies apply."
                .into(),
            None if self == Self::OpenCode => "the installed OpenCode CLI, which may read a private copy of \
                the shared files, and the provider behind the chosen model. SiFlux deletes the temporary \
                session afterwards unless it is stopped or times out; free models may use it to improve \
                the model."
                .into(),
            None if self == Self::Copilot => "the installed GitHub Copilot CLI and the GitHub account you signed \
                in with there. GitHub's policies apply."
                .into(),
            None => "the official Codex CLI and your default Codex account".into(),
            Some(crate::http::Host::Loopback(port)) => format!(
                "the {} server at 127.0.0.1:{port}. Its own settings decide where the model runs.",
                self.label()
            ),
            Some(crate::http::Host::Https(host, _)) if self == Self::Gemini => format!(
                "{host} over TLS with your API key. Google's data and retention policies apply. Without billing \
                (free tier), Google may use your data to improve its products and people may review it."
            ),
            Some(crate::http::Host::Https(host, _)) => {
                format!("{host} over TLS with your API key. {}'s data and retention policies apply.", self.label())
            }
        }
    }

    /// Choices until a command-line client has reported its own, or when it cannot.
    /// The first one always leaves the model to the client.
    pub fn builtin(self) -> Vec<Model> {
        match self {
            Self::Codex => {
                let models = codex::MODELS.iter().map(|&id| Model::from(id).with_efforts(&EFFORTS[..4]));
                iter::once(Model::unnamed_default(codex::DEFAULT)).chain(models).collect()
            }
            Self::Antigravity => vec![Model::unnamed_default(clients::antigravity::DEFAULT)],
            Self::Copilot => vec![Model::unnamed_default(clients::copilot::DEFAULT)],
            Self::ClaudeCode => {
                let models = clients::claude::MODELS.iter().map(|&id| Model::from(id).with_efforts(EFFORTS));
                iter::once(Model::unnamed_default(clients::claude::DEFAULT)).chain(models).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Blocking. Run on a worker thread and honour `stop`. With `calculate` the reply may ask for a
    /// calculation instead of answering.
    pub fn request(
        self,
        prompt: &str,
        images: &[crate::assistant::images::ImagePart],
        choice: &Choice,
        calculate: bool,
        stop: &AtomicBool,
        report: Report<'_>,
    ) -> Result<String> {
        let effort = choice.effort;
        let Some(api) = self.api() else {
            let model =
                Some(choice.name.as_str()).filter(|name| self.builtin().first().is_none_or(|m| m.id != *name));
            return match self {
                Self::ClaudeCode => clients::claude::request(prompt, model, effort, calculate, stop, report),
                Self::Antigravity => {
                    clients::antigravity::request(prompt, model, effort, &choice.session, stop, report)
                }
                Self::OpenCode => {
                    clients::opencode::request(prompt, &choice.name, effort, calculate, stop, report)
                }
                Self::Copilot => clients::copilot::request(prompt, model, effort, calculate, stop, report),
                _ => codex::request(prompt, model, effort, calculate, stop, report),
            };
        };
        let request = api::Request {
            api,
            host: api.host(),
            key: choice.key.as_ref().map(Secret::expose),
            model: &choice.name,
            effort,
            prompt,
            images,
            calculate,
        };
        api::chat(&request, stop, report)
    }

    fn detect(self, key: Option<&Secret>, stop: &AtomicBool) -> Result<Vec<Model>> {
        match self.api() {
            Some(api) => {
                let mut models = api::models(api, api.host(), key.map(Secret::expose), stop)?;
                if self == Self::Gemini {
                    models = models
                        .into_iter()
                        .map(|m| {
                            let efforts = Self::gemini_efforts(&m.id);
                            m.with_efforts(efforts)
                        })
                        .collect();
                }
                Ok(models)
            }
            None if self == Self::ClaudeCode => clients::claude::models(stop),
            None if self == Self::Antigravity => clients::antigravity::models(stop),
            None if self == Self::OpenCode => clients::opencode::models(stop),
            None if self == Self::Copilot => clients::copilot::models(stop),
            None => codex::models(stop),
        }
    }
}

type Detection = (Provider, Arc<AtomicBool>, JoinHandle<std::result::Result<Vec<Model>, String>>);

/// Models reported by a client, server or service. Detection runs only on selection,
/// when the panel first needs a list, or when the user opens or retries it.
#[derive(Default)]
pub struct Catalog {
    pub models: Vec<Model>,
    pub error: Option<String>,
    checked: bool,
    job: Option<Detection>,
    /// Remembered choice to select once the list arrives.
    pub wanted: String,
    #[cfg(test)]
    pub scripted: Option<std::result::Result<Vec<Model>, String>>,
}

impl Drop for Catalog {
    fn drop(&mut self) {
        if let Some((_, stop, job)) = self.job.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = job.join();
        }
    }
}

impl Catalog {
    pub fn loading(&self) -> bool {
        self.job.is_some()
    }

    /// A detection for the current backend has finished at least once.
    pub fn checked(&self) -> bool {
        self.checked
    }

    /// Starts detection unless one is running or already finished.
    /// Services that need a key wait until one is entered.
    pub fn ensure(&mut self, provider: Provider, key: Option<&Secret>, ctx: &Context) {
        if !self.checked && self.job.is_none() && (key.is_some() || !provider.needs_key()) {
            self.refresh(provider, key, ctx);
        }
    }

    /// Forgets the list, for example after the key changed.
    pub fn reset(&mut self) {
        // A detection for the old key finishes on its own and is discarded.
        if let Some((_, stop, _)) = self.job.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.models.clear();
        self.error = None;
        self.checked = false;
    }

    pub fn refresh(&mut self, provider: Provider, key: Option<&Secret>, ctx: &Context) {
        if self.job.is_some() || (provider.needs_key() && key.is_none()) {
            return;
        }
        let key = key.cloned();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let ctx = ctx.clone();
        #[cfg(test)]
        let scripted = self.scripted.take();
        let job = thread::Builder::new().name("siflux-models".into()).spawn(move || {
            let detect = || provider.detect(key.as_ref(), &flag).map_err(|e| e.to_string());
            #[cfg(test)]
            let result = {
                let _ = detect;
                scripted.unwrap_or_else(|| Err("No scripted models".into()))
            };
            #[cfg(not(test))]
            let result = detect();
            ctx.request_repaint();
            result
        });
        match job {
            Ok(job) => self.job = Some((provider, stop, job)),
            Err(e) => {
                self.checked = true;
                self.error = Some(e.to_string());
            }
        }
    }

    /// Collects a finished detection. Returns the new list for `provider` if it changed.
    pub fn poll(&mut self, provider: Provider, ctx: &Context) -> Option<&[Model]> {
        let (owner, _, job) = self.job.as_ref()?;
        if !job.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(150));
            return None;
        }
        let owner = *owner;
        let (_, _, job) = self.job.take()?;
        let result = job.join().unwrap_or_else(|_| Err("Model detection failed".into()));
        if owner != provider {
            return None;
        }
        self.checked = true;
        match result {
            Ok(models) => {
                self.error = None;
                self.models = models;
            }
            Err(error) => {
                self.error = Some(error);
                self.models.clear();
            }
        }
        Some(&self.models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_round_trip_and_defaults_come_first() {
        for provider in Provider::ALL {
            assert_eq!(Provider::from_id(provider.id()), Some(*provider));
        }
        assert_eq!(Provider::from_id("unknown"), None);
        assert_eq!(Provider::default(), Provider::Codex);
        assert!(Provider::default().offered());
        // Without a confinement only backends reached over HTTP are left.
        assert!(Provider::first(false).offered_with(false));
        assert!(Provider::ALL.iter().all(|p| p.offered_with(false) == p.client().is_none()));
        assert!(Provider::Ollama.destination().contains("127.0.0.1:11434"));
        assert!(Provider::LmStudio.destination().contains("127.0.0.1:1234"));
        assert!(Provider::Anthropic.destination().starts_with("api.anthropic.com over TLS"));
        let keyed = Provider::ALL.iter().filter(|p| p.needs_key()).map(|p| p.id()).collect::<Vec<_>>();
        assert_eq!(keyed, ["anthropic", "openai", "gemini", "openrouter"]);
        let clients = Provider::ALL.iter().filter(|p| p.client().is_some()).map(|p| p.id()).collect::<Vec<_>>();
        assert_eq!(clients, ["codex", "claude-code", "antigravity", "opencode", "copilot"]);
        assert!(Provider::ALL.iter().filter(|p| p.client().is_none()).all(|p| p.installed()));
        assert_eq!(Provider::Codex.group(), ProviderGroup::Cli);
        assert_eq!(Provider::Ollama.group(), ProviderGroup::Local);
        assert_eq!(Provider::OpenRouter.group(), ProviderGroup::Api);
        assert_eq!(Provider::display_model("Codex default"), "Default");
        assert_eq!(Provider::display_model("Claude Code default"), "Default");
        assert_eq!(Provider::display_model("GitHub Copilot default"), "Default");
        assert_eq!(Provider::display_model("gpt-6.3-astra"), "Astra 6.3");
        assert_eq!(Provider::display_model("openai/gpt-6.3-astra"), "Astra 6.3");
        assert_eq!(Provider::display_model("opus"), "Opus 5.6");
        assert_eq!(Provider::display_model("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(Provider::display_model("sonnet"), "Sonnet 5.6");
        assert_eq!(Provider::display_model("claude-sonnet-5-5"), "Sonnet 5.5");
        assert_eq!(Provider::display_model("haiku"), "Haiku 5.5");
        assert_eq!(Provider::display_model("claude-fable-6"), "Fable 6");
        assert_eq!(Provider::display_model("claude-haiku-4-5-20251001"), "Haiku 4.5");
        for other in ["claude-3-5-sonnet", "claude-opus", "claude-opus-5-fast", "claude-opus-5-6-1"] {
            assert_eq!(Provider::display_model(other), other);
        }
        assert_eq!(Provider::display_model("fable"), "Fable 5.2");
        assert_eq!(Provider::display_model("anthropic/claude-sonnet-4.5"), "claude-sonnet-4.5");
        assert_eq!(Provider::display_model("qwen2.5-coder:14b"), "qwen2.5-coder:14b");
        for (id, name) in [
            ("gemini-4-carbon", "Carbon 4"),
            ("google/gemini-3.8-flash", "Flash 3.8"),
            ("gemini-3.5-flash-lite", "Flash Lite 3.5"),
            ("gemini-helium", "Helium"),
            ("gemini-flash-latest", "Flash Latest"),
            ("gemini-2.0-flash-001", "gemini-2.0-flash-001"),
            ("gemini-4", "gemini-4"),
        ] {
            assert_eq!(Provider::display_model(id), name);
        }
        let levels = |id: &str| Provider::gemini_efforts(id).len();
        assert_eq!(
            [levels("gemini-helium"), levels("gemini-4-carbon"), levels("gemini-2.5-flash-lite")],
            [4, 3, 0]
        );
        assert!(Provider::Gemini.destination().contains("free tier"));
        assert_eq!(Provider::display_effort("xhigh"), "Extra");
        assert_eq!(Provider::display_effort("high"), "High");
    }

    #[test]
    fn default_level_is_the_providers_own_or_else_medium() {
        let level = |efforts: &[&str], own| {
            Model::from("m").with_efforts(efforts).with_default_effort(own).default_level()
        };
        assert_eq!(level(LEVELS, None), Some("medium"));
        assert_eq!(level(LEVELS, Some("max")), Some("max"));
        assert_eq!(level(&["low", "medium"], Some("max")), Some("medium"), "never a level the model rejects");
        assert_eq!(level(LEVELS, Some("ultra")), Some("medium"));
        assert_eq!(level(&["low", "high"], None), Some("high"));
        assert_eq!(level(&["low", "max"], None), Some("low"));
        assert_eq!(level(&[], Some("high")), None);
    }

    #[test]
    fn keyed_services_wait_for_a_key_and_reset_discards_old_lists() {
        let ctx = Context::default();
        let mut catalog = Catalog::default();
        catalog.scripted = Some(Ok(vec!["claude-opus-5-5".into()]));
        catalog.ensure(Provider::Anthropic, None, &ctx);
        catalog.refresh(Provider::Anthropic, None, &ctx);
        assert!(!catalog.loading() && !catalog.checked());
        let key = Secret::new("sk-ant-test-key").unwrap();
        catalog.ensure(Provider::Anthropic, Some(&key), &ctx);
        while catalog.poll(Provider::Anthropic, &ctx).is_none() {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(catalog.models, ["claude-opus-5-5".into()]);
        catalog.reset();
        assert!(catalog.models.is_empty() && !catalog.checked() && !catalog.loading());
    }

    #[test]
    fn detection_runs_once_until_refreshed_and_ignores_stale_providers() {
        let ctx = Context::default();
        let mut catalog = Catalog::default();
        catalog.scripted = Some(Ok(vec!["a".into()]));
        catalog.ensure(Provider::Ollama, None, &ctx);
        while catalog.poll(Provider::Ollama, &ctx).is_none() {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(catalog.models, ["a".into()]);
        catalog.ensure(Provider::Ollama, None, &ctx);
        assert!(!catalog.loading());
        catalog.scripted = Some(Err("down".into()));
        catalog.refresh(Provider::Ollama, None, &ctx);
        while catalog.loading() {
            assert!(catalog.poll(Provider::LmStudio, &ctx).is_none());
        }
        assert_eq!(catalog.models, ["a".into()]);
        catalog.refresh(Provider::Ollama, None, &ctx);
        while catalog.poll(Provider::Ollama, &ctx).is_none() {}
        assert!(catalog.models.is_empty() && catalog.error.is_some());
    }
}
