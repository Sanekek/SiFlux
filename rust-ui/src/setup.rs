mod installer;
use crate::{Book, Result};
use embedded_lab::desktop::{Requirement, Simulator, simulator};
use installer::Job;

use crate::{
    App,
    theme::{INK, MUTED, SEP, rgb, text},
};
use eframe::egui::*;
use std::{
    env,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Install,
    Update,
    Observer,
}

fn data_path(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    xdg.filter(|p| !p.as_os_str().is_empty())
        .or_else(|| home.map(|p| p.join(".local/share")))
        .map(|p| p.join("SiFlux"))
}

pub fn data_dir() -> Option<PathBuf> {
    data_path(env::var_os("XDG_DATA_HOME").map(Into::into), env::var_os("HOME").map(Into::into))
}

fn resolve(custom: Option<PathBuf>, data: Option<PathBuf>) -> Result<PathBuf> {
    let path = custom
        .or_else(|| data.map(|p| p.join("Uno")))
        .ok_or("Set HOME or M1A_HOME. See Tools → Simulator setup.")?;
    if !path.is_absolute() || path.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("Use an absolute tool folder without traversal. Check M1A_HOME and XDG_DATA_HOME.".into());
    }
    Ok(path)
}

pub fn tools() -> Result<PathBuf> {
    resolve(env::var_os("M1A_HOME").map(Into::into), data_dir())
}

fn inspect(path: &Path) -> Result<Simulator> {
    if !path.try_exists()? {
        return Err("Install the tools to build and run Uno sketches.".into());
    }
    if !path.join("ready").is_file() {
        return Err("Incomplete Uno installation. Keep this folder intact and select a fresh M1A_HOME.".into());
    }
    let support = simulator(path).map_err(|e| {
        format!("Cannot verify the Uno simulator. {e}. Check folder permissions or choose a fresh M1A_HOME.")
    })?;
    for name in ["arduino-cli", "observe", "data/package_index.json"] {
        if !path.join(name).is_file() {
            return Err(format!("Missing {name}. Select an existing Uno installation or install into a fresh folder. Keep the original folder intact.").into());
        }
    }
    Ok(support)
}

pub struct Status {
    support: Option<Simulator>,
    book: String,
    root: Option<PathBuf>,
    detail: String,
    action: Option<Action>,
    observer_update: bool,
    job: Option<Job>,
    feedback: String,
    details_open: bool,
    copied: bool,
    offline: bool,
    folder: String,
    pending: Option<crate::folder::Request>,
}

impl Status {
    pub fn new(book: &Book) -> Self {
        let mut status = Self::inspect(tools());
        status.book = book.location().map(|p| p.display().to_string()).unwrap_or_else(|e| e.to_string());
        status
    }

    pub(super) fn inspect(root: Result<PathBuf>) -> Self {
        let check = root.as_ref().map_err(|e| e.to_string()).and_then(|p| inspect(p).map_err(|e| e.to_string()));
        let support = check.as_ref().ok().copied();
        let (detail, action) = match check {
            Ok(Simulator::Current) => (
                "You can use digital, serial and analog inputs. SiFlux checks the tools when you build.".into(),
                None,
            ),
            Ok(Simulator::Wide) => (
                "AVR ready with host sampling. Update the simulator for cycle-stamped logic analysis.".into(),
                Some(Action::Update),
            ),
            Ok(Simulator::UnoSerial) => {
                ("Update the simulator for all AVR boards and extended GPIO.".into(), Some(Action::Update))
            }
            Ok(Simulator::OutputOnly) => {
                ("Update the simulator to send messages from the serial monitor.".into(), Some(Action::Update))
            }
            Ok(Simulator::DigitalOnly) => {
                ("Digital circuits work now. Update to use analog and serial inputs.".into(), Some(Action::Update))
            }
            Ok(Simulator::Missing) => {
                ("The interactive simulator is missing, outdated or damaged.".into(), Some(Action::Update))
            }
            Err(e) => {
                let absent = root
                    .as_ref()
                    .is_ok_and(|p| p.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
                (e, absent.then_some(Action::Install))
            }
        };
        let observer_update = support.is_some()
            && root.as_ref().is_ok_and(|path| embedded_lab::desktop::needs_observer_update(path).unwrap_or(false));
        Self {
            observer_update,
            support,
            book: String::new(),
            root: root.ok(),
            detail,
            action,
            job: None,
            feedback: String::new(),
            details_open: false,
            copied: false,
            offline: false,
            folder: String::new(),
            pending: None,
        }
    }

    pub fn ready(&self, requirement: Requirement) -> bool {
        match requirement {
            Requirement::None | Requirement::Esp => true,
            Requirement::Avr => matches!(self.support, Some(Simulator::Wide | Simulator::Current)),
            Requirement::Digital => {
                matches!(
                    self.support,
                    Some(
                        Simulator::DigitalOnly
                            | Simulator::OutputOnly
                            | Simulator::UnoSerial
                            | Simulator::Wide
                            | Simulator::Current
                    )
                )
            }
            Requirement::Analog => {
                matches!(
                    self.support,
                    Some(Simulator::OutputOnly | Simulator::UnoSerial | Simulator::Wide | Simulator::Current)
                )
            }
        }
    }

    fn refresh(&mut self, result: Result<()>) {
        let mut next = Self::inspect(tools());
        next.book = std::mem::take(&mut self.book);
        next.offline = self.offline;
        next.details_open = self.details_open;
        next.folder = std::mem::take(&mut self.folder);
        next.feedback = match result {
            Ok(())
                if next.support == Some(Simulator::Current)
                    || (self.observer_update && !next.observer_update && next.support.is_some()) =>
            {
                "Setup complete. Close this window and press F5 to run.".into()
            }
            Ok(()) => "Setup finished but the simulator check failed.".into(),
            Err(e) => e.to_string(),
        };
        *self = next;
    }

    pub fn show(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(514.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let (header, _) = ui.allocate_exact_size(vec2(514., 42.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(header, CornerRadius { nw: 3, ne: 3, ..Default::default() }, rgb(0x1e1f22));
        p.hline(header.x_range(), header.bottom() - 0.5, SEP);
        let stroke = Stroke::new(1.4_f32, MUTED);
        for (x, y) in [(6., -4.), (12., 4.)] {
            let c = header.left_center() + vec2(16., y);
            p.line_segment([c + vec2(1., 0.), c + vec2(17., 0.)], stroke);
            p.circle(c + vec2(x, 0.), 2.2, rgb(0x1e1f22), stroke);
        }
        text(p, header.left_center() + vec2(44., 0.), Align2::LEFT_CENTER, "Simulator setup", 14., INK);
        let height = (ui.ctx().content_rect().height() - 150.).max(120.);
        let busy = ui
            .scope(|ui| {
                ui.set_max_height(height);
                ScrollArea::vertical()
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        Frame::NONE
                            .inner_margin(16)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 8.;
                                self.body(ui)
                            })
                            .inner
                    })
                    .inner
            })
            .inner;
        if busy {
            return true;
        }
        ui.painter().hline(ui.max_rect().x_range(), ui.next_widget_position().y, SEP);
        Frame::NONE
            .inner_margin(Margin::symmetric(16, 11))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.footer(ui)).inner
                })
                .inner
            })
            .inner
    }

    fn selected_folder(&mut self, selection: crate::folder::Selection) {
        self.pending = None;
        match selection {
            Ok(Some(path)) => match path.into_os_string().into_string() {
                Ok(path) => {
                    self.folder = path;
                    self.feedback.clear();
                }
                Err(_) => self.feedback = "Choose a folder with a UTF-8 path.".into(),
            },
            Ok(None) => {}
            Err(message) => self.feedback = message.into(),
        }
    }

    // While the portal or installer is active, only its cancel control is available.
    fn body(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(ui.available_width().min(482.));
        if let Some(request) = &self.pending {
            match request.result.try_recv() {
                Ok(selection) => self.selected_folder(selection),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.label("Choose the folder containing your downloaded archives.");
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        self.selected_folder(Ok(None));
                        ui.ctx().request_repaint();
                    }
                    return true;
                }
                Err(_) => self.selected_folder(Err("Folder chooser stopped unexpectedly.")),
            }
        }
        if let Some(job) = &mut self.job {
            match job.poll() {
                Ok(false) => {
                    ui.spinner();
                    ui.label(job.message());
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    if ui.button("Cancel setup").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        job.cancel();
                    }
                    return true;
                }
                result => self.refresh(result.map(|_| ())),
            }
        }
        let title = match self.action {
            Some(Action::Install) => "Set up your Uno simulator",
            Some(Action::Update) => "Update your simulator",
            _ if self.observer_update => "Add AVR sketch support",
            None if self.support.is_some() => "Your simulator is ready.",
            _ => "Simulator setup needs attention",
        };
        ui.label(RichText::new(title).size(14.).color(INK));
        ui.add(Label::new(RichText::new(&self.detail).color(MUTED)).wrap());
        if self.observer_update {
            ui.colored_label(
                MUTED,
                "Install the AVR sketch simulator for all AVR boards, including Leonardo and Micro.",
            );
        }
        let fresh = self.action == Some(Action::Install);
        let available = self.action.is_some() || self.observer_update;
        if available {
            ui.add_space(5.);
            self.source_switch(ui);
            ui.add_space(4.);
            let hint = if self.offline {
                if self.folder_row(ui) {
                    return true;
                }
                if fresh {
                    "Choose the folder with the downloaded archives. No downloads."
                } else {
                    "Choose the folder with simavr-1.7.tar.gz. No downloads."
                }
            } else if fresh {
                "SiFlux may download 78 MB from Arduino and GitHub."
            } else {
                "SiFlux may download 3.3 MB from GitHub."
            };
            ui.label(RichText::new(hint).size(12.).color(MUTED));
        }
        if !self.feedback.is_empty() {
            ui.add(Label::new(&self.feedback).wrap());
        }
        ui.horizontal(|ui| {
            let arrow = if self.details_open { "⌄" } else { "›" };
            let toggle = Button::new(RichText::new("Setup details").size(12.).color(MUTED))
                .right_text(arrow)
                .corner_radius(2);
            if ui.add(toggle).clicked() {
                self.details_open = !self.details_open;
            }
            if available && self.offline {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            Button::new(
                                RichText::new(if self.copied { "List copied" } else { "Copy download list" })
                                    .size(12.)
                                    .color(INK),
                            )
                            .corner_radius(2),
                        )
                        .clicked()
                    {
                        let list = include_str!("../../tools/uno-offline.txt");
                        ui.ctx().copy_text(
                            if fresh { list } else { list.split("\n\n").next().unwrap_or_default() }.to_owned(),
                        );
                        self.copied = true;
                    }
                });
            }
        });
        if self.details_open {
            if available {
                ui.label(if fresh {
                    "SiFlux installs Arduino tools and builds the simulator from simavr source."
                } else {
                    "SiFlux builds a new simulator alongside the original. Your projects stay in place."
                });
                if self.offline {
                    ui.label("Keep the archives compressed. SiFlux checks their SHA-256 hashes before use.");
                }
                ui.label("Requires Python 3.12+, a C compiler and util-linux with user namespaces.");
            }
            ui.label("Your projects");
            ui.add(Label::new(&self.book).wrap().selectable(true));
            ui.colored_label(MUTED, "Use File → Open → Other folder… to copy a project from somewhere else.");
            if let Some(root) = &self.root {
                ui.label("Simulator tools");
                ui.add(Label::new(root.display().to_string()).wrap().selectable(true));
            }
        }
        false
    }

    fn source_switch(&mut self, ui: &mut Ui) {
        Frame::NONE.fill(crate::theme::PAPER).stroke(SEP).inner_margin(3).corner_radius(2).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                let width = (ui.available_width() - 2.) / 2.;
                for (offline, label) in [(false, "Online"), (true, "Local files")] {
                    let active = self.offline == offline;
                    let button = Button::new(RichText::new(label).color(if active { INK } else { MUTED }))
                        .selected(active)
                        .corner_radius(2);
                    let button = if active { button.fill(rgb(0x343539)) } else { button };
                    if ui.add_sized([width, 30.], button).clicked() && !active {
                        self.offline = offline;
                        self.copied = false;
                        self.feedback.clear();
                    }
                }
            });
        });
    }

    fn folder_row(&mut self, ui: &mut Ui) -> bool {
        let browse = ui
            .horizontal(|ui| {
                let width = ui.available_width() - 112.;
                if ui
                    .add_sized(
                        [width, 32.],
                        TextEdit::singleline(&mut self.folder)
                            .hint_text("Select a folder or paste its path")
                            .margin(Margin::symmetric(8, 7))
                            .char_limit(4096),
                    )
                    .changed()
                {
                    self.feedback.clear();
                }
                let button = App::dialog_button(ui, "   Browse…", 104., false, INK);
                let at = |x, y| button.rect.left_center() + vec2(x, y);
                let stroke = Stroke::new(1.3_f32, MUTED);
                ui.painter().add(Shape::closed_line(
                    vec![at(10., -5.), at(15., -5.), at(17., -3.), at(24., -3.), at(24., 6.), at(10., 6.)],
                    stroke,
                ));
                ui.painter().line_segment([at(10., 0.), at(24., 0.)], stroke);
                button.clicked()
            })
            .inner;
        if browse {
            match crate::folder::choose(ui.ctx().clone(), "Choose the folder containing simulator archives") {
                Ok(request) => self.pending = Some(request),
                Err(e) => self.feedback = format!("Cannot open folder chooser. {e}"),
            }
            ui.ctx().request_repaint();
        }
        browse
    }

    fn footer(&mut self, ui: &mut Ui) -> bool {
        let offline = self.offline.then(|| Path::new(&self.folder));
        let enabled = !self.offline || !self.folder.trim().is_empty();
        let actions = [self.action, self.observer_update.then_some(Action::Observer)];
        for action in actions.into_iter().flatten() {
            let (label, width) = match action {
                Action::Install => ("Install Uno tools", 155.),
                Action::Update => ("Update simulator", 148.),
                Action::Observer => ("Install AVR sketch simulator", 238.),
            };
            let primary = self.action == Some(action) || self.action.is_none();
            let clicked = ui
                .add_enabled_ui(enabled, |ui| App::dialog_button(ui, label, width, primary, INK).clicked())
                .inner;
            if clicked && let Some(root) = &self.root {
                if offline.is_some_and(|p| {
                    !p.is_absolute() || p.components().any(|c| c == std::path::Component::ParentDir)
                }) {
                    self.feedback = "Enter an absolute folder path without ..".into();
                } else {
                    match Job::start(root, action, offline) {
                        Ok(job) => self.job = Some(job),
                        Err(e) => self.feedback = format!("Cannot start setup. {e}"),
                    }
                }
                ui.ctx().request_repaint();
                return true;
            }
        }
        !App::dialog_button(ui, "Close", 65., false, MUTED).clicked() && !ui.input(|i| i.key_pressed(Key::Escape))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choosing_archives_does_not_start_setup() {
        let mut status = Status::inspect(Err("No installation".into()));
        status.selected_folder(Ok(Some("/media/USB µ".into())));
        assert_eq!(status.folder, "/media/USB µ");
        status.selected_folder(Ok(None));
        assert_eq!(status.folder, "/media/USB µ");
        status.selected_folder(Err("Chooser unavailable"));
        assert_eq!(status.feedback, "Chooser unavailable");
        assert_eq!(status.folder, "/media/USB µ");
        assert!(status.job.is_none());
    }

    #[test]
    fn installer_paths_and_overrides() {
        let home = Some(PathBuf::from("/home/demo"));
        assert_eq!(
            resolve(None, data_path(None, home.clone())).unwrap(),
            Path::new("/home/demo/.local/share/SiFlux/Uno")
        );
        let data = data_path(Some("/data µ".into()), home);
        assert_eq!(resolve(None, data.clone()).unwrap(), Path::new("/data µ/SiFlux/Uno"));
        assert_eq!(resolve(Some("/custom".into()), data.clone()).unwrap(), Path::new("/custom"));
        for invalid in ["", "relative", "/tmp/../tools"] {
            assert!(resolve(Some(invalid.into()), data.clone()).is_err());
        }
        assert!(resolve(None, None).is_err());
    }
}
