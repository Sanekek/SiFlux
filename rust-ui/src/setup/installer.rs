//! Installs the Arduino compiler from pinned archives, only when asked. Everything happens in a
//! private folder, which takes its final name once it is complete.
use super::*;
use crate::{
    http::stopped,
    libraries::catalog::net::{self, Transfer},
};
use embedded_lab::{
    desktop::{PROGRAMS, tool},
    platform::{self, Dir},
};
use ring::digest;
use serde::Deserialize;
use std::{
    env::consts::{ARCH, OS},
    fs,
    io::{ErrorKind, Read},
    sync::{Arc, Mutex, atomic::Ordering},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const STAGE: &str = ".siflux-setup";
/// Virus scanners look at every new file, which blocks renames of the folders above it.
const SCAN: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Archive {
    /// Where the contents go in the tool folder.
    to: String,
    path: String,
    size: u64,
    sha256: String,
}

impl Archive {
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }
}

/// What this computer needs.
fn archives() -> Result<Vec<Archive>> {
    if !matches!((OS, ARCH), ("linux" | "windows", "x86_64") | ("macos", "aarch64")) {
        return Err(format!(
            "SiFlux cannot install the Arduino compiler on this kind of computer ({OS}, {ARCH}) yet."
        )
        .into());
    }
    let mut pins: std::collections::BTreeMap<String, Vec<Archive>> =
        serde_json::from_str(include_str!("../../../tools/archives.json"))?;
    Ok(["common", OS].into_iter().filter_map(|key| pins.remove(key)).flatten().collect())
}

/// How many bytes an installation downloads.
pub(super) fn download_size() -> u64 {
    archives().map_or(0, |list| list.iter().map(|a| a.size).sum())
}

/// What to download for a computer without a network.
pub(super) fn download_list() -> String {
    let entry =
        |a: &Archive| format!("{}\nhttps://downloads.arduino.cc{}\nSHA-256: {}\n", a.name(), a.path, a.sha256);
    archives().map_or_else(|e| e.to_string(), |list| list.iter().map(entry).collect::<Vec<_>>().join("\n"))
}

#[derive(Default)]
struct Shared {
    transfer: Transfer,
    message: Mutex<String>,
}

impl Shared {
    fn say(&self, message: String) {
        if let Ok(mut slot) = self.message.lock() {
            *slot = message;
        }
    }

    fn check(&self) -> Result<()> {
        if self.transfer.stop.load(Ordering::Relaxed) { Err(stopped().into()) } else { Ok(()) }
    }
}

/// The folder under construction. Dropping it removes what an unfinished setup left.
struct Stage<'a>(&'a Dir);

impl<'a> Stage<'a> {
    fn new(parent: &'a Dir) -> Result<Self> {
        let stage = Self(parent);
        stage.clear()?;
        platform::create_dir(&stage.path())?;
        Ok(stage)
    }

    fn path(&self) -> PathBuf {
        self.0.join(STAGE)
    }

    fn clear(&self) -> std::io::Result<()> {
        match fs::remove_dir_all(self.path()) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

/// An archive from the folder that the user filled.
fn local(folder: &Dir, archive: &Archive) -> Result<Vec<u8>> {
    let name = archive.name();
    let file = platform::open_file(&folder.join(name)).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("{name} is not in the folder. Copy the download list for all the files."),
        _ => format!("Cannot open {name}. {e}"),
    })?;
    let mut bytes = vec![];
    file.take(archive.size + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn install(
    root: &Path,
    archives: &[Archive],
    shared: &Shared,
    mut get: impl FnMut(&Archive) -> Result<Vec<u8>>,
) -> Result<()> {
    platform::check_tool_path(root)?;
    let (Some(parent), Some(name)) = (root.parent(), root.file_name().and_then(|n| n.to_str())) else {
        return Err("Choose a new folder for the compiler. Check SIFLUX_TOOLS.".into());
    };
    if !parent.try_exists()? {
        if let Some(above) = parent.parent() {
            fs::create_dir_all(above)?;
        }
        platform::create_dir(parent)?;
    }
    platform::check_unlinked(parent).map_err(|e| format!("Cannot use {}. {e}", parent.display()))?;
    let dir = Dir::open(parent)?;
    if !dir.is_own()? {
        return Err(format!("Other people can change {}. Use a folder of your own.", parent.display()).into());
    }
    let _lock = dir.try_lock().map_err(|e| format!("Another setup is running. Wait for it to finish. ({e})"))?;
    let exists = || root.symlink_metadata().is_ok();
    if exists() {
        return Err(
            format!("{} already exists. SiFlux never replaces it. Move it away first.", root.display()).into()
        );
    }
    let stage = Stage::new(&dir)?;
    for archive in archives {
        shared.check()?;
        let name = archive.name();
        let bytes = get(archive)?;
        let sha: String =
            digest::digest(&digest::SHA256, &bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if bytes.len() as u64 != archive.size || sha != archive.sha256 {
            return Err(format!("{name} is not the file that SiFlux expects. Download it again.").into());
        }
        shared.say(format!("Unpacking {name}…"));
        let to = stage.path().join(&archive.to);
        fs::create_dir_all(&to)?;
        unpack::unpack(name, bytes, &to, !archive.to.is_empty(), &shared.transfer.stop).map_err(|e| {
            if e.to_string() == "Stopped" { e } else { format!("Cannot unpack {name}. {e}").into() }
        })?;
    }
    shared.say("Finishing…".into());
    for program in PROGRAMS {
        platform::make_program(&tool(&stage.path(), program))
            .map_err(|e| format!("The compiler has no working {program}. {e}"))?;
    }
    // No packages to choose from, so that nothing else can be installed.
    fs::write(stage.path().join("data/package_index.json"), r#"{"packages":[]}"#)?;
    fs::write(stage.path().join("data/library_index.json"), r#"{"libraries":[]}"#)?;
    fs::write(stage.path().join("ready"), [])?;
    let end = Instant::now() + SCAN;
    loop {
        shared.check()?;
        match dir.rename_new(STAGE, name) {
            Err(e) if cfg!(windows) && e.kind() == ErrorKind::PermissionDenied && Instant::now() < end => {
                shared.say("Waiting for the virus scanner…".into());
                thread::sleep(Duration::from_millis(500));
            }
            result => return Ok(result?),
        }
    }
}

fn run(root: &Path, offline: Option<&Path>, shared: &Shared) -> Result<()> {
    platform::check_tool_support()?;
    let archives = archives()?;
    match offline {
        Some(folder) => {
            let folder = Dir::open_unlinked(folder).map_err(|e| format!("Cannot open the folder. {e}"))?;
            install(root, &archives, shared, |archive| {
                shared.say(format!("Checking {}…", archive.name()));
                local(&folder, archive)
            })
        }
        None => install(root, &archives, shared, |archive| {
            shared.say(format!("Downloading {}…", archive.name()));
            net::get(net::HOST, &archive.path, archive.size, &shared.transfer)
        }),
    }
}

pub(super) struct Job {
    shared: Arc<Shared>,
    task: Option<JoinHandle<std::result::Result<(), String>>>,
}

impl Job {
    pub(super) fn start(root: &Path, offline: Option<&Path>) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.say("Starting setup…".into());
        let (root, offline) = (root.to_owned(), offline.map(Path::to_owned));
        let task = thread::Builder::new().name("siflux-setup".into()).spawn({
            let shared = shared.clone();
            move || run(&root, offline.as_deref(), &shared).map_err(|e| e.to_string())
        })?;
        Ok(Self { shared, task: Some(task) })
    }

    pub(super) fn cancel(&self) {
        self.shared.transfer.stop.store(true, Ordering::Relaxed);
    }

    pub(super) fn message(&self) -> String {
        self.shared.message.lock().map(|m| m.clone()).unwrap_or_default()
    }

    /// Bytes downloaded so far.
    pub(super) fn received(&self) -> u64 {
        self.shared.transfer.received.load(Ordering::Relaxed)
    }

    /// Whether the installation is complete.
    pub(super) fn poll(&mut self) -> Result<bool> {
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

impl Drop for Job {
    /// The thread notices soon and removes its unfinished folder.
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests;
