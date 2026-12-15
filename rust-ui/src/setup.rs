use crate::{Book, Result};
use eframe::egui::{Key, Ui};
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
    data_path(
        env::var_os("XDG_DATA_HOME").map(Into::into),
        env::var_os("HOME").map(Into::into),
    )
}

fn resolve(custom: Option<PathBuf>, data: Option<PathBuf>) -> Result<PathBuf> {
    let path = custom
        .or_else(|| data.map(|p| p.join("Uno")))
        .ok_or("Set HOME or M1A_HOME. See Tools → Setup and folders.")?;
    if !path.is_absolute()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(
            "Use an absolute tool folder without traversal. Check M1A_HOME and XDG_DATA_HOME."
                .into(),
        );
    }
    Ok(path)
}

pub fn tools() -> Result<PathBuf> {
    resolve(env::var_os("M1A_HOME").map(Into::into), data_dir())
}

fn inspect(path: &Path) -> Result<()> {
    if !path.try_exists()? {
        return Err(
            "No installation here. To install from the repository root, run the command below. It may download about 78 MB from Arduino and GitHub.".into(),
        );
    }
    if path.canonicalize()? != path {
        return Err("Choose a folder without symbolic links.".into());
    }
    use std::os::unix::fs::MetadataExt;
    let meta = path.metadata()?;
    // SAFETY: geteuid has no arguments or preconditions.
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err("Choose a private Uno directory owned by your account (mode 0700).".into());
    }
    for name in ["ready", "arduino-cli", "observe", "data/package_index.json"] {
        if !path.join(name).is_file() {
            return Err(format!("Missing {name}. Select an existing Uno installation or install into a fresh folder. Keep the original folder intact.").into());
        }
    }
    Ok(())
}

pub struct Status {
    pub found: bool,
    book: String,
    path: String,
    detail: String,
    install: bool,
}

impl Status {
    pub fn new(book: &Book) -> Self {
        let root = tools();
        let check = root
            .as_ref()
            .map_err(|e| e.to_string())
            .and_then(|p| inspect(p).map_err(|e| e.to_string()));
        Self {
            found: check.is_ok(),
            detail: check
                .map(|_| "Uno files found. Full checks run when you build.".to_string())
                .unwrap_or_else(|e| e),
            book: book
                .location()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|e| e.to_string()),
            install: root.as_ref().is_ok_and(|p| {
                p.symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            }),
            path: root.map(|p| p.display().to_string()).unwrap_or_default(),
        }
    }
    pub fn show(&self, ui: &mut Ui) -> bool {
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
        ui.monospace(&self.path);
        ui.label(&self.detail);
        if self.install {
            let cmd = "python3 tools/provision.py --desktop-install";
            ui.monospace(cmd);
            if ui.button("Copy install command").clicked() {
                ui.ctx().copy_text(cmd.into());
            }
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
        assert_eq!(
            resolve(None, data.clone()).unwrap(),
            Path::new("/data µ/SiFlux/Uno")
        );
        assert_eq!(
            resolve(Some("/custom".into()), data.clone()).unwrap(),
            Path::new("/custom")
        );
        for invalid in ["", "relative", "/tmp/../tools"] {
            assert!(resolve(Some(invalid.into()), data.clone()).is_err());
        }
        assert!(resolve(None, None).is_err());
    }
}
