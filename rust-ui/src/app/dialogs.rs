//! Modal dialogs. `Dialog` holds what is open; `App::dialog` draws it.
mod build;
mod close;
mod external;
mod file_name;

use crate::{
    App, Project,
    app::{preview, session},
    assistant::{keys, provider::Provider},
    device::{board_picker, ports, program, serial, upload},
    editor::{Editor, FONT_SIZES, TAB_WIDTHS},
    libraries::catalog,
    licenses, more_boards,
    project::{Snapshot, picker, store},
    run::history,
    setup, theme,
};
use eframe::egui::*;
pub use external::External;

pub enum Dialog {
    PasteCopy(String, String),
    Sample,
    Info(&'static str, &'static str),
    /// What SiFlux is.
    About(&'static str),
    Licenses(licenses::Window),
    FileName {
        original: Option<String>,
        name: String,
        error: String,
        focus: bool,
    },
    Save(String, bool),
    Open(Box<picker::Picker>),
    Board(board_picker::Picker),
    Setup(Box<setup::Status>),
    MoreBoards(Box<more_boards::Window>),
    History(history::History),
    Ports(ports::Ports),
    SerialConnect(Box<serial::Flow>),
    Upload(Box<upload::Flow>),
    Program(Box<program::Saving>),
    InterruptedUpload(embedded_lab::desktop::ports::upload::Interrupted),
    /// Open a project instead of one with unsaved changes.
    Replace {
        project: Project,
        saved: bool,
        /// A new sketch or circuit, which also clears the chats of unsaved projects.
        blank: bool,
    },
    Close(Option<String>),
    /// Another program changed what the user changed too.
    Clash(Box<session::Clash>),
    Build(Snapshot, Option<String>),
    Proposal(String),
    CircuitDiff,
    Review(Project, Project, String),
    Delete(String),
    /// Typing into an original library file: make it editable first.
    EditLibrary {
        key: String,
        text: String,
        quiet: bool,
    },
    RemoveLibrary(String),
    RevertLibrary(String),
    /// A library folder or archive that needs a look before it is added.
    ConfirmLibrary {
        path: std::path::PathBuf,
        questions: Vec<String>,
    },
    /// Verified catalog downloads that need a look before they are added.
    ConfirmDownload(catalog::Fetched),
    Preferences {
        dev: bool,
        ai_disabled: bool,
        save_chats: bool,
        confirm_hardware: bool,
    },
    ExternalApps(External),
    /// An MCP client asks to work with the open project.
    BridgeAccess {
        connection: u64,
        client: String,
        /// Shown again after the decision.
        back: Option<Box<Dialog>>,
    },
    Preview(Box<preview::Preview>),
    ApiKey {
        provider: Provider,
        key: zeroize::Zeroizing<String>,
        remember: bool,
        error: String,
    },
}

impl Dialog {
    pub fn new_file() -> Self {
        Self::FileName { original: None, name: String::new(), error: String::new(), focus: true }
    }
    pub fn rename_file(name: &str) -> Self {
        Self::FileName { original: Some(name.into()), name: name.into(), error: String::new(), focus: true }
    }
    /// Dialogs that paint their own title bar and choose their own width.
    fn draws_header(&self) -> bool {
        matches!(
            self,
            Self::FileName { .. }
                | Self::ExternalApps(_)
                | Self::Build(..)
                | Self::Setup(_)
                | Self::MoreBoards(_)
                | Self::Licenses(_)
                | Self::Board(_)
                | Self::Ports(_)
                | Self::SerialConnect(_)
                | Self::Upload(_)
                | Self::Program(_)
                | Self::InterruptedUpload(_)
        )
    }
}

impl App {
    pub fn dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let popup =
            || Frame::popup(&ctx.style()).inner_margin(0).corner_radius(4).fill(theme::PANEL).stroke(theme::SEP);
        let mut modal = Modal::new(Id::new("confirm"));
        modal = match &dialog {
            Dialog::Close(_) => modal.frame(popup().inner_margin(16)),
            Dialog::Open(_) => modal.frame(Frame::popup(&ctx.style()).inner_margin(20).corner_radius(3)),
            _ if dialog.draws_header() => modal.frame(popup()),
            _ => modal,
        };
        if modal.show(ctx, |ui| self.dialog_body(ui, &mut dialog)).inner {
            self.dialog = Some(dialog)
        } else if matches!(dialog, Dialog::ApiKey { .. }) {
            // Undo history in the text field state would otherwise keep key copies.
            ctx.data_mut(|data| data.remove::<eframe::egui::text_edit::TextEditState>(Id::new("api-key")));
        } else if self.dialog.is_none()
            && let Dialog::ExternalApps(External { back, .. }) | Dialog::BridgeAccess { back, .. } = dialog
        {
            self.dialog = back.map(|dialog| *dialog);
        }
    }
    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        let mut keep = true;
        if !matches!(dialog, Dialog::Close(_) | Dialog::Open(_)) && !dialog.draws_header() {
            ui.set_width(510.);
        }
        match dialog {
            Dialog::Close(error) => return self.close_dialog(ui, &ctx, error),
            Dialog::EditLibrary { .. }
            | Dialog::RemoveLibrary(_)
            | Dialog::RevertLibrary(_)
            | Dialog::ConfirmDownload(_)
            | Dialog::ConfirmLibrary { .. } => return self.library_dialog(ui, dialog),
            Dialog::Info(title, body) => {
                ui.heading(*title);
                ui.label(*body);
                return !ui.button("OK").clicked() && !ctx.input(|i| i.key_pressed(Key::Escape));
            }
            Dialog::About(body) => {
                ui.heading("About SiFlux");
                ui.label(*body);
                return ui
                    .horizontal(|ui| {
                        let closed = ui.button("OK").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                        let licenses = ui.button("Open-source licenses").clicked();
                        if licenses {
                            self.dialog = Some(Dialog::Licenses(licenses::Window::new()));
                        }
                        !closed && !licenses
                    })
                    .inner;
            }
            Dialog::Licenses(window) => return window.show(ui),
            Dialog::Sample => {
                let prefix = self.board().family().pin_prefix();
                let kind = embedded_lab::desktop::wiring_kind(self.board().id).unwrap_or_default();
                let name = |pin| embedded_lab::desktop::pin_name(&kind, &format!("uno.{prefix}{pin}"));
                ui.heading("Sample pins and UART");
                if self.project.standalone_only() {
                    ui.add(Label::new(crate::project::ESP_ADC_SIMULATION_LIMIT).wrap());
                }
                ui.label("Observe all pins or pulse a single wired contact during simulation.");
                let mut choice = ui.button("Observe only").clicked().then_some(0);
                ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                    for (id, input) in self.canvas.panel()["inputs"].as_object().into_iter().flatten() {
                        if let Some(n) = input["pin"].as_u64()
                            && ui.button(format!("Pulse {id} · {}", name(n))).clicked()
                        {
                            choice = Some(if n == 0 { embedded_lab::desktop::PULSE_D0 } else { n as u8 })
                        }
                    }
                });
                if let Some(pin) = choice {
                    self.ask_build(&ctx, true, Some(pin));
                    return false;
                }
            }
            Dialog::PasteCopy(name, text) => {
                ui.heading("Paste file as");
                ui.label("New file name");
                let field = ui.text_edit_singleline(name);
                theme::field_hover(ui.painter(), field.rect, &field);
                if ui.button("Paste").clicked() {
                    match self.project.with_copy(name, text) {
                        Err(e) => self.notice = e.to_string(),
                        Ok(next) => {
                            self.project = next;
                            self.panes.clear_selection();
                            self.active.clone_from(name);
                            self.wiring = false;
                            self.edited_here();
                            keep = false;
                        }
                    }
                }
            }
            Dialog::FileName { original, name, error, focus } => {
                return self.file_name_dialog(ui, original.as_deref(), name, error, focus);
            }
            Dialog::History(history) => return history.show(ui),
            Dialog::Ports(ports) => {
                let before = self.selected_port.clone();
                let open = ports.show(ui, &mut self.selected_port);
                if self.selected_port != before {
                    if self.selected_port.is_some() {
                        self.on_board = true;
                    } else {
                        self.use_simulator();
                    }
                }
                return open;
            }
            Dialog::SerialConnect(flow) => return flow.show(ui, self),
            Dialog::Upload(flow) => return flow.show(ui, self),
            Dialog::Program(saving) => return saving.show(ui, self),
            Dialog::InterruptedUpload(attempt) => {
                let width = 508.;
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                ports::modal_header(ui, width, "Upload interrupted", None, ports::HeaderIcon::Warning);
                return Frame::NONE
                    .inner_margin(Margin::symmetric(16, 14))
                    .show(ui, |ui| {
                        ui.set_width(width - 32.);
                        ui.spacing_mut().item_spacing = vec2(8., 10.);
                        ui.label("Firmware state is uncertain. SiFlux removed the temporary upload files. No upload was retried.");
                        ui.label(
                            RichText::new("Refresh USB ports and identify the board again. Review a known-good build and all flash regions before approving a new upload.")
                                .color(theme::MUTED),
                        );
                        ui.add_space(4.);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ports::action_button(ui, "Acknowledge", true, true).clicked() {
                                    if attempt.acknowledge().is_err() {
                                        self.notice =
                                            "Could not clear the upload warning. Close other SiFlux jobs and restart."
                                                .into();
                                    }
                                    return false;
                                }
                                true
                            })
                            .inner
                        })
                        .inner
                    })
                    .inner;
            }
            Dialog::Setup(status) => {
                let keep = status.show(ui);
                if self.language.tools.as_deref() != status.helper() || !keep {
                    // What it missed may be there now.
                    self.language.stop();
                    self.language.tools = status.helper().map(Into::into);
                }
                return keep;
            }
            Dialog::MoreBoards(window) => return window.show(ui, self),
            Dialog::Board(picker) => return picker.show(ui, self),
            Dialog::Open(picker) => return picker.show(ui, self),
            Dialog::Save(name, close_after) => {
                ui.heading(if *close_after { "Save project" } else { "Save a new sketch" });
                if *close_after {
                    ui.label("Choose a name, save the project and quit SiFlux.");
                }
                let field = ui.text_edit_singleline(name);
                theme::field_hover(ui.painter(), field.rect, &field);
                let entered = field.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter));
                if !entered && ctx.memory(|m| m.focused().is_none()) {
                    // The whole name is selected, so typing replaces it.
                    let mut state = text_edit::TextEditState::load(&ctx, field.id).unwrap_or_default();
                    let end = text::CCursor::new(name.chars().count());
                    state.cursor.set_char_range(Some(text::CCursorRange::two(text::CCursor::new(0), end)));
                    state.store(&ctx, field.id);
                    field.request_focus();
                }
                let label = if *close_after { "Save and quit" } else { "Save copy" };
                if ui.button(label).clicked() || entered {
                    match self.save(Some(name)) {
                        Ok(()) => {
                            if *close_after {
                                self.closing = true;
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
            Dialog::Delete(name) => {
                ui.heading(format!("Remove {name}?"));
                ui.label("Saving will remove this file from disk.");
                if ui.button("Remove").clicked() {
                    self.panes.clear_selection();
                    self.clear_cut(name);
                    self.project.files.remove(name);
                    self.panes.tabs.retain(|tab| tab != name);
                    self.edited_here();
                    if self.active == *name {
                        self.active = self.project.main();
                    }
                    keep = false;
                }
            }
            Dialog::ExternalApps(state) => return self.external_dialog(ui, state),
            Dialog::BridgeAccess { connection, client, .. } => {
                let connection = *connection;
                ui.heading("Allow external app?");
                ui.add(
                    Label::new(format!(
                        "“{client}” (name reported by the app) asks to read “{}”: its board, firmware files and \
                         wiring. Its AI provider receives that data. It can propose changes, which open here for \
                         review. Nothing changes without your approval, and it cannot build, run or upload.",
                        self.project.name
                    ))
                    .wrap(),
                );
                ui.label("Access lasts until the app disconnects or another project opens.");
                ui.horizontal(|ui| {
                    if ui.button("Allow").clicked() {
                        self.decide_bridge(connection, true);
                        keep = false;
                    }
                    if ui.button("Deny").clicked() {
                        self.decide_bridge(connection, false);
                        keep = false;
                    }
                });
            }
            Dialog::Preferences { dev, ai_disabled, save_chats, confirm_hardware } => {
                ui.heading("Preferences");
                // A small window scrolls the choices and keeps the buttons in view.
                let room = ui.ctx().content_rect().height() - 170.;
                ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let Editor { font_size, tab_width, .. } = &mut self.editor;
                    ui.label("Code text size");
                    ui.add(DragValue::new(font_size).range(FONT_SIZES).speed(0.1).fixed_decimals(0));
                    ui.add_space(16.);
                    ui.label("Tab width");
                    ui.add(DragValue::new(tab_width).range(TAB_WIDTHS).speed(0.05))
                        .on_hover_text("Files that are indented with tabs keep them");
                });
                ui.checkbox(
                    &mut self.language.enabled,
                    "Code helper: find errors and complete names while typing",
                );
                if self.language.tools.is_none() {
                    ui.label(RichText::new("Add it in Tools → Compiler setup.").color(theme::MUTED));
                }
                ui.separator();
                ui.checkbox(ai_disabled, "Disable AI features");
                ui.label("Stops assistant requests and usage checks, clears the open chat and unsent messages, and hides AI controls. Saved chats and project files stay unchanged.");
                ui.add_enabled_ui(!*ai_disabled, |ui| {
                    ui.checkbox(save_chats, "Save chats on this computer");
                    ui.add(
                        Label::new(format!(
                            "Keeps the last {} chats of each project, plus pinned ones, as plain text in your private sketchbook. Never inside the project. Turning this off leaves saved chats in place.",
                            store::chats::LIMIT
                        ))
                        .wrap(),
                    );
                    let mut calculates = self.agent.calculates();
                    ui.checkbox(&mut calculates, "Let a message about a circuit take more than one request")
                        .on_hover_text("Calculated values of the open circuit are sent either way.");
                    self.agent.set_calculates(calculates);
                    ui.add(
                        Label::new(
                            "Up to two more so the assistant can calculate before it answers, and one more to correct a mistake in its wiring, at your plan or API costs.",
                        )
                        .wrap(),
                    );
                });
                ui.horizontal(|ui| {
                    let (status, color) = self.external_apps_status();
                    ui.label("External apps (MCP):");
                    ui.label(RichText::new(status).color(color));
                    let setup = ui.add_enabled(!*ai_disabled && !self.ai_disabled, Button::new("Set up…"));
                    if setup.on_hover_text("Work on this project from Claude Desktop, Cursor and others").clicked()
                    {
                        let (dev, ai_disabled, save_chats, confirm_hardware) =
                            (*dev, *ai_disabled, *save_chats, *confirm_hardware);
                        let draft = Dialog::Preferences { dev, ai_disabled, save_chats, confirm_hardware };
                        self.dialog = Some(Dialog::ExternalApps(External::over(draft)));
                        keep = false;
                    }
                });
                ui.separator();
                ui.label("Physical boards");
                ui.checkbox(confirm_hardware, "Confirm before physical upload & serial");
                ui.add(
                    Label::new(
                        "Shows target port, reset warning and firmware SHA-256 hashes before every upload or serial connection. Recommended for critical hardware.",
                    )
                    .wrap(),
                );
                ui.separator();
                ui.label("Dev version");
                ui.checkbox(dev, "Enable dev version");
                ui.add(
                    Label::new(
                        "Adds a Dev menu in the top bar with sample visual previews and Restart app. Rebuild the local binary, then restart to load it.",
                    )
                    .wrap(),
                );
                });
                if ui.button("Apply").clicked() {
                    match self.apply_preferences(*dev, *ai_disabled, *save_chats, *confirm_hardware) {
                        Ok(()) => {
                            self.notice = "Ready".into();
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
            Dialog::ApiKey { provider, key, remember, error } => {
                let provider = *provider;
                ui.heading(format!("{} API key", provider.label()));
                ui.add(
                    Label::new(format!(
                        "Create a key at {}. SiFlux sends it only to {}",
                        provider.key_page(),
                        provider.destination()
                    ))
                    .wrap(),
                );
                let field = ui.add(
                    TextEdit::singleline(&mut **key)
                        .id(Id::new("api-key"))
                        .password(true)
                        .hint_text(if self.agent.key().is_some() { "Paste a new key" } else { "Paste key" })
                        .char_limit(512)
                        .desired_width(f32::INFINITY),
                );
                theme::field_hover(ui.painter(), field.rect, &field);
                if field.changed() {
                    error.clear();
                }
                ui.checkbox(remember, "Remember on this computer");
                ui.add(
                    Label::new(
                        "Remembered keys are stored unencrypted in the private sketchbook (mode 0600). Otherwise the key is forgotten when SiFlux exits.",
                    )
                    .wrap(),
                );
                if !error.is_empty() {
                    ui.colored_label(theme::rgb(0xf0b4b6), &*error);
                }
                ui.horizontal(|ui| {
                    let existing = self.agent.keys.get(provider).cloned();
                    if ui.button("Save").clicked() {
                        let secret = if key.trim().is_empty() {
                            existing.ok_or_else(|| "Paste a key first.".into())
                        } else {
                            keys::Secret::new(key)
                        };
                        let saved = secret.and_then(|secret| {
                            let changed =
                                self.agent.keys.get(provider).map(keys::Secret::expose) != Some(secret.expose());
                            self.agent.keys.set(provider, secret, *remember, &self.book)?;
                            Ok(changed)
                        });
                        match saved {
                            Ok(changed) => {
                                if changed && self.agent.provider == provider {
                                    self.agent.catalog.reset();
                                }
                                keep = false;
                            }
                            Err(e) => *error = e.to_string(),
                        }
                    }
                    if self.agent.keys.get(provider).is_some() && ui.button("Remove key").clicked() {
                        match self.agent.keys.remove(provider, &self.book) {
                            Ok(()) => {
                                if self.agent.provider == provider {
                                    self.agent.catalog.reset();
                                }
                                keep = false;
                            }
                            Err(e) => *error = e.to_string(),
                        }
                    }
                });
            }
            Dialog::Replace { project, saved, blank } => {
                ui.heading("Discard unsaved changes?");
                if *blank && !self.ai_disabled {
                    ui.label("Chats from unsaved projects are deleted too. Pinned chats stay.");
                }
                if ui.button("Discard and continue").clicked() {
                    self.switch(project.clone(), *saved, *blank);
                    keep = false;
                }
            }
            Dialog::Clash(clash) => {
                ui.heading("Files changed outside SiFlux");
                ui.add(
                    Label::new(format!("Changed both here and on disk: {}.", session::list(&clash.names))).wrap(),
                );
                ui.label("Other changes from disk are taken over either way.");
                let mut choice = None;
                ui.horizontal(|ui| {
                    if ui.button("Keep mine").on_hover_text("Saving then replaces what is on disk").clicked() {
                        choice = Some(false);
                    }
                    let theirs = ui.button("Use the version on disk");
                    if theirs.on_hover_text("Your changes to these files are undone").clicked() {
                        choice = Some(true);
                    }
                });
                if let Some(take_disk) = choice {
                    let result = self.settle(clash, take_disk);
                    self.report(result);
                    return false;
                }
            }
            Dialog::Build(snapshot, error) => return self.build_dialog(ui, snapshot, error),
            Dialog::Proposal(reply) => {
                ui.heading("Local project proposal");
                ui.label("Paste a project reply as JSON. Only existing firmware and wiring may change.");
                ui.label("No data is sent and tools stay off.");
                ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                    let field =
                        ui.add(TextEdit::multiline(reply).char_limit(1_000_000).code_editor().desired_rows(9));
                    theme::field_hover(ui.painter(), field.rect, &field);
                });
                if ui.button("Preview").clicked() && self.finish_fields() {
                    match self.project.review(reply, self.canvas.free) {
                        Ok((next, edit)) if next.graph != self.project.graph => {
                            match self.review_wiring(next, edit, None) {
                                Ok(()) => keep = false,
                                Err(e) => self.notice = e.to_string(),
                            }
                        }
                        Ok((next, edit)) => {
                            self.dialog = Some(Dialog::Review(self.project.clone(), next, edit.diff));
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
            Dialog::Preview(_) | Dialog::CircuitDiff => {
                let size = (ctx.content_rect().size() - vec2(64., 64.)).min(vec2(1500., 960.));
                ui.set_width(size.x);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let open = if let Dialog::Preview(preview) = dialog {
                    preview.show(&mut theme::pane(ui, rect, "dev-preview"))
                } else {
                    self.last_wiring.as_mut().is_some_and(|r| r.show_read_only(ui, rect, "Last circuit diff"))
                };
                return open && !ctx.input(|i| i.key_pressed(Key::Escape));
            }
            Dialog::Review(base, next, diff) => {
                if *base != self.project || self.monitor.busy() {
                    self.notice = "Proposal is stale or a build is active".into();
                    return false;
                }
                ui.heading("Review proposed changes");
                ScrollArea::both().max_height(330.).show(ui, |ui| {
                    ui.monospace(diff.as_str());
                });
                if ui.button("Apply to editor").clicked() {
                    match self.install(next.clone()) {
                        Ok(()) => {
                            self.review_edits(base);
                            self.undo_review = Some((base.clone(), next.clone()));
                            keep = false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
        }
        if self.notice != "Ready" && self.notice != "Saved" {
            ui.colored_label(Color32::LIGHT_RED, &self.notice);
        }
        if ui.button("Cancel").clicked() || ctx.input(|i| i.key_pressed(Key::Escape)) {
            keep = false;
        }
        keep
    }
}
