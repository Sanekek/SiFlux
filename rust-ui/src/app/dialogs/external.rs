//! External apps: chat in an MCP client such as Claude Desktop that reads and changes this project.
use super::Dialog;
use crate::{
    App, Result,
    assistant::{
        bridge::{self, Rules},
        uploads::Asker,
    },
    shell::app_icon,
    theme::{self, AMBER, ChatIcon, GREEN, INK, MUTED, dialog_button, dialog_header, paint_chat_icon},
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

const WIDTH: f32 = 440.;
const ABOUT: &str = "Chat in another app that supports MCP. It works on the project open here, and its AI provider \
    receives that project. Only programs of your user account can connect, two at a time.";
const EDIT: &str = "Ask: you allow each app, until it disconnects or you open another project.\n\
    Allow: every program of your user account that connects can read and change the open project. You can undo \
    each change.";
const BUILD: &str = "Ask: before the first build of a project that you don’t trust yet.\n\
    Allow: a new project that you make here builds without a question. One that you open still asks once, if you \
    don’t trust it yet.";
const UPLOAD: &str = "Ask: you allow each app, until you unplug the board.\n\
    Allow: apps replace the program on the board that you chose in the toolbar, after the simulation and the \
    circuit check. SiFlux asks again after an upload failed or was stopped, and if it can’t check the whole \
    circuit. It then sends the app what the board prints.";
const PLACES: &str = "The MCP server entry for this copy of SiFlux.\n\
    Claude Desktop: Settings → Developer → Edit Config\nCursor: Settings → MCP";

fn small(ui: &mut Ui, line: impl Into<String>, color: Color32) -> Response {
    ui.add(Label::new(RichText::new(line).size(12.).color(color)).wrap())
}

/// One line with a title, what is below it, and buttons on the right.
fn row(
    ui: &mut Ui,
    icon: Option<ChatIcon>,
    title: &str,
    detail: impl Into<WidgetText>,
    buttons: impl FnOnce(&mut Ui),
) {
    let (place, _) = ui.allocate_exact_size(vec2(WIDTH, 58.), Sense::hover());
    if let Some(icon) = icon {
        paint_chat_icon(ui.painter(), pos2(place.left() + 23., place.center().y), icon, INK);
    }
    let indent = if icon.is_some() { 46. } else { 14. };
    let inner = Rect::from_min_max(place.min + vec2(indent, 0.), place.max - vec2(14., 0.));
    let mut right = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)));
    right.spacing_mut().item_spacing.x = 8.;
    buttons(&mut right);
    right.add_space(4.);
    let left = Rect::from_min_max(inner.min + vec2(0., 11.), pos2(right.cursor().right(), inner.bottom()));
    let mut left = ui.new_child(UiBuilder::new().max_rect(left).layout(Layout::top_down(Align::Min)));
    left.spacing_mut().item_spacing.y = 3.;
    left.add(Label::new(RichText::new(title).color(INK)).truncate());
    left.add(Label::new(detail).truncate());
}

fn line(ui: &mut Ui) {
    let (place, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), Sense::hover());
    ui.painter().hline(place.x_range(), place.center().y, theme::SEP);
}

/// Whether external apps ask before they do this, or not.
fn permission(ui: &mut Ui, name: &str, hint: &str, allowed: &mut bool) {
    let (place, _) = ui.allocate_exact_size(vec2(WIDTH, 34.), Sense::hover());
    let label = Rect::from_min_size(place.min + vec2(14., 0.), vec2(250., place.height()));
    theme::text(ui.painter(), label.left_center(), Align2::LEFT_CENTER, name, 13., INK);
    ui.interact(label, ui.id().with(name), Sense::hover()).on_hover_text(hint);
    let right = place.right_center() - vec2(14., 0.);
    if let Some(option) = theme::segments(ui, right, name, &["Ask", "Allow"], usize::from(*allowed)) {
        *allowed = option == 1;
    }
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
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 0.;
        let available = linux_only("Connecting external apps");
        let closed = self.external_header(ui, state, available.is_ok());
        let error = match (available, &self.bridge.error) {
            (Err(error), _) => Some((error.to_string(), false)),
            (_, Some(error)) => Some((error.clone(), true)),
            _ if !state.error.is_empty() => Some((state.error.clone(), false)),
            _ => None,
        };
        if let Some((error, again)) = error {
            Frame::NONE.inner_margin(14).show(ui, |ui| {
                ui.set_width(WIDTH - 28.);
                ui.spacing_mut().item_spacing.y = 8.;
                small(ui, error, AMBER);
                if again && dialog_button(ui, "Try again", 96., true, INK).clicked() {
                    self.switch_external_apps(state, true);
                }
            });
            line(ui);
        }
        self.external_clients(ui);
        // A client names itself with its first request.
        let (connected, named) = (self.bridge.connections(), self.bridge.clients.len());
        if connected < bridge::CONNECTIONS {
            let title = if named == 0 { "Connect Claude Desktop, Cursor…" } else { "Connect another app" };
            let detail = if connected > named {
                "An app is connected. Ask it something."
            } else if state.copied {
                "Now paste it and restart the app."
            } else {
                "Paste this into its MCP settings."
            };
            row(ui, None, title, RichText::new(detail).size(12.).color(MUTED), |ui| {
                let label = if state.copied { "Copied ✔" } else { "Copy setup" };
                let copy = dialog_button(ui, label, 104., named == 0, INK);
                if copy.on_hover_text(PLACES).clicked() {
                    ui.ctx().copy_text(bridge::setup());
                    state.copied = true;
                }
            });
            line(ui);
        }
        ui.add_enabled_ui(linux_only("").is_ok(), |ui| self.app_permissions(ui, state));
        !closed && !ui.input(|i| i.key_pressed(Key::Escape))
    }

    fn app_permissions(&mut self, ui: &mut Ui, state: &mut External) {
        let (heading, _) = ui.allocate_exact_size(vec2(WIDTH, 32.), Sense::hover());
        let at = heading.left_bottom() + vec2(14., -12.);
        theme::text(ui.painter(), at, Align2::LEFT_CENTER, "What apps may do", 12., MUTED);
        let mut rules: Rules = self.bridge.rules;
        permission(ui, "Edit project", EDIT, &mut rules.edit);
        permission(ui, "Build and simulate", BUILD, &mut rules.build);
        permission(ui, "Upload to a board", UPLOAD, &mut rules.upload);
        if rules.upload {
            let (note, _) = ui.allocate_exact_size(vec2(WIDTH, 20.), Sense::hover());
            let text = if self.confirm_hardware {
                "Preferences still make you confirm each upload."
            } else {
                "Uploads need no click. Wrong wiring can break parts."
            };
            let at = note.left_center() + vec2(14., 0.);
            theme::text(ui.painter(), at, Align2::LEFT_CENTER, text, 12., AMBER);
        }
        ui.add_space(10.);
        if rules != self.bridge.rules {
            let saved = self.set_app_rules(rules);
            state.error = saved.err().map(|e| e.to_string()).unwrap_or_default();
        }
    }

    /// Returns whether the user closes the window.
    fn external_header(&mut self, ui: &mut Ui, state: &mut External, available: bool) -> bool {
        let header = dialog_header(ui, WIDTH, 39.);
        paint_chat_icon(ui.painter(), header.left_center() + vec2(22., 0.), ChatIcon::Plug, MUTED);
        theme::text(
            ui.painter(),
            header.left_center() + vec2(40., 0.),
            Align2::LEFT_CENTER,
            "External apps",
            13.,
            INK,
        );
        let title = Rect::from_min_size(header.min, vec2(140., header.height()));
        ui.interact(title, ui.id().with("about"), Sense::hover()).on_hover_text(ABOUT);
        let middle = |right: f32, width: f32| {
            Rect::from_center_size(header.right_center() - vec2(right, 0.), vec2(width, 24.))
        };
        ui.add_enabled_ui(available, |ui| {
            let mut hint = "Let external apps connect".to_owned();
            if let Some(path) = self.bridge.path() {
                hint += &format!("\nListening at {}", path.display());
            }
            let on = self.bridge.enabled;
            if theme::switch(ui, middle(56., 30.), "Let external apps connect", on).on_hover_text(hint).clicked() {
                self.switch_external_apps(state, !on);
            }
        });
        let hint = if state.back.is_some() { "Back to Preferences" } else { "Close" };
        let close = ui.interact(middle(20., 24.), ui.id().with("close"), Sense::click());
        close.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
        let color = if close.hovered() || close.has_focus() { INK } else { MUTED };
        theme::text(ui.painter(), close.rect.center(), Align2::CENTER_CENTER, "×", 16., color);
        close.on_hover_text(hint).clicked()
    }

    fn switch_external_apps(&mut self, state: &mut External, on: bool) {
        let saved = self.enable_external_apps(on);
        state.error = saved.err().map(|e| e.to_string()).unwrap_or_default();
    }

    fn external_clients(&mut self, ui: &mut Ui) {
        let asking = self.bridge.asks().map(|(connection, _)| connection);
        let (mut decided, mut end) = (None, None);
        let part = |job: &mut text::LayoutJob, words: &str, color| {
            job.append(words, 0., TextFormat::simple(FontId::monospace(12.), color));
        };
        for (connection, name) in &self.bridge.clients {
            let asks = asking == Some(*connection);
            let held = self.agent.uploads.allowed(Asker::App(*connection));
            let all = self.app_uploads_allowed();
            let mut detail = text::LayoutJob::default();
            if self.bridge.allowed(*connection) {
                part(&mut detail, if self.trusts() { "Edits, builds" } else { "Edits" }, MUTED);
                if held || all {
                    part(&mut detail, ", ", MUTED);
                    part(&mut detail, "uploads", theme::TEAL);
                }
            } else if self.bridge.denied.contains(connection) {
                part(&mut detail, "Declined until it reconnects", MUTED);
            } else if asks || self.bridge.parked.iter().any(|call| call.connection == *connection) {
                part(&mut detail, "Asks for access", AMBER);
            } else {
                part(&mut detail, "Has to ask again", MUTED);
            }
            row(ui, Some(app_icon(name)), name, detail, |ui| {
                if asks {
                    // The bar that asks is behind this window.
                    if dialog_button(ui, "Allow", 73., true, INK).clicked() {
                        decided = Some((*connection, true));
                    }
                    if dialog_button(ui, "Don’t allow", 102., false, MUTED).clicked() {
                        decided = Some((*connection, false));
                    }
                } else if held && !all {
                    let hint = format!("It has to ask again before it uploads to {}", self.board().name);
                    if dialog_button(ui, "Stop uploads", 112., false, INK).on_hover_text(hint).clicked() {
                        end = Some(*connection);
                    }
                }
            });
            line(ui);
        }
        if let Some((connection, allow)) = decided {
            self.decide_bridge(connection, allow);
        }
        if let Some(connection) = end {
            self.end_uploads(Some(Asker::App(connection)));
        }
    }
}
