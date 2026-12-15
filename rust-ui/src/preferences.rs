use crate::{
    App, Result,
    chrome::LayoutPrefs,
    codex::{EFFORTS, MODELS},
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
    zoom: bool,
    board: String,
    model: String,
    effort: String,
    chat_only: bool,
    turbo: bool,
    // Added later; older preference files default to the stable UI.
    #[serde(default)]
    dev: bool,
}

impl App {
    pub fn save_preferences(&self) -> Result<()> {
        self.book.save_preferences(&Preferences {
            layout: self.panes.layout.clone(),
            inspector: self.panes.section == 1,
            output: self.monitor.show,
            serial: self.monitor.tab == 2,
            baud: self.monitor.baud,
            zoom: self.monitor.zoom,
            board: self.sketch_board.clone(),
            model: MODELS[self.agent.model].into(),
            effort: EFFORTS[self.agent.effort].into(),
            chat_only: self.agent.chat_only,
            turbo: self.agent.turbo,
            dev: self.dev,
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
        if matches!(prefs.baud, 300 | 9600 | 115200) {
            self.monitor.baud = prefs.baud;
        }
        self.monitor.zoom = prefs.zoom;
        if self.profiles.iter().any(|(id, _)| id == &prefs.board) {
            self.board.clone_from(&prefs.board);
            self.sketch_board = prefs.board;
        }
        self.agent.model = MODELS
            .iter()
            .position(|s| *s == prefs.model)
            .unwrap_or_default();
        self.agent.effort = EFFORTS
            .iter()
            .position(|s| *s == prefs.effort)
            .unwrap_or_default();
        self.agent.chat_only = prefs.chat_only;
        self.agent.turbo = prefs.turbo && !prefs.chat_only;
        self.dev = prefs.dev;
        Ok(())
    }
}
