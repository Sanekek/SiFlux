//! External apps: chat in an MCP client such as Claude Desktop that reads and changes this project.
use super::Dialog;
use crate::{
    App, Result,
    assistant::{bridge, uploads::Asker},
    theme::{self, AMBER, ChatIcon, GREEN, INK, MUTED, dialog_button, dialog_header, paint_chat_icon, text},
};
use eframe::egui::*;
use embedded_lab::platform::linux_only;

#[derive(Default)]
pub struct External {
    copied: bool,
    error: String,
    /// Preferences that are not applied yet, shown again afterwards.
    pub back: Option<Box<Dialog>>,
}

impl External {
    pub fn over(dialog: Dialog) -> Self {
        Self { back: Some(Box::new(dialog)), ..Default::default() }
    }
}

fn small(ui: &mut Ui, line: impl Into<String>, color: Color32) -> Response {
    ui.add(Label::new(RichText::new(line).size(12.).color(color)).wrap())
}

/// A numbered setup step in a row of `height`.
fn step(ui: &mut Ui, height: f32, number: &str, line: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(height);
        ui.label(RichText::new(number).color(theme::TEAL));
        ui.label(line);
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

impl App {
    /// One or two words for menus and Preferences.
    pub fn external_apps_status(&self) -> (String, Color32) {
        if linux_only("").is_err() {
            return ("Linux only".into(), MUTED);
        }
        match self.bridge.connections() {
            _ if !self.bridge.enabled => ("Off".into(), MUTED),
            _ if self.bridge.error.is_some() => ("Problem".into(), AMBER),
            0 => ("On".into(), GREEN),
            count => (format!("{count} connected"), GREEN),
        }
    }

    /// Takes effect at once. Turning it on again retries a failed start.
    pub fn enable_external_apps(&mut self, on: bool) -> Result<()> {
        let old = std::mem::replace(&mut self.bridge.enabled, on);
        if let Err(error) = self.save_preferences() {
            self.bridge.enabled = old;
            return Err(error);
        }
        self.bridge.error = None;
        Ok(())
    }

    pub(super) fn external_dialog(&mut self, ui: &mut Ui, state: &mut External) -> bool {
        const WIDTH: f32 = 440.;
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 0.;
        let header = dialog_header(ui, WIDTH, 39.);
        paint_chat_icon(ui.painter(), header.left_center() + vec2(22., 0.), ChatIcon::Plug, MUTED);
        text(ui.painter(), header.left_center() + vec2(40., 0.), Align2::LEFT_CENTER, "External apps", 13., INK);
        Frame::NONE
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(WIDTH - 28.);
                ui.spacing_mut().item_spacing.y = 8.;
                ui.spacing_mut().interact_size.y = 18.;
                small(
                    ui,
                    "Chat in Claude Desktop, Cursor or another app that supports MCP. It reads the project open \
                     here and changes it. You can undo each change.",
                    MUTED,
                );
                let available = linux_only("Connecting external apps");
                ui.add_enabled_ui(available.is_ok(), |ui| {
                    let mut on = self.bridge.enabled;
                    let mut switch = ui.checkbox(&mut on, "Let external apps connect");
                    if let Some(path) = self.bridge.path() {
                        switch = switch.on_hover_text(format!("Listening at {}", path.display()));
                    }
                    let mut change = switch.changed();
                    if let Some(error) = &self.bridge.error {
                        small(ui, error, AMBER);
                        change |= ui.button("Try again").clicked();
                    }
                    if change {
                        let saved = self.enable_external_apps(on);
                        state.error = saved.err().map(|e| e.to_string()).unwrap_or_default();
                    }
                });
                if let Err(error) = available {
                    small(ui, error, AMBER);
                } else if !state.error.is_empty() {
                    small(ui, &state.error, AMBER);
                }
                ui.separator();
                step(ui, 30., "1", "Add this to the app's MCP settings.", |ui| {
                    let label = if state.copied { "Copied ✔" } else { "Copy setup" };
                    let copy = dialog_button(ui, label, 96., true, INK);
                    if copy.on_hover_text("The MCP server entry for this copy of SiFlux").clicked() {
                        ui.ctx().copy_text(bridge::setup());
                        state.copied = true;
                    }
                });
                step(ui, 18., "2", "Ask the app about your project.", |_| {});
                step(ui, 18., "3", "Allow it when SiFlux asks.", |_| {});
                if self.bridge.listening() {
                    ui.separator();
                    self.external_clients(ui);
                }
                ui.separator();
                small(
                    ui,
                    "You allow each app once. That lasts until it disconnects or another project opens. Its AI \
                     provider receives the project. It can change the project, and build and simulate it once \
                     you trust it. It uploads to a board only if you allow that. Only programs of your user \
                     account can connect.",
                    MUTED,
                );
                let close = ui
                    .with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let label = if state.back.is_some() { "Back" } else { "Close" };
                        dialog_button(ui, label, 73., false, MUTED).clicked()
                    })
                    .inner;
                !close && !ui.input(|i| i.key_pressed(Key::Escape))
            })
            .inner
    }

    fn external_clients(&mut self, ui: &mut Ui) {
        let asking = self.bridge.asks().map(|(connection, _)| connection);
        let (mut decided, mut end) = (None, None);
        for (connection, name) in &self.bridge.clients {
            let uploads = self.agent.uploads.allowed(Asker::App(*connection));
            let (access, color) = if uploads {
                ("May upload", theme::TEAL)
            } else if self.bridge.allowed(*connection) {
                ("Allowed", GREEN)
            } else if self.bridge.denied.contains(connection) {
                ("Declined", MUTED)
            } else {
                ("Asks first", AMBER)
            };
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if asking == Some(*connection) {
                        // The bar that asks is behind this window.
                        for (label, allow) in [("Allow", true), ("Don’t allow", false)] {
                            let (width, color) = if allow { (73., INK) } else { (102., MUTED) };
                            if dialog_button(ui, label, width, allow, color).clicked() {
                                decided = Some((*connection, allow));
                            }
                        }
                    } else {
                        if uploads {
                            let hint = format!("It has to ask again before it uploads to {}", self.board().name);
                            if dialog_button(ui, "End", 56., false, INK).on_hover_text(hint).clicked() {
                                end = Some(*connection);
                            }
                        }
                        ui.label(RichText::new(access).size(12.).color(color));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(name).truncate());
                    });
                });
            });
        }
        if let Some((connection, allow)) = decided {
            self.decide_bridge(connection, allow);
        }
        if let Some(connection) = end {
            self.end_uploads(Some(Asker::App(connection)));
        }
        // A client names itself with its first request.
        match self.bridge.connections().saturating_sub(self.bridge.clients.len()) {
            0 if self.bridge.clients.is_empty() => drop(small(ui, "Waiting for an app to connect.", MUTED)),
            0 => {}
            1 => drop(small(ui, "1 app connected, no request yet.", MUTED)),
            more => drop(small(ui, format!("{more} apps connected, no request yet."), MUTED)),
        }
    }
}
