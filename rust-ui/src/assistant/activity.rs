//! Streaming progress, reasoning/thinking buffer and live reply tracking for an active turn.
use super::{Progress, sensitive};
use std::time::{Duration, Instant};

/// Cap stored thinking text per turn so long reasoning traces stay bounded.
const MAX_THINKING: usize = 64 * 1024;
/// Cap live streamed reply text per turn (matches the 256 KiB reply bound).
const MAX_LIVE_REPLY: usize = 256 * 1024;

/// Reasoning/thinking text kept with a completed reply when `keep_thinking` is enabled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thought {
    pub text: String,
    pub seconds: Option<u64>,
}

#[derive(Clone)]
pub struct Activity {
    pub started: Instant,
    pub scope: String,
    pub stage: &'static str,
    pub updates: Vec<String>,
    pub thinking: String,
    pub thinking_truncated: bool,
    pub thinking_active: bool,
    thinking_elapsed: Duration,
    thinking_since: Option<Instant>,
    thinking_gap: bool,
    pub reply: String,
    pub reply_started: bool,
}

impl Activity {
    pub(super) fn new(scope: String) -> Self {
        Self {
            started: Instant::now(),
            scope,
            stage: "Starting",
            updates: Vec::new(),
            thinking: String::new(),
            thinking_truncated: false,
            thinking_active: false,
            thinking_elapsed: Duration::ZERO,
            thinking_since: None,
            thinking_gap: false,
            reply: String::new(),
            reply_started: false,
        }
    }

    fn resume_thinking(&mut self) {
        if self.thinking_since.is_none() {
            self.thinking_since = Some(Instant::now());
        }
        self.thinking_active = true;
    }

    fn pause_thinking(&mut self) {
        if let Some(since) = self.thinking_since.take() {
            self.thinking_elapsed += since.elapsed();
        }
        self.thinking_active = false;
        if !self.thinking.is_empty() {
            self.thinking_gap = true;
        }
    }

    fn append_thinking(&mut self, text: &str) {
        if self.thinking_truncated || text.is_empty() {
            return;
        }
        let room = MAX_THINKING.saturating_sub(self.thinking.len());
        if text.len() <= room {
            self.thinking.push_str(text);
        } else {
            let mut end = room;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            self.thinking.push_str(&text[..end]);
            self.thinking.push_str("\n… (truncated)");
            self.thinking_truncated = true;
        }
    }

    pub fn thinking_elapsed(&self) -> Option<Duration> {
        let active = self.thinking_since.map_or(Duration::ZERO, |t| t.elapsed());
        let total = self.thinking_elapsed + active;
        (!self.thinking.is_empty() || self.thinking_since.is_some() || !self.thinking_elapsed.is_zero())
            .then_some(total)
    }

    pub(super) fn record(&mut self, event: Progress<'_>) {
        match event {
            Progress::Stage(stage) => {
                self.stage = stage;
                if stage == "Thinking" {
                    self.resume_thinking();
                } else if !matches!(
                    stage,
                    "Starting"
                        | "Session started"
                        | "Waiting for model"
                        | "Waiting for Codex"
                        | "Waiting for OpenCode"
                        | "Waiting for GitHub Copilot"
                        | "Waiting for Antigravity"
                ) {
                    self.pause_thinking();
                }
            }
            Progress::Commentary(text) => {
                self.stage = "Preparing reply";
                self.pause_thinking();
                let text = text.trim();
                if text.is_empty()
                    || text.len() > 1024
                    || text.starts_with(['{', '[', '`'])
                    || sensitive(text)
                    || self.updates.last().is_some_and(|last| last == text)
                {
                    return;
                }
                if self.updates.len() == 3 {
                    self.updates.remove(0);
                }
                self.updates.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            Progress::Thinking(text) => {
                if text.is_empty() {
                    return;
                }
                self.resume_thinking();
                if self.thinking_gap {
                    self.thinking_gap = false;
                    if !self.thinking.ends_with("\n\n") && !text.starts_with('\n') {
                        self.append_thinking("\n\n");
                    }
                }
                self.append_thinking(text);
            }
            Progress::Reply(text) => {
                if text.is_empty() {
                    return;
                }
                self.pause_thinking();
                if !self.reply_started {
                    self.reply_started = true;
                    if matches!(self.stage, "Starting" | "Thinking") {
                        self.stage = "Generating reply";
                    }
                }
                let room = MAX_LIVE_REPLY.saturating_sub(self.reply.len());
                if text.len() <= room {
                    self.reply.push_str(text);
                } else {
                    let mut end = room;
                    while end > 0 && !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    self.reply.push_str(&text[..end]);
                }
            }
            Progress::ResetReply => {
                self.reply.clear();
                self.reply_started = false;
            }
            Progress::ResetStream => {
                self.thinking.clear();
                self.thinking_truncated = false;
                self.thinking_active = false;
                self.thinking_elapsed = Duration::ZERO;
                self.thinking_since = None;
                self.thinking_gap = false;
                self.reply.clear();
                self.reply_started = false;
            }
        }
    }
}
