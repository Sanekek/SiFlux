use crate::{
    App, Dialog, Result,
    assistant::{
        bridge::Rules,
        provider::{LEVELS, Provider},
        runs::MOST_TRIES,
    },
    editor::{FONT_SIZES, TAB_WIDTHS},
    shell::LayoutPrefs,
};
use serde::{Deserialize, Serialize};

// Only user choices belong here. Keep requests, project data and trust separate.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    layout: LayoutPrefs,
    inspector: bool,
    output: bool,
    serial: bool,
    baud: u32,
    #[serde(default, skip_serializing, rename = "zoom")]
    _zoom: serde::de::IgnoredAny,
    board: String,
    model: String,
    effort: String,
    chat_only: bool,
    /// Files of earlier versions have it, when it only sent a repair request. Its place is taken by
    /// `auto`, which is on from the start.
    #[serde(default, skip_serializing)]
    #[serde(rename = "turbo")]
    _turbo: serde::de::IgnoredAny,
    /// Assistants build and simulate trusted projects without a click.
    #[serde(default = "enabled")]
    auto: bool,
    /// How often one message may build or simulate, if there is a limit.
    #[serde(default)]
    tries: Option<usize>,
    // Added later; older preference files default to the stable UI.
    #[serde(default)]
    dev: bool,
    #[serde(default)]
    ai_disabled: bool,
    #[serde(default)]
    confirm_hardware: bool,
    /// Toolbar destination is a USB board rather than the simulator. The port itself is
    /// not remembered: it is picked again each session so a stale tty is never targeted.
    #[serde(default)]
    on_board: bool,
    /// The highlight mode of the wiring.
    #[serde(default)]
    highlight: bool,
    /// Assistant backend id. Older files used Codex only.
    #[serde(default)]
    provider: String,
    /// The backends whose API key is in the password store.
    #[serde(default)]
    remembered_keys: Vec<String>,
    /// The backends whose API key has to leave the password store and may still be there.
    #[serde(default)]
    leaving_keys: Vec<String>,
    /// The MCP bridge listens only after the user turned it on.
    #[serde(default)]
    bridge: bool,
    /// What external apps may do without a question.
    #[serde(default)]
    apps: Rules,
    #[serde(default = "enabled")]
    save_chats: bool,
    /// Replies may ask for calculations, which cost more requests.
    #[serde(default = "enabled")]
    calculates: bool,
    /// Assistants get stars instead of passwords and keys.
    #[serde(default = "enabled")]
    hides_secrets: bool,
    /// Keep the collapsible Thinking section after an assistant reply finishes.
    #[serde(default)]
    keep_thinking: bool,
    #[serde(default)]
    code: CodePrefs,
    /// Check GitHub Releases in the background on startup.
    #[serde(default = "enabled")]
    auto_check_updates: bool,
    /// Which release channel to check (stable or dev). `None` in older preference
    /// files preserves the running build's own channel.
    #[serde(default)]
    update_channel: Option<crate::update::Channel>,
    /// Optional release tag dismissed from the bottom status bar.
    #[serde(default)]
    skipped_update: Option<String>,
}

fn enabled() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CodePrefs {
    font_size: f32,
    tab_width: usize,
    #[serde(default = "enabled")]
    helper: bool,
}

impl Default for CodePrefs {
    fn default() -> Self {
        let editor = crate::editor::Editor::default();
        Self { font_size: editor.font_size, tab_width: editor.tab_width, helper: true }
    }
}

/// What is on or off in the Preferences window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choices {
    pub ai: bool,
    pub save_chats: bool,
    pub keep_thinking: bool,
    pub hides_secrets: bool,
    pub calculates: bool,
    pub auto: bool,
    pub helper: bool,
    pub confirm_hardware: bool,
    pub auto_check_updates: bool,
    pub update_channel: crate::update::Channel,
    pub dev: bool,
}

impl App {
    pub fn choices(&self) -> Choices {
        Choices {
            ai: !self.ai_disabled,
            save_chats: self.save_chats,
            keep_thinking: self.agent.keep_thinking,
            hides_secrets: self.agent.hides_secrets(),
            calculates: self.agent.calculates(),
            auto: self.agent.auto.on,
            helper: self.language.enabled,
            confirm_hardware: self.confirm_hardware,
            auto_check_updates: self.updater.auto_check,
            update_channel: self.updater.channel,
            dev: self.dev,
        }
    }

    fn set_choices(&mut self, choices: Choices) {
        let Choices {
            ai,
            save_chats,
            keep_thinking,
            hides_secrets,
            calculates,
            auto,
            helper,
            confirm_hardware,
            auto_check_updates,
            update_channel,
            dev,
        } = choices;
        (self.ai_disabled, self.save_chats, self.confirm_hardware, self.dev) =
            (!ai, save_chats, confirm_hardware, dev);
        self.updater.auto_check = auto_check_updates;
        self.updater.channel = update_channel;
        self.agent.keep_thinking = keep_thinking;
        self.agent.set_hides_secrets(hides_secrets);
        self.agent.set_calculates(calculates);
        (self.agent.auto.on, self.language.enabled) = (auto, helper);
    }

    /// Takes effect at once. If it cannot be saved, nothing changes.
    pub fn save_choices(&mut self, choices: Choices) -> Result<()> {
        let old = self.choices();
        self.set_choices(choices);
        if let Err(error) = self.save_preferences() {
            self.set_choices(old);
            return Err(error);
        }
        if old.ai && !choices.ai {
            if self.agent.verifying() {
                self.cancel_run();
            }
            self.chat_ends = true;
            self.agent.cancel();
            self.agent.uploads.revoke(None);
            self.stop_asked_upload();
        }
        Ok(())
    }

    /// Without AI the open chat ends too, but only once Preferences are closed in any way, so that a wrong
    /// click loses nothing.
    pub fn end_chat_without_ai(&mut self) {
        let mut dialog = self.dialog.as_ref();
        while let Some(back) = dialog.and_then(Dialog::back) {
            dialog = Some(back);
        }
        if matches!(dialog, Some(Dialog::Preferences(_))) || !std::mem::take(&mut self.chat_ends) {
            return;
        }
        if self.ai_disabled {
            self.agent.reset();
            self.agent.usage.reset();
            self.panes.close_thoughts();
            self.panes.reset_draft();
        }
    }

    /// Saves the numbers, which change while they are dragged.
    pub fn leave_preferences(&mut self) {
        if let Err(e) = self.save_preferences() {
            self.notice = format!("Preferences not saved. {e}");
        }
    }

    pub fn save_preferences(&self) -> Result<()> {
        let [remembered_keys, leaving_keys] = self.agent.keys.lists();
        self.book.save_preferences(&Preferences {
            layout: self.panes.layout.clone(),
            inspector: self.panes.section == 1,
            output: self.monitor.show,
            serial: self.monitor.tab == 2,
            baud: self.monitor.baud,
            _zoom: Default::default(),
            board: self.sketch_board.to_string(),
            model: self.agent.remembered_model(),
            effort: self.agent.effort.unwrap_or_default().into(),
            provider: self.agent.provider.id().into(),
            remembered_keys,
            leaving_keys,
            chat_only: self.agent.chat_only,
            _turbo: Default::default(),
            auto: self.agent.auto.on,
            tries: self.agent.auto.limit,
            dev: self.dev,
            ai_disabled: self.ai_disabled,
            confirm_hardware: self.confirm_hardware,
            bridge: self.bridge.enabled,
            apps: self.bridge.rules,
            save_chats: self.save_chats,
            calculates: self.agent.calculates(),
            hides_secrets: self.agent.hides_secrets(),
            keep_thinking: self.agent.keep_thinking,
            on_board: self.on_board,
            highlight: self.canvas.highlight,
            code: CodePrefs {
                font_size: self.editor.font_size,
                tab_width: self.editor.tab_width,
                helper: self.language.enabled,
            },
            auto_check_updates: self.updater.auto_check,
            update_channel: Some(self.updater.channel),
            skipped_update: self.updater.skipped_tag.clone(),
        })
    }

    pub fn restore_preferences(&mut self) -> Result<()> {
        let Some(mut prefs) = self.book.preferences()? else {
            return Ok(());
        };
        let [w, h] = prefs.layout.window;
        prefs.layout.window = [w.clamp(840., 8192.), h.clamp(550., 8192.)];
        self.panes.layout = prefs.layout;
        if prefs.inspector {
            self.panes.section = 1;
        }
        self.monitor.show = prefs.output;
        self.monitor.tab = if prefs.serial { 2 } else { 0 };
        if prefs.baud != 0 {
            self.monitor.baud = prefs.baud;
        }
        if let Ok(board) = prefs.board.parse() {
            self.sketch_board = board;
            (self.project.board, self.clean.board) = (Some(board), Some(board));
        }
        let provider = Provider::from_id(&prefs.provider).unwrap_or_default();
        self.agent.provider = provider;
        self.agent.keys.restore(&prefs.remembered_keys, &prefs.leaving_keys);
        self.agent.restore_model(prefs.model);
        self.agent.effort = LEVELS.iter().copied().find(|level| *level == prefs.effort);
        self.agent.chat_only = prefs.chat_only;
        self.ai_disabled = prefs.ai_disabled;
        self.agent.auto.on = prefs.auto;
        self.agent.auto.limit = prefs.tries.map(|tries| tries.clamp(1, MOST_TRIES));
        self.dev = prefs.dev;
        self.confirm_hardware = prefs.confirm_hardware;
        (self.bridge.enabled, self.bridge.rules) = (prefs.bridge, prefs.apps);
        self.save_chats = prefs.save_chats;
        self.agent.keep_thinking = prefs.keep_thinking;
        self.agent.set_calculates(prefs.calculates);
        self.agent.set_hides_secrets(prefs.hides_secrets);
        self.on_board = prefs.on_board;
        self.canvas.highlight = prefs.highlight;
        self.language.enabled = prefs.code.helper;
        self.editor.font_size = prefs.code.font_size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
        self.editor.tab_width = prefs.code.tab_width.clamp(*TAB_WIDTHS.start(), *TAB_WIDTHS.end());
        self.updater.auto_check = prefs.auto_check_updates;
        if let Some(channel) = prefs.update_channel {
            self.updater.channel = channel;
        }
        self.updater.skipped_tag = prefs.skipped_update;
        Ok(())
    }
}
