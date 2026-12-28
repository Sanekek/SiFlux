//! Saves the program that a build made for an added board. SiFlux itself can only upload to some of them, but many
//! others show a drive that takes the file.
use super::ports::{HeaderIcon, action_button, modal_footer, modal_header};
use crate::{
    App, Dialog, Result,
    libraries::catalog::net::Job,
    project::{After, Snapshot, folder},
    theme::{AMBER, INK, MUTED},
};
use eframe::egui::*;
use embedded_lab::desktop::ProgramFile;
use std::{
    fs::OpenOptions,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc::TryRecvError},
};

const WIDTH: f32 = 470.;

pub struct Saving {
    files: Arc<Vec<ProgramFile>>,
    /// The name of the sketch.
    name: String,
    chosen: usize,
    request: Option<folder::Request>,
    /// Where a file with this name is already.
    taken: Option<PathBuf>,
    job: Option<Job<PathBuf>>,
    error: String,
}

/// What the user can do with a kind of file.
fn hint(kind: &str) -> &'static str {
    match kind {
        "uf2" => "Copy it to the drive that the board shows",
        "merged.bin" => "Everything that the chip needs in one file",
        _ if kind.contains("with_bootloader") => "With the bootloader, for a programmer",
        _ => "For the upload tool of the board's makers",
    }
}

fn bytes(size: usize) -> String {
    if size < 1000 { format!("{size} B") } else { format!("{} kB", size / 1000) }
}

/// Writes the file straight to its place, because boards that show a drive only take a file like that.
fn write(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true);
    match path.symlink_metadata() {
        Ok(found) if replace && found.is_file() => options.truncate(true),
        Ok(_) if replace => return Err("This name belongs to something that is not a file.".into()),
        _ => options.create_new(true),
    };
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    match file.sync_all() {
        // The drive of a board goes away as soon as it has everything.
        Err(e) if path.parent().is_some_and(Path::exists) => Err(e.into()),
        _ => Ok(()),
    }
}

impl App {
    /// Offers the program of the last build, or builds first.
    pub(crate) fn ask_program(&mut self, ctx: &Context) {
        if self.monitor.busy() || self.upload_busy() || !self.agent.ready() || !self.finish_fields() {
            return;
        }
        if self.monitor.program.is_empty() || self.monitor.source.is_none() || self.stale() {
            let snapshot = self.project.snapshot(self.board(), false);
            self.begin_snapshot(ctx, snapshot.map(|snapshot| Snapshot { after: After::Save, ..snapshot }));
        } else {
            self.show_program();
        }
    }

    pub(crate) fn show_program(&mut self) {
        let saving = Saving::new(self.monitor.program.clone(), self.project.name.clone());
        self.dialog = Some(Dialog::Program(Box::new(saving)));
    }

    /// Whether SiFlux cannot upload to the board, so that the user has to bring the file there.
    pub(crate) fn saves_program(&self) -> bool {
        !self.board().uploads()
    }
}

impl Saving {
    pub fn new(files: Arc<Vec<ProgramFile>>, name: String) -> Self {
        Self { files, name, chosen: 0, request: None, taken: None, job: None, error: String::new() }
    }

    fn save(&mut self, ctx: &Context, path: PathBuf, replace: bool) {
        self.taken = None;
        let (files, chosen) = (self.files.clone(), self.chosen);
        self.job = Some(Job::start(ctx, move |_| {
            write(&path, &files[chosen].bytes, replace)?;
            Ok(path)
        }));
    }

    fn folder_chosen(&mut self, ctx: &Context, selection: folder::Selection) {
        self.request = None;
        match selection {
            Ok(Some(folder)) => {
                let path = folder.join(format!("{}.{}", self.name, self.files[self.chosen].kind));
                match path.symlink_metadata() {
                    Err(e) if e.kind() == ErrorKind::NotFound => self.save(ctx, path, false),
                    _ => self.taken = Some(path),
                }
            }
            Ok(None) => {}
            Err(e) => self.error = e.into(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let ctx = ui.ctx().clone();
        match self.request.as_ref().map(|request| request.result.try_recv()) {
            Some(Ok(selection)) => self.folder_chosen(&ctx, selection),
            Some(Err(TryRecvError::Disconnected)) => {
                self.folder_chosen(&ctx, Err("The folder chooser stopped unexpectedly."));
            }
            _ => {}
        }
        if self.job.as_ref().is_some_and(Job::is_finished)
            && let Some(job) = self.job.take()
        {
            match job.finish() {
                Ok(path) => {
                    app.notice = format!("Saved {}", path.display());
                    return false;
                }
                Err(e) => self.error = format!("Cannot save the file. {e}"),
            }
        }
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let busy = self.request.is_some() || self.job.is_some();
        let (_, closed) = modal_header(ui, WIDTH, "Save program", Some(&self.name), HeaderIcon::Upload, !busy);
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        if self.request.is_some() || self.job.is_some() {
            let waiting = self.request.is_some();
            Frame::NONE.inner_margin(Margin::symmetric(16, 16)).show(ui, |ui| {
                ui.set_width(WIDTH - 32.);
                ui.label(if waiting { "Choose where to save the file." } else { "Saving…" });
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            if waiting {
                let cancelled = modal_footer(ui, WIDTH, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        action_button(ui, "Cancel", false, true).clicked()
                    })
                    .inner
                });
                if cancelled || escape {
                    self.request = None;
                }
            }
            return true;
        }
        if let Some(path) = self.taken.clone() {
            Frame::NONE.inner_margin(Margin::symmetric(16, 16)).show(ui, |ui| {
                ui.set_width(WIDTH - 32.);
                ui.add(Label::new(format!("{} already exists. Replace it?", path.display())).wrap());
            });
            let (replace, back) = modal_footer(ui, WIDTH, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let replace = action_button(ui, "Replace", true, true).clicked();
                    let back = action_button(ui, "Back", false, true).clicked();
                    (replace, back)
                })
                .inner
            });
            if closed {
                return false;
            }
            if replace {
                self.save(&ctx, path, true);
            } else if back || escape {
                self.taken = None;
            }
            return true;
        }
        Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(WIDTH - 32.);
            ui.spacing_mut().item_spacing.y = 9.;
            let note = if app.saves_program() {
                "SiFlux cannot upload to this board with its settings. Save the program and put it on the board yourself."
            } else {
                "Upload puts the program on the board. These files are for a programmer or another tool."
            };
            ui.add(Label::new(RichText::new(note).size(12.).color(MUTED)).wrap());
            for (at, file) in self.files.iter().enumerate() {
                let label = format!(".{} · {}", file.kind, bytes(file.bytes.len()));
                if ui.radio(self.chosen == at, RichText::new(label).color(INK)).clicked() {
                    self.chosen = at;
                }
                ui.indent(at, |ui| ui.label(RichText::new(hint(&file.kind)).size(12.).color(MUTED)));
            }
            if !self.error.is_empty() {
                ui.add(Label::new(RichText::new(&self.error).color(AMBER)).wrap());
            }
        });
        let (save, close) = modal_footer(ui, WIDTH, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let save = action_button(ui, "Save to folder…", true, true).clicked();
                let close = action_button(ui, "Close", false, true).clicked();
                (save, close)
            })
            .inner
        });
        if save {
            self.error.clear();
            match folder::choose(ctx.clone(), "Choose where to save the program") {
                Ok(request) => self.request = Some(request),
                Err(e) => self.error = format!("Cannot open the folder chooser. {e}"),
            }
        }
        !closed && !close && !escape
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Fixture;
    use std::fs;

    #[test]
    fn a_program_goes_straight_to_its_place() {
        let folder = Fixture::new();
        let path = folder.path().join("a µ.uf2");
        write(&path, b"one two", false).unwrap();
        // It only replaces what the user agreed to.
        assert!(write(&path, b"x", false).is_err() && fs::read(&path).unwrap() == b"one two");
        write(&path, b"three", true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"three");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        assert!(write(folder.path(), b"x", true).unwrap_err().to_string().contains("not a file"));
        #[cfg(unix)]
        {
            let link = folder.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(write(&link, b"x", true).is_err() && write(&link, b"x", false).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"three");
        }
        assert!(write(&folder.path().join("missing/a.hex"), b"x", false).is_err());
    }

    #[test]
    fn a_file_that_is_there_needs_an_answer() {
        let folder = Fixture::new();
        let files = vec![
            ProgramFile { kind: "uf2".into(), bytes: b"new".into() },
            ProgramFile { kind: "bin".into(), bytes: b"raw".into() },
        ];
        let mut saving = Saving::new(files.into(), "My Sketch".into());
        let ctx = Context::default();
        let saved = |saving: &mut Saving| saving.job.take().map(|job| job.finish().unwrap());
        let choose = || Ok(Some(folder.path().to_owned()));
        saving.folder_chosen(&ctx, choose());
        let path = folder.path().join("My Sketch.uf2");
        assert_eq!(saved(&mut saving), Some(path.clone()));
        saving.folder_chosen(&ctx, choose());
        assert!(saving.job.is_none() && saving.taken.as_ref() == Some(&path));
        saving.taken = None;
        saving.chosen = 1;
        saving.folder_chosen(&ctx, choose());
        assert_eq!(fs::read(saved(&mut saving).unwrap()).unwrap(), b"raw");
        saving.folder_chosen(&ctx, Ok(None));
        assert!(saving.job.is_none() && saving.error.is_empty());
        saving.folder_chosen(&ctx, Err("No chooser"));
        assert_eq!(saving.error, "No chooser");
    }
}
