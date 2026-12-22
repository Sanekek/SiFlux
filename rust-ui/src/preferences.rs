use crate::{App, Result, chrome::LayoutPrefs, provider::Provider};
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
    zoom: bool,
    board: String,
    model: String,
    effort: String,
    chat_only: bool,
    turbo: bool,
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
    /// Assistant backend id. Older files used Codex only.
    #[serde(default)]
    provider: String,
    /// The MCP bridge listens only after the user turned it on.
    #[serde(default)]
    bridge: bool,
    #[serde(default = "enabled")]
    save_chats: bool,
}

fn enabled() -> bool {
    true
}

impl App {
    pub fn apply_preferences(
        &mut self,
        dev: bool,
        ai_disabled: bool,
        save_chats: bool,
        confirm_hardware: bool,
        bridge: bool,
    ) -> Result<()> {
        let old = (self.dev, self.ai_disabled, self.save_chats, self.confirm_hardware, self.bridge.enabled);
        (self.dev, self.ai_disabled, self.save_chats, self.confirm_hardware, self.bridge.enabled) =
            (dev, ai_disabled, save_chats, confirm_hardware, bridge);
        if let Err(error) = self.save_preferences() {
            (self.dev, self.ai_disabled, self.save_chats, self.confirm_hardware, self.bridge.enabled) = old;
            return Err(error);
        }
        // Applying again retries a failed start once.
        self.bridge.error = None;
        if old.1 != ai_disabled {
            if ai_disabled {
                if self.agent.verifying {
                    self.cancel_run();
                }
                self.agent.reset();
                self.agent.limits.cancel();
                self.panes.reset_draft();
            } else {
                self.agent.limits.schedule_refresh();
            }
        }
        Ok(())
    }

    pub fn save_preferences(&self) -> Result<()> {
        self.book.save_preferences(&Preferences {
            layout: self.panes.layout.clone(),
            inspector: self.panes.section == 1,
            output: self.monitor.show,
            serial: self.monitor.tab == 2,
            baud: self.monitor.baud,
            zoom: self.monitor.zoom,
            board: self.sketch_board.clone(),
            model: self.agent.model_name().unwrap_or(&self.agent.catalog.wanted).into(),
            effort: self.agent.provider.efforts()[self.agent.effort].into(),
            provider: self.agent.provider.id().into(),
            chat_only: self.agent.chat_only,
            turbo: !self.ai_disabled && self.agent.turbo,
            dev: self.dev,
            ai_disabled: self.ai_disabled,
            confirm_hardware: self.confirm_hardware,
            bridge: self.bridge.enabled,
            save_chats: self.save_chats,
            #[cfg(target_os = "linux")]
            on_board: self.on_board,
            #[cfg(not(target_os = "linux"))]
            on_board: false,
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
        self.monitor.zoom = prefs.zoom;
        if self.profiles.iter().any(|(id, _)| id == &prefs.board) {
            self.board.clone_from(&prefs.board);
            self.sketch_board = prefs.board;
        }
        let provider = Provider::from_id(&prefs.provider).unwrap_or_default();
        self.agent.provider = provider;
        self.agent.model = provider.models().iter().position(|s| *s == prefs.model).unwrap_or_default();
        if provider.detects_models() && prefs.model.len() <= 200 {
            self.agent.catalog.wanted = prefs.model;
        }
        self.agent.effort = provider.efforts().iter().position(|s| *s == prefs.effort).unwrap_or_default();
        self.agent.chat_only = prefs.chat_only;
        self.ai_disabled = prefs.ai_disabled;
        self.agent.turbo = !self.ai_disabled && prefs.turbo && !prefs.chat_only;
        self.dev = prefs.dev;
        self.confirm_hardware = prefs.confirm_hardware;
        self.bridge.enabled = prefs.bridge;
        self.save_chats = prefs.save_chats;
        #[cfg(target_os = "linux")]
        {
            self.on_board = prefs.on_board;
        }
        Ok(())
    }
}
