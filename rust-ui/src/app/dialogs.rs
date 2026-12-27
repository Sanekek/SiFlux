//! Modal dialogs. `Dialog` holds what is open; `App::dialog` draws it.
mod about;
mod api_key;
mod build;
mod clash;
mod close;
mod external;
mod icon;
mod library;
mod name;
mod preferences;
mod question;
mod shortcuts;

use crate::{
    App, Project,
    app::{preview, session},
    device::{board_picker, ports, program, serial, upload},
    libraries::{Finding, catalog},
    licenses, more_boards,
    project::{Snapshot, picker},
    run::history,
    setup, theme,
};
pub use api_key::ApiKey;
pub use close::{Switch, Then};
use eframe::egui::*;
pub use external::External;
use name::Name;
pub use preferences::Window as Preferences;
pub use shortcuts::Window as Shortcuts;

pub enum Dialog {
    /// The name and the text of the copy.
    PasteCopy(Name, String),
    Info(&'static str, &'static str),
    /// What SiFlux is.
    About,
    Licenses(licenses::Window),
    FileName {
        original: Option<String>,
        name: Name,
    },
    /// Choose a name, save, and go on.
    Save(Name, Then),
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
    /// Open a project instead of one with unsaved changes, and what went wrong.
    Replace(Switch, Option<String>),
    Close(Option<String>),
    /// Another program changed what the user changed too.
    Clash(Box<session::Clash>),
    Build(Snapshot, Option<String>),
    CircuitDiff,
    /// A library, its changed files and how much changed in each.
    RevertLibrary(String, Vec<(String, String)>),
    /// A library folder or archive that needs a look before it is added.
    ConfirmLibrary {
        path: std::path::PathBuf,
        findings: Vec<Finding>,
    },
    /// Verified catalog downloads that need a look before they are added.
    ConfirmDownload(catalog::Fetched),
    Preferences(Preferences),
    ExternalApps(External),
    Shortcuts(Shortcuts),
    Preview(Box<preview::Preview>),
    ApiKey(ApiKey),
}

impl Dialog {
    pub fn new_file() -> Self {
        Self::new_file_in("")
    }
    /// The folder is empty or ends with a slash.
    pub fn new_file_in(folder: &str) -> Self {
        Self::FileName { original: None, name: Name::at_end(folder.into()) }
    }
    pub fn rename_file(name: &str) -> Self {
        Self::move_file(name, name.into())
    }
    pub fn move_file(name: &str, to: String) -> Self {
        Self::FileName { original: Some(name.into()), name: Name::at_end(to) }
    }
    pub fn paste_copy(project: &Project, name: &str, text: &str) -> Self {
        Self::PasteCopy(Name::stem(project.name_for_copy(name)), text.into())
    }
    pub fn save(project: &Project, after: Then) -> Self {
        Self::Save(Name::all(project.name.clone()), after)
    }
    /// The one that is shown again after this one.
    pub fn back(&self) -> Option<&Self> {
        match self {
            Self::ExternalApps(External { back, .. }) | Self::Shortcuts(Shortcuts { back, .. }) => back.as_deref(),
            _ => None,
        }
    }
    /// Questions, which choose their own width.
    fn asks(&self) -> bool {
        matches!(
            self,
            Self::Close(_)
                | Self::Replace(..)
                | Self::Clash(_)
                | Self::RevertLibrary(..)
                | Self::ConfirmLibrary { .. }
                | Self::ConfirmDownload(_)
        )
    }
    /// Dialogs that paint their own title bar and choose their own width.
    fn draws_header(&self) -> bool {
        matches!(
            self,
            Self::FileName { .. }
                | Self::PasteCopy(..)
                | Self::Save(..)
                | Self::ExternalApps(_)
                | Self::ApiKey(_)
                | Self::Build(..)
                | Self::Setup(_)
                | Self::MoreBoards(_)
                | Self::About
                | Self::Shortcuts(_)
                | Self::Preferences(_)
                | Self::Licenses(_)
                | Self::Board(_)
                | Self::Open(_)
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
        self.show_dialog(ctx);
        self.end_chat_without_ai();
        if !matches!(self.dialog, Some(Dialog::ApiKey(_))) {
            // The undo history of the field would otherwise keep copies of the key.
            ctx.data_mut(|data| data.remove::<text_edit::TextEditState>(Id::new(api_key::FIELD)));
        }
    }
    fn show_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let popup =
            || Frame::popup(&ctx.style()).inner_margin(0).corner_radius(4).fill(theme::PANEL).stroke(theme::SEP);
        let mut modal = Modal::new(Id::new("confirm"));
        modal = match &dialog {
            _ if dialog.asks() => modal.frame(popup().inner_margin(16)),
            _ if dialog.draws_header() => modal.frame(popup()),
            _ => modal,
        };
        if modal.show(ctx, |ui| self.dialog_body(ui, &mut dialog)).inner {
            self.dialog = Some(dialog)
        } else if self.dialog.is_none()
            && let Dialog::ExternalApps(External { back, .. }) | Dialog::Shortcuts(Shortcuts { back, .. }) = dialog
        {
            self.dialog = back.map(|dialog| *dialog);
        }
    }
    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        if !dialog.asks() && !dialog.draws_header() {
            ui.set_width(510.);
        }
        match dialog {
            Dialog::Close(error) => self.close_dialog(ui, &ctx, error),
            Dialog::Replace(to, error) => self.switch_dialog(ui, to, error),
            Dialog::RevertLibrary(dir, changes) => self.revert_dialog(ui, dir, changes),
            Dialog::ConfirmLibrary { path, findings } => {
                let name =
                    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into());
                let answer = library::unusual(ui, &format!("{name} is unusual for a library"), findings);
                if answer == Some(true) {
                    self.read_library(&ctx, path.clone(), true);
                }
                answer.is_none()
            }
            Dialog::ConfirmDownload(fetched) => {
                let name = fetched.imported.first().map_or("This", |i| &i.library.name);
                let title = match fetched.imported.len() {
                    ..=1 => format!("{name} is unusual for a library"),
                    _ => format!("Check {name} and the libraries it needs"),
                };
                let answer = library::unusual(ui, &title, &fetched.findings);
                if answer == Some(true) {
                    self.install_download(std::mem::take(&mut fetched.imported));
                }
                answer.is_none()
            }
            Dialog::Info(title, body) => {
                ui.heading(*title);
                ui.label(*body);
                !ui.button("OK").clicked() && !ctx.input(|i| i.key_pressed(Key::Escape))
            }
            Dialog::About => self.about_dialog(ui),
            Dialog::Shortcuts(window) => self.shortcuts_dialog(ui, window),
            Dialog::Licenses(window) => window.show(ui),
            Dialog::PasteCopy(name, text) => self.paste_dialog(ui, name, text),
            Dialog::FileName { original, name } => self.file_name_dialog(ui, original.as_deref(), name),
            Dialog::History(history) => history.show(ui),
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
                open
            }
            Dialog::SerialConnect(flow) => flow.show(ui, self),
            Dialog::Upload(flow) => flow.show(ui, self),
            Dialog::Program(saving) => saving.show(ui, self),
            Dialog::InterruptedUpload(attempt) => {
                let width = 508.;
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                ports::modal_header(ui, width, "Upload interrupted", None, ports::HeaderIcon::Warning);
                Frame::NONE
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
                    .inner
            }
            Dialog::Setup(status) => {
                let keep = status.show(ui);
                if self.language.tools.as_deref() != status.helper() || !keep {
                    // What it missed may be there now.
                    self.language.stop();
                    self.language.tools = status.helper().map(Into::into);
                }
                keep
            }
            Dialog::MoreBoards(window) => window.show(ui, self),
            Dialog::Board(picker) => picker.show(ui, self),
            Dialog::Open(picker) => picker.show(ui, self),
            Dialog::Save(name, after) => self.save_dialog(ui, name, after),
            Dialog::ExternalApps(state) => self.external_dialog(ui, state),
            Dialog::Preferences(window) => self.preferences_dialog(ui, window),
            Dialog::ApiKey(state) => self.api_key_dialog(ui, state),
            Dialog::Clash(clash) => self.clash_dialog(ui, clash),
            Dialog::Build(snapshot, error) => self.build_dialog(ui, snapshot, error),
            Dialog::Preview(_) | Dialog::CircuitDiff => {
                let size = (ctx.content_rect().size() - vec2(64., 64.)).min(vec2(1500., 960.));
                ui.set_width(size.x);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let open = if let Dialog::Preview(preview) = dialog {
                    preview.show(&mut theme::pane(ui, rect, "dev-preview"))
                } else {
                    self.last_wiring.as_mut().is_some_and(|r| r.show(ui, rect, "Last circuit diff"))
                };
                open && !ctx.input(|i| i.key_pressed(Key::Escape))
            }
        }
    }
}
