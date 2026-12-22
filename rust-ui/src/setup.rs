#[cfg_attr(not(target_os = "linux"), path = "setup/installer/unavailable.rs")]
mod installer;
use installer::Job;

use crate::{
    Book, Result,
    theme::{HEADER, INK, MUTED, SEP, dialog_button, dialog_header, rgb, text},
};
use eframe::egui::*;
use std::{
    env,
    path::{Path, PathBuf},
};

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
        .ok_or("Set HOME or SIFLUX_TOOLS. See Tools → Compiler setup.")?;
    if !path.is_absolute() || path.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("Use an absolute tool folder without traversal. Check SIFLUX_TOOLS and XDG_DATA_HOME.".into());
    }
    Ok(path)
}

/// The folder with compilers and simulators. Everything that builds or simulates asks for it first.
pub fn tools() -> Result<PathBuf> {
    embedded_lab::platform::linux_only("Building and simulating")
        .map_err(|e| format!("{e} Editing, wiring and libraries work here."))?;
    resolve(env::var_os("SIFLUX_TOOLS").map(Into::into), data_dir())
}

/// Say what is missing for a build. The engine checks the tools themselves.
fn inspect(path: &Path) -> Result<()> {
    if !path.try_exists()? {
        return Err("SiFlux needs the Arduino compiler to build sketches and run them in the simulator.".into());
    }
    for name in ["ready", "arduino-cli", "data/package_index.json"] {
        if !path.join(name).is_file() {
            return Err(format!(
                "The compiler installation is incomplete: {name} is missing. Move {} away, then install again.",
                path.display()
            )
            .into());
        }
    }
    Ok(())
}

pub struct Status {
    ready: bool,
    book: String,
    root: Option<PathBuf>,
    detail: String,
    /// Nothing is there yet, so an installation can start.
    absent: bool,
    job: Option<Job>,
    feedback: String,
    details_open: bool,
    copied: bool,
    offline: bool,
    folder: String,
    pending: Option<crate::project::folder::Request>,
}

impl Status {
    pub fn new(book: &Book) -> Self {
        let mut status = Self::inspect(tools());
        status.book = book.location().map(|p| p.display().to_string()).unwrap_or_else(|e| e.to_string());
        status
    }

    pub(super) fn inspect(root: Result<PathBuf>) -> Self {
        let check = root.as_ref().map_err(|e| e.to_string()).and_then(|p| inspect(p).map_err(|e| e.to_string()));
        let absent = root
            .as_ref()
            .is_ok_and(|p| p.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        let ready = check.is_ok();
        let detail = check.err().unwrap_or_else(|| {
            "You can build sketches for Arduino AVR boards and run them. SiFlux checks the tools on every build."
                .into()
        });
        Self {
            ready,
            book: String::new(),
            root: root.ok(),
            detail,
            absent,
            job: None,
            feedback: String::new(),
            details_open: false,
            copied: false,
            offline: false,
            folder: String::new(),
            pending: None,
        }
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    fn refresh(&mut self, result: Result<()>) {
        let mut next = Self::inspect(tools());
        next.book = std::mem::take(&mut self.book);
        next.offline = self.offline;
        next.details_open = self.details_open;
        next.folder = std::mem::take(&mut self.folder);
        next.feedback = match result {
            Ok(()) if next.ready => "Setup complete. Close this window and press F5 to run.".into(),
            Ok(()) => "Setup finished, but the tools are incomplete.".into(),
            Err(e) => e.to_string(),
        };
        *self = next;
    }

    pub fn show(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(514.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, 514., 42.);
        let p = ui.painter();
        let stroke = Stroke::new(1.4_f32, MUTED);
        for (x, y) in [(6., -4.), (12., 4.)] {
            let c = header.left_center() + vec2(16., y);
            p.line_segment([c + vec2(1., 0.), c + vec2(17., 0.)], stroke);
            p.circle(c + vec2(x, 0.), 2.2, HEADER, stroke);
        }
        text(p, header.left_center() + vec2(44., 0.), Align2::LEFT_CENTER, "Compiler setup", 14., INK);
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

    fn selected_folder(&mut self, selection: crate::project::folder::Selection) {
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
        let title = if self.absent {
            "Set up the Arduino compiler"
        } else if self.ready {
            "The Arduino compiler is ready."
        } else if cfg!(not(target_os = "linux")) {
            "Builds are not available here yet"
        } else {
            "Compiler setup needs attention"
        };
        ui.label(RichText::new(title).size(14.).color(INK));
        ui.add(Label::new(RichText::new(&self.detail).color(MUTED)).wrap());
        if self.absent {
            ui.add_space(5.);
            self.source_switch(ui);
            ui.add_space(4.);
            let hint = if self.offline {
                if self.folder_row(ui) {
                    return true;
                }
                "Choose the folder with the downloaded archives. No downloads."
            } else {
                "SiFlux may download 75 MB from Arduino."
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
            if self.absent && self.offline {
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
                        ui.ctx().copy_text(include_str!("../../tools/uno-offline.txt").to_owned());
                        self.copied = true;
                    }
                });
            }
        });
        if self.details_open {
            if self.absent {
                ui.label(
                    "SiFlux installs Arduino CLI, the AVR compiler and the Arduino core in a private folder.",
                );
                if self.offline {
                    ui.label("Keep the archives compressed. SiFlux checks their SHA-256 hashes before use.");
                }
                ui.label("Requires Python 3.12+ and util-linux with user namespaces.");
            }
            ui.label("Your projects");
            ui.add(Label::new(&self.book).wrap().selectable(true));
            ui.colored_label(MUTED, "Use File → Open → Other folder… to copy a project from somewhere else.");
            if let Some(root) = &self.root {
                ui.label("Tool folder");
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
                let button = dialog_button(ui, "   Browse…", 104., false, INK);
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
            match crate::project::folder::choose(
                ui.ctx().clone(),
                "Choose the folder with the downloaded archives",
            ) {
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
        if self.absent {
            let clicked = ui
                .add_enabled_ui(enabled, |ui| dialog_button(ui, "Install compiler", 145., true, INK).clicked())
                .inner;
            if clicked && let Some(root) = &self.root {
                if offline.is_some_and(|p| {
                    !p.is_absolute() || p.components().any(|c| c == std::path::Component::ParentDir)
                }) {
                    self.feedback = "Enter an absolute folder path without ..".into();
                } else {
                    match Job::start(root, offline) {
                        Ok(job) => self.job = Some(job),
                        Err(e) => self.feedback = format!("Cannot start setup. {e}"),
                    }
                }
                ui.ctx().request_repaint();
                return true;
            }
        }
        !dialog_button(ui, "Close", 65., false, MUTED).clicked() && !ui.input(|i| i.key_pressed(Key::Escape))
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

    #[cfg(target_os = "linux")]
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
