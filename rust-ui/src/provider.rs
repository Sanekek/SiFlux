//! Assistant backends behind the chat panel. Every backend receives the same
//! bounded prompt and must return one reply matching `reply.json`. The shared
//! review in `agent.rs` validates that reply before anything is applied.
use crate::{Result, codex};
use std::sync::atomic::AtomicBool;

pub enum Progress<'a> {
    Stage(&'static str),
    Commentary(&'a str),
}

pub type Report<'a> = &'a (dyn Fn(Progress<'_>) + Sync);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provider {
    #[default]
    Codex,
}

impl Provider {
    pub const ALL: &[Self] = &[Self::Codex];

    /// Stable identifier for preferences.
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.id() == id)
    }

    /// Fixed choices. Index 0 always selects the backend default.
    pub fn models(self) -> &'static [&'static str] {
        match self {
            Self::Codex => codex::MODELS,
        }
    }

    pub fn efforts(self) -> &'static [&'static str] {
        match self {
            Self::Codex => codex::EFFORTS,
        }
    }

    /// Account usage bars apply only to the Codex app server.
    pub fn has_limits(self) -> bool {
        self == Self::Codex
    }

    /// Blocking. Run on a worker thread and honour `stop`.
    pub fn request(
        self,
        prompt: &str,
        model: usize,
        effort: usize,
        stop: &AtomicBool,
        report: Report<'_>,
    ) -> Result<String> {
        match self {
            Self::Codex => codex::request(prompt, model, effort, stop, report),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_round_trip_and_defaults_come_first() {
        for provider in Provider::ALL {
            assert_eq!(Provider::from_id(provider.id()), Some(*provider));
            assert!(!provider.models().is_empty() && !provider.efforts().is_empty());
        }
        assert_eq!(Provider::from_id("unknown"), None);
        assert_eq!(Provider::default(), Provider::Codex);
    }
}
