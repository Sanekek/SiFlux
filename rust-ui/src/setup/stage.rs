//! Puts a folder together out of sight, and takes one away. A folder gets its final name once it is complete,
//! and every archive must match its checksum.
mod checksum;

use super::{inspect, size};
use crate::{Result, http::stopped, libraries::catalog::net::Transfer};
pub use checksum::Checksum;
use eframe::egui::{ProgressBar, Ui};
use embedded_lab::platform::{self, Dir};
use std::{
    fs::{self, File},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const STAGE: &str = ".siflux-setup";
/// Starts the name of a folder that a newer version replaces, until that has its place.
const OLD: &str = ".siflux-old+";
/// The archive that is being unpacked, in the stage.
const ARCHIVE: &str = ".archive";
/// Tools of Arduino CLI itself, which it wants beside every compiler.
const BUILTIN: &str = "data/packages/builtin";
/// Virus scanners look at every new file, which blocks changes to it and to the folders above it.
const SCAN: Duration = Duration::from_secs(60);

/// What a job and its window tell each other.
#[derive(Default)]
pub struct Shared {
    pub transfer: Transfer,
    /// Bytes to download in all.
    pub size: AtomicU64,
    message: Mutex<String>,
}

impl Shared {
    pub fn say(&self, message: String) {
        if let Ok(mut slot) = self.message.lock() {
            *slot = message;
        }
    }

    pub fn cancel(&self) {
        self.transfer.stop.store(true, Ordering::Relaxed);
    }

    pub fn check(&self) -> Result<()> {
        if self.transfer.stop.load(Ordering::Relaxed) { Err(stopped().into()) } else { Ok(()) }
    }
}

/// Says what went wrong, unless the user stopped it.
pub fn because(what: &str, e: Box<dyn std::error::Error>) -> Box<dyn std::error::Error> {
    if e.to_string() == "Stopped" { e } else { format!("{what} {e}").into() }
}

/// An archive as a list describes it.
pub struct Expected<'a> {
    pub name: &'a str,
    pub size: u64,
    pub checksum: &'a Checksum,
}

/// The folder under construction or on its way out. Dropping it removes what is left of it.
pub struct Stage<'a>(&'a Dir);

impl<'a> Stage<'a> {
    /// A new one. Clears what a crash left.
    pub fn new(parent: &'a Dir) -> Result<Self> {
        let stage = Self(parent);
        stage.clear()?;
        platform::create_dir(&stage.path())?;
        Ok(stage)
    }

    pub fn path(&self) -> PathBuf {
        self.0.join(STAGE)
    }

    /// Joins a `/`-separated relative path onto the stage directory using native separators
    /// so Windows `\\?\` verbatim paths stay valid past 260 characters.
    pub fn join_rel(&self, rel: &str) -> PathBuf {
        rel.split('/').filter(|part| !part.is_empty()).fold(self.path(), |path, part| path.join(part))
    }

    fn clear(&self) -> io::Result<()> {
        let gone = |path| match fs::remove_dir_all(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result,
        };
        gone(self.path())?;
        for item in fs::read_dir(self.0.join(""))? {
            let old = item?.file_name();
            let Some(name) = old.to_str().and_then(|old| old.strip_prefix(OLD)) else { continue };
            if self.0.join(name).symlink_metadata().is_ok() {
                gone(self.0.join(&old))?;
            } else {
                // Better the old version than none.
                self.0.rename_new(&format!("{OLD}{name}"), name)?;
            }
        }
        Ok(())
    }

    /// Bring the tools of Arduino CLI from the folder with the compiler.
    pub fn bring_tools(&self, root: &Path, shared: &Shared) -> Result<()> {
        copy(&root.join(BUILTIN), &self.join_rel(BUILTIN), shared)
            .map_err(|e| because("Cannot copy the tools of the Arduino compiler.", e))
    }

    /// Leaves no packages to choose from, so that Arduino CLI cannot install anything.
    pub fn close_lists(&self) -> Result<()> {
        fs::write(self.join_rel("data/package_index.json"), r#"{"packages":[]}"#)?;
        fs::write(self.join_rel("data/library_index.json"), r#"{"libraries":[]}"#)?;
        Ok(())
    }

    /// Get an archive and check it, then do something with it.
    pub fn receive(
        &self,
        expected: &Expected,
        shared: &Shared,
        get: impl FnOnce(&mut dyn Write) -> Result<()>,
        unpack: impl FnOnce(&File) -> Result<()>,
    ) -> Result<()> {
        shared.check()?;
        let (name, path) = (expected.name, self.path().join(ARCHIVE));
        let mut arrival =
            Arrival { file: platform::create_file(&path)?, sum: expected.checksum.start(), size: 0, shared };
        get(&mut arrival).map_err(|e| cannot_get(name, e))?;
        let Arrival { file, sum, size, .. } = arrival;
        drop(file);
        if size != expected.size || !expected.checksum.fits(sum) {
            return Err(format!("{name} is not the file that SiFlux expects. Download it again.").into());
        }
        shared.say(format!("Unpacking {name}…"));
        unpack(&platform::open_file(&path)?).map_err(|e| because(&format!("Cannot unpack {name}."), e))?;
        patiently(shared, || fs::remove_file(&path))
    }

    /// Give the folder its name. Nothing else can have it.
    pub fn publish(self, name: &str, shared: &Shared) -> Result<()> {
        shared.say("Finishing…".into());
        patiently(shared, || self.0.rename_new(STAGE, name))
    }

    /// Give the folder its name, which an older version of it can have now.
    pub fn replace(self, name: &str, shared: &Shared) -> Result<()> {
        if self.0.join(name).symlink_metadata().is_err() {
            return self.publish(name, shared);
        }
        shared.say("Finishing…".into());
        // Whatever happens in between, the next `clear` brings the old one back.
        patiently(shared, || self.0.rename_new(name, &format!("{OLD}{name}")))?;
        patiently(shared, || self.0.rename_new(STAGE, name))
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

/// An archive on its way to the disk.
struct Arrival<'a> {
    file: File,
    sum: checksum::Running,
    size: u64,
    shared: &'a Shared,
}

impl Write for Arrival<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.shared.transfer.stop.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let n = self.file.write(bytes)?;
        self.sum.update(&bytes[..n]);
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub fn cannot_get(name: &str, e: Box<dyn std::error::Error>) -> Box<dyn std::error::Error> {
    because(&format!("Cannot get {name}."), e)
}

/// Copies a folder that has nothing but folders and files.
fn copy(from: &Path, to: &Path, shared: &Shared) -> Result<()> {
    let entries = fs::read_dir(from)?;
    fs::create_dir_all(to)?;
    for entry in entries {
        shared.check()?;
        let entry = entry?;
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy(&path, &to, shared)?;
        } else if kind.is_file() {
            fs::copy(path, to)?;
        } else {
            return Err(format!("{} is a link.", path.display()).into());
        }
    }
    Ok(())
}

/// Takes the folder with the target for this job, and names the target in it. Only the compiler itself, the
/// `base`, can be the first thing there.
pub fn hold(base: bool, target: &Path) -> Result<(Dir, &str)> {
    let (Some(parent), Some(name)) = (target.parent(), target.file_name().and_then(|n| n.to_str())) else {
        return Err("Choose a new folder for the compiler. Check SIFLUX_TOOLS.".into());
    };
    if !parent.try_exists()? {
        if !base {
            return Err("Install the Arduino compiler first.".into());
        }
        if let Some(above) = parent.parent() {
            fs::create_dir_all(above)?;
        }
        platform::create_dir(parent)?;
    } else if !base {
        // Anything else could be a folder of someone else.
        inspect(parent)?;
    }
    platform::check_unlinked(parent).map_err(|e| format!("Cannot use {}. {e}", parent.display()))?;
    let dir = Dir::open(parent)?;
    if !dir.is_own()? {
        return Err(format!("Other people can change {}. Use a folder of your own.", parent.display()).into());
    }
    Ok((dir, name))
}

pub fn lock(base: bool, dir: &Dir) -> Result<platform::Lock> {
    let busy = if base {
        "Another setup is running. Wait for it to finish."
    } else {
        // Every build and simulation holds the same lock.
        "The compiler is in use by a sketch or another setup. Stop it or wait for it, then try again."
    };
    Ok(dir.try_lock().map_err(|e| format!("{busy} ({e})"))?)
}

/// Fails if something has the place of a new folder.
pub fn check_free(target: &Path) -> Result<()> {
    if target.symlink_metadata().is_ok() {
        return Err(
            format!("{} already exists. SiFlux never replaces it. Move it away first.", target.display()).into()
        );
    }
    Ok(())
}

/// Repeats a step while a virus scanner blocks it.
pub fn patiently(shared: &Shared, mut step: impl FnMut() -> io::Result<()>) -> Result<()> {
    let end = Instant::now() + SCAN;
    loop {
        shared.check()?;
        match step() {
            // Windows denies access, or says that another program has the file.
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32)) && Instant::now() < end => {
                shared.say("Waiting for the virus scanner…".into());
                thread::sleep(Duration::from_millis(500));
            }
            result => return Ok(result?),
        }
    }
}

/// Removes a folder in the tool folder.
pub fn remove(target: &Path, shared: &Shared) -> Result<()> {
    let (dir, name) = hold(false, target)?;
    let _lock = lock(false, &dir)?;
    let found = target.symlink_metadata().map_err(|e| match e.kind() {
        ErrorKind::NotFound => "It is already gone.".into(),
        _ => e.to_string(),
    })?;
    if !found.is_dir() {
        return Err(format!("{} is not a folder from SiFlux. Move it away yourself.", target.display()).into());
    }
    let stage = Stage(&dir);
    stage.clear()?;
    // It is gone at once, even if something interrupts the rest.
    patiently(shared, || dir.rename_new(name, STAGE)).map_err(|e| {
        let what = format!("Cannot remove {}. Close other SiFlux windows, then try again.", target.display());
        because(&what, e)
    })?;
    shared.say("Removing files…".into());
    patiently(shared, || stage.clear())
        .map_err(|e| format!("Some files are left in {}. {e}", stage.path().display()).into())
}

/// Work in the tool folder, on a thread of its own. It knows what goes away, and cannot be cancelled then.
pub struct Job<T> {
    pub removed: Option<T>,
    shared: Arc<Shared>,
    task: Option<JoinHandle<std::result::Result<(), String>>>,
}

impl<T> Job<T> {
    pub fn start(
        message: &str,
        size: u64,
        removed: Option<T>,
        work: impl FnOnce(&Shared) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        let shared = Arc::new(Shared { size: size.into(), ..Shared::default() });
        shared.say(message.into());
        let task = thread::Builder::new().name("siflux-setup".into()).spawn({
            let shared = shared.clone();
            move || work(&shared).map_err(|e| e.to_string())
        })?;
        Ok(Self { removed, shared, task: Some(task) })
    }

    pub fn cancel(&self) {
        self.shared.cancel();
    }

    pub fn message(&self) -> String {
        if self.shared.transfer.lost.load(Ordering::Relaxed) {
            return "The connection was lost. Trying again…".into();
        }
        self.shared.message.lock().map(|m| m.clone()).unwrap_or_default()
    }

    /// Bytes that arrived, and all that it needs.
    pub(super) fn progress(&self) -> [u64; 2] {
        [&self.shared.transfer.received, &self.shared.size].map(|n| n.load(Ordering::Relaxed))
    }

    /// How far it is.
    pub fn show(&self, ui: &mut Ui) {
        let [received, all] = self.progress();
        if received > 0 {
            let label = format!("{} of {}", size(received), size(all));
            ui.add(ProgressBar::new(received as f32 / all.max(1) as f32).corner_radius(2).text(label));
        } else {
            ui.spinner();
        }
        ui.label(self.message());
    }

    /// Whether the job is done.
    pub fn poll(&mut self) -> Result<bool> {
        if !self.task.as_ref().is_some_and(JoinHandle::is_finished) {
            return Ok(false);
        }
        match self.task.take().map(JoinHandle::join) {
            Some(Ok(Ok(()))) => Ok(true),
            Some(Ok(Err(e))) if e == "Stopped" => Err("Setup cancelled.".into()),
            Some(Ok(Err(e))) => Err(e.into()),
            _ => Err("Setup stopped unexpectedly. Try again.".into()),
        }
    }
}

impl<T> Drop for Job<T> {
    /// The thread notices soon and removes its unfinished folder.
    fn drop(&mut self) {
        self.cancel();
    }
}
