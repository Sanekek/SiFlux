mod installer;
use crate::{Book, Result};
use embedded_lab::desktop::{Requirement, Simulator, simulator};
use installer::Job;

use eframe::egui::{Key, Ui};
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
        .ok_or("Set HOME or M1A_HOME. See Tools → Setup and folders.")?;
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
        return Err("Uno tools are missing. Install them to build and run sketches.".into());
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
                "Simulator ready for AVR digital, serial and analog inputs. Full toolchain checks run at build time.".into(),
                None,
            ),
            Ok(Simulator::Wide)=>("AVR ready with host sampling. Update the simulator for cycle-stamped logic analysis.".into(), Some(Action::Update)),
            Ok(Simulator::UnoSerial)=>("Update the simulator for all AVR boards and extended GPIO.".into(),Some(Action::Update)),
            Ok(Simulator::OutputOnly) => (
                "Update the simulator to send messages from the serial monitor.".into(),
                Some(Action::Update),
            ),
            Ok(Simulator::DigitalOnly) => (
                "This simulator supports digital circuits only. Update it to run sketches with analog or serial inputs."
                    .into(),
                Some(Action::Update),
            ),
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
        ui.spacing_mut().item_spacing.y = 9.;
        ui.heading("Setup and folders");
        ui.strong("Sketchbook");
        ui.monospace(&self.book);
        ui.label("Missing sketches? Use File → Open to bring in a copy from another folder. SIFLUX_HOME selects your sketchbook at launch.");
        ui.separator();
        ui.strong(if env::var_os("M1A_HOME").is_some() {
            "Uno tools · M1A_HOME override"
        } else {
            "Uno tools · default location"
        });
        if let Some(root) = &self.root {
            ui.monospace(root.display().to_string());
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
        ui.label(&self.detail);
        let actions = [self.action, self.observer_update.then_some(Action::Observer)];
        for action in actions.into_iter().flatten() {
            let Some(root) = &self.root else { break };
            let label = match action {
                Action::Install => {
                    ui.label("May download 78 MB from Arduino and GitHub. Builds the simulator and installs the pinned Arduino tools here.");
                    "Install Uno tools"
                }
                Action::Observer => {
                    ui.label("The updated observer supports all AVR sketch profiles, including Leonardo and Micro. May download 3.3 MB of simavr source from GitHub. Existing tools stay in place.");
                    "Install AVR sketch simulator"
                }
                Action::Update => {
                    ui.label("May download 3.3 MB of simavr source from GitHub. Builds a new worker alongside the original. Existing tools and sketches stay in place.");
                    "Update simulator"
                }
            };
            ui.label("Requires Python 3.12+, a C compiler and util-linux with user namespaces.");
            if ui.button(label).clicked() {
                match Job::start(root, action) {
                    Ok(job) => {
                        self.job = Some(job);
                        ui.ctx().request_repaint();
                        return true;
                    }
                    Err(e) => self.feedback = format!("Cannot start /usr/bin/python3. {e}"),
                }
            }
        }
        if !self.feedback.is_empty() {
            ui.strong(&self.feedback);
        }
        ui.label("To use tools elsewhere, set M1A_HOME to the folder containing arduino-cli and ready before launch. Unset it to use the default.");
        ui.label("You can edit and try Tools → Replay 1 Hz without installing tools.");
        !ui.button("Done").clicked() && !ui.input(|i| i.key_pressed(Key::Escape))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
