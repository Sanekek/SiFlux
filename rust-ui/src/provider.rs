//! Assistant backends behind the chat panel. Every backend receives the same
//! bounded prompt and must return one reply matching `reply.json`. The shared
//! review in `agent.rs` validates that reply before anything is applied.
use crate::{
    Result, cli, codex,
    keys::Secret,
    llm::{self, Api},
};
use eframe::egui::Context;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub enum Progress<'a> {
    Stage(&'static str),
    Commentary(&'a str),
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provider {
    #[default]
    Codex,
    ClaudeCode,
    OpenCode,
    Ollama,
    LmStudio,
    Anthropic,
    OpenAi,
    OpenRouter,
}

/// What a request uses. Fixed lists are indexed; detected models are named.
pub struct Choice {
    pub model: usize,
    pub effort: usize,
    pub name: String,
    pub key: Option<Secret>,
}

impl Provider {
    pub const ALL: &[Self] = &[
        Self::Codex,
        Self::ClaudeCode,
        Self::OpenCode,
        Self::Ollama,
        Self::LmStudio,
        Self::Anthropic,
        Self::OpenAi,
        Self::OpenRouter,
    ];

    /// Stable identifier for preferences.
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeCode => "claude-code",
            Self::OpenCode => "opencode",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::ClaudeCode => "Claude Code",
            Self::OpenCode => "OpenCode",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::OpenRouter => "OpenRouter",
        }
    }

    /// Embedded 64 px brand icon. See `assets/providers`.
    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::Codex => include_bytes!("../assets/providers/codex.png"),
            Self::ClaudeCode => include_bytes!("../assets/providers/claude-code.png"),
            Self::OpenCode => include_bytes!("../assets/providers/opencode.png"),
            Self::Ollama => include_bytes!("../assets/providers/ollama.png"),
            Self::LmStudio => include_bytes!("../assets/providers/lmstudio.png"),
            Self::Anthropic => include_bytes!("../assets/providers/anthropic.png"),
            Self::OpenAi => include_bytes!("../assets/providers/openai.png"),
            Self::OpenRouter => include_bytes!("../assets/providers/openrouter.png"),
        }
    }

    pub fn group(self) -> ProviderGroup {
        match self {
            Self::Codex | Self::ClaudeCode | Self::OpenCode => ProviderGroup::Cli,
            Self::Ollama | Self::LmStudio => ProviderGroup::Local,
            Self::Anthropic | Self::OpenAi | Self::OpenRouter => ProviderGroup::Api,
        }
    }

    /// Human-readable full model name for UI display without repeating the
    /// provider name (`Codex default` → `Default`, `gpt-6.3-astra` → `Astra 6.3`,
    /// `opus` → `Opus 5.5`, `anthropic/claude-sonnet-4.5` → `claude-sonnet-4.5`).
    pub fn display_model(raw: &str) -> String {
        let bare = raw.rsplit_once('/').map_or(raw, |(_, tail)| tail);
        let mapped = match bare {
            "Codex default" | "Claude Code default" => Some("Default"),
            "gpt-6.3-astra" => Some("Astra 6.3"),
            "gpt-6.2-sol" => Some("Sol 6.2"),
            "gpt-6.1-terra" => Some("Terra 6.1"),
            "opus" | "claude-opus-5-5" => Some("Opus 5.5"),
            "claude-opus-5" => Some("Opus 5"),
            "sonnet" | "claude-sonnet-5-5" => Some("Sonnet 5.5"),
            "haiku" | "claude-haiku-5-5" => Some("Haiku 5.5"),
            "fable" | "claude-fable-5-2" => Some("Fable 5.2"),
            "claude-fable-5-1" => Some("Fable 5.1"),
            _ => None,
        };
        mapped.unwrap_or(bare).to_owned()
    }

    /// Human-readable label for a reasoning effort level.
    pub fn display_effort(raw: &str) -> &'static str {
        match raw {
            "Default" => "Default",
            "low" => "Low",
            "medium" => "Medium",
            "high" => "High",
            "xhigh" => "Extra",
            "max" => "Max",
            _ => "Default",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.id() == id)
    }

    fn api(self) -> Option<Api> {
        match self {
            Self::Codex | Self::ClaudeCode | Self::OpenCode => None,
            Self::Ollama => Some(Api::Ollama),
            Self::LmStudio => Some(Api::LmStudio),
            Self::Anthropic => Some(Api::Anthropic),
            Self::OpenAi => Some(Api::OpenAi),
            Self::OpenRouter => Some(Api::OpenRouter),
        }
    }

    /// The fixed package binary of a command-line agent.
    pub fn client(self) -> Option<&'static str> {
        match self {
            Self::Codex => Some(codex::LOCATION),
            Self::ClaudeCode => Some(cli::claude::LOCATION),
            Self::OpenCode => Some(cli::opencode::LOCATION),
            _ => None,
        }
    }

    /// Command-line agents count as installed only as root-owned packages.
    /// HTTP backends are always offered.
    pub fn installed(self) -> bool {
        match self {
            Self::Codex => codex::installed(),
            Self::ClaudeCode => cli::claude::installed(),
            Self::OpenCode => cli::opencode::installed(),
            _ => true,
        }
    }

    /// Direct API access with a key the user enters in SiFlux.
    pub fn needs_key(self) -> bool {
        self.api().is_some_and(Api::remote)
    }

    /// Where to create a key, shown in the key dialog.
    pub fn key_page(self) -> &'static str {
        match self {
            Self::Anthropic => "platform.claude.com → API keys",
            Self::OpenAi => "platform.openai.com → API keys",
            Self::OpenRouter => "openrouter.ai → Keys",
            _ => "",
        }
    }

    /// Selected when nothing is remembered and the list offers it.
    pub fn default_model(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("claude-opus-5-5"),
            Self::OpenAi => Some("gpt-6.3-astra"),
            _ => None,
        }
    }

    /// Where project data goes, for the scope tooltip.
    pub fn destination(self) -> String {
        match self.api().map(Api::host) {
            None if self == Self::ClaudeCode => {
                "the installed Claude Code CLI and the account you signed in with there. Anthropic's policies apply.".into()
            }
            None if self == Self::OpenCode => "the installed OpenCode CLI, which may read a private copy of \
                the shared files, and the provider behind the chosen model. OpenCode keeps the session in its \
                own database, and free models may use it to improve the model."
                .into(),
            None => "the official Codex CLI and your default Codex account".into(),
            Some(crate::http::Host::Loopback(port)) => format!(
                "the {} server at 127.0.0.1:{port}. Its own settings decide where the model runs.",
                self.label()
            ),
            Some(crate::http::Host::Https(host, _)) => {
                format!("{host} over TLS with your API key. {}'s data and retention policies apply.", self.label())
            }
        }
    }

    /// The model list comes from the service instead of a fixed list.
    pub fn detects_models(self) -> bool {
        self.api().is_some() || self == Self::OpenCode
    }

    /// Fixed choices. Index 0 always selects the backend default.
    pub fn models(self) -> &'static [&'static str] {
        match self {
            Self::Codex => codex::MODELS,
            Self::ClaudeCode => cli::claude::MODELS,
            _ => &[],
        }
    }

    pub fn efforts(self) -> &'static [&'static str] {
        match self {
            Self::Codex => codex::EFFORTS,
            Self::ClaudeCode => cli::claude::EFFORTS,
            // Sent as output_config.effort; unsupported levels return an API error.
            Self::Anthropic => &["Default", "low", "medium", "high", "xhigh", "max"],
            _ => &["Default"],
        }
    }

    /// Account usage bars apply only to the Codex app server.
    pub fn has_limits(self) -> bool {
        self == Self::Codex
    }

    /// Blocking. Run on a worker thread and honour `stop`.
    pub fn request(self, prompt: &str, choice: &Choice, stop: &AtomicBool, report: Report<'_>) -> Result<String> {
        let Some(api) = self.api() else {
            return match self {
                Self::ClaudeCode => cli::claude::request(prompt, choice.model, choice.effort, stop, report),
                Self::OpenCode => cli::opencode::request(prompt, &choice.name, stop, report),
                _ => codex::request(prompt, choice.model, choice.effort, stop, report),
            };
        };
        let request = llm::Request {
            api,
            host: api.host(),
            key: choice.key.as_ref().map(Secret::expose),
            model: &choice.name,
            effort: (choice.effort != 0).then(|| self.efforts()[choice.effort]),
            prompt,
        };
        llm::chat(&request, stop, report)
    }

    fn detect(self, key: Option<&Secret>, stop: &AtomicBool) -> Result<Vec<String>> {
        if self == Self::OpenCode {
            return cli::opencode::models(stop);
        }
        let api = self.api().ok_or("Fixed model list")?;
        llm::models(api, api.host(), key.map(Secret::expose), stop)
    }
}

type Detection = (Provider, Arc<AtomicBool>, JoinHandle<std::result::Result<Vec<String>, String>>);

/// Models reported by a local server. Detection runs only on selection,
/// when the panel first needs a list, or on an explicit refresh.
#[derive(Default)]
pub struct Catalog {
    pub names: Vec<String>,
    pub error: Option<String>,
    checked: bool,
    job: Option<Detection>,
    /// Remembered choice to select once the list arrives.
    pub wanted: String,
    #[cfg(test)]
    pub scripted: Option<std::result::Result<Vec<String>, String>>,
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
        self.names.clear();
        self.error = None;
        self.checked = false;
    }

    pub fn refresh(&mut self, provider: Provider, key: Option<&Secret>, ctx: &Context) {
        if self.job.is_some() || !provider.detects_models() || (provider.needs_key() && key.is_none()) {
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
    pub fn poll(&mut self, provider: Provider, ctx: &Context) -> Option<&[String]> {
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
            Ok(names) => {
                self.error = None;
                self.names = names;
            }
            Err(error) => {
                self.error = Some(error);
                self.names.clear();
            }
        }
        Some(&self.names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_round_trip_and_defaults_come_first() {
        for provider in Provider::ALL {
            assert_eq!(Provider::from_id(provider.id()), Some(*provider));
            assert!(!provider.efforts().is_empty());
            assert_eq!(provider.detects_models(), provider.models().is_empty());
        }
        assert_eq!(Provider::from_id("unknown"), None);
        assert_eq!(Provider::default(), Provider::Codex);
        assert!(Provider::Ollama.destination().contains("127.0.0.1:11434"));
        assert!(Provider::LmStudio.destination().contains("127.0.0.1:1234"));
        assert!(Provider::Anthropic.destination().starts_with("api.anthropic.com over TLS"));
        let keyed = Provider::ALL.iter().filter(|p| p.needs_key()).map(|p| p.id()).collect::<Vec<_>>();
        assert_eq!(keyed, ["anthropic", "openai", "openrouter"]);
        let clients = Provider::ALL.iter().filter(|p| p.client().is_some()).map(|p| p.id()).collect::<Vec<_>>();
        assert_eq!(clients, ["codex", "claude-code", "opencode"]);
        assert!(Provider::ALL.iter().filter(|p| p.client().is_none()).all(|p| p.installed()));
        assert_eq!(Provider::Codex.group(), ProviderGroup::Cli);
        assert_eq!(Provider::Ollama.group(), ProviderGroup::Local);
        assert_eq!(Provider::OpenRouter.group(), ProviderGroup::Api);
        assert_eq!(Provider::display_model("Codex default"), "Default");
        assert_eq!(Provider::display_model("Claude Code default"), "Default");
        assert_eq!(Provider::display_model("gpt-6.3-astra"), "Astra 6.3");
        assert_eq!(Provider::display_model("openai/gpt-6.3-astra"), "Astra 6.3");
        assert_eq!(Provider::display_model("opus"), "Opus 5.5");
        assert_eq!(Provider::display_model("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(Provider::display_model("sonnet"), "Sonnet 5.5");
        assert_eq!(Provider::display_model("haiku"), "Haiku 5.5");
        assert_eq!(Provider::display_model("fable"), "Fable 5.2");
        assert_eq!(Provider::display_model("anthropic/claude-sonnet-4.5"), "claude-sonnet-4.5");
        assert_eq!(Provider::display_model("qwen2.5-coder:14b"), "qwen2.5-coder:14b");
        assert_eq!(Provider::display_effort("xhigh"), "Extra");
        assert_eq!(Provider::display_effort("high"), "High");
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
        assert_eq!(catalog.names, ["claude-opus-5-5"]);
        catalog.reset();
        assert!(catalog.names.is_empty() && !catalog.checked() && !catalog.loading());
    }

    #[test]
    fn every_provider_icon_decodes_and_is_distinct() {
        let mut seen = Vec::new();
        for &provider in Provider::ALL {
            let icon = eframe::icon_data::from_png_bytes(provider.icon()).unwrap();
            assert_eq!((icon.width, icon.height), (64, 64), "{provider:?}");
            assert!(icon.rgba.chunks(4).any(|p| p[3] == 255), "{provider:?} is blank");
            assert!(!seen.contains(&icon.rgba), "{provider:?} repeats an icon");
            seen.push(icon.rgba);
        }
    }

    #[test]
    fn detection_runs_once_until_refreshed_and_ignores_stale_providers() {
        let ctx = Context::default();
        let mut catalog = Catalog::default();
        catalog.scripted = Some(Ok(vec!["a".into()]));
        catalog.ensure(Provider::Codex, None, &ctx);
        assert!(!catalog.loading());
        catalog.ensure(Provider::Ollama, None, &ctx);
        while catalog.poll(Provider::Ollama, &ctx).is_none() {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(catalog.names, ["a"]);
        catalog.ensure(Provider::Ollama, None, &ctx);
        assert!(!catalog.loading());
        catalog.scripted = Some(Err("down".into()));
        catalog.refresh(Provider::Ollama, None, &ctx);
        while catalog.loading() {
            assert!(catalog.poll(Provider::LmStudio, &ctx).is_none());
        }
        assert_eq!(catalog.names, ["a"]);
        catalog.refresh(Provider::Ollama, None, &ctx);
        while catalog.poll(Provider::Ollama, &ctx).is_none() {}
        assert!(catalog.names.is_empty() && catalog.error.is_some());
    }
}
