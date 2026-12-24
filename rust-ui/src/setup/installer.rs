//! Installs and removes compilers and the code helper, only when asked. Everything comes from pinned
//! archives and is put together in a private folder, which takes its final name once it is complete.
use super::*;
use crate::{
    http::{Host, stopped},
    libraries::catalog::net::{self, Remote, Transfer},
};
use embedded_lab::{
    desktop::{Family, PROGRAMS, language, packages, tool},
    platform::{self, Dir},
};
use ring::digest;
use serde::Deserialize;
use std::{
    env::consts::{ARCH, OS},
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    sync::{Arc, Mutex, atomic::Ordering},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// GitHub has the releases of clangd, Espressif and Arduino-ESP8266, and keeps their files on another host.
const GITHUB: Host = Host::Https("github.com", 443);
const RELEASES: Host = Host::Https("release-assets.githubusercontent.com", 443);
const STAGE: &str = ".siflux-setup";
/// The archive that is being unpacked, in the stage.
const ARCHIVE: &str = ".archive";
/// Tools of Arduino CLI itself, which it wants beside every compiler.
const BUILTIN: &str = "data/packages/builtin";
/// Virus scanners look at every new file, which blocks changes to it and to the folders above it.
const SCAN: Duration = Duration::from_secs(60);

#[derive(Clone, Deserialize)]
struct Archive {
    /// Where the contents go in the folder of the part.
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

/// What can be installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    /// The compiler for the boards of a family. The one for AVR boards also has what the others need.
    Compiler(Family),
    /// clangd, which finds errors while the user types.
    Helper,
}

impl Part {
    pub(super) const BASE: Self = Self::Compiler(Family::Avr);
    pub(super) const ALL: [Self; 4] =
        [Self::BASE, Self::Compiler(Family::Esp32), Self::Compiler(Family::Esp8266), Self::Helper];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Compiler(Family::Avr) => "Arduino AVR boards",
            Self::Compiler(Family::Esp32) => "ESP32 boards",
            Self::Compiler(Family::Esp8266) => "ESP8266 boards",
            Self::Helper => "Code helper",
        }
    }

    pub(super) fn about(self) -> &'static str {
        match self {
            Self::Compiler(Family::Avr) => {
                "The Arduino compiler builds sketches for Uno, Nano, Mega and other AVR boards, and SiFlux \
                 runs them. Everything else in this list needs it too."
            }
            Self::Compiler(Family::Esp32) => {
                "Builds sketches for ESP32 boards. Running them in the simulator needs one more download, \
                 which the setup guide explains."
            }
            Self::Compiler(Family::Esp8266) => {
                "Builds sketches for NodeMCU, D1 mini and other ESP8266 boards. SiFlux cannot run them in a \
                 simulator or upload them yet."
            }
            Self::Helper => {
                "Finds errors while you type, completes names, and finds and renames them everywhere. This \
                 is clangd, a free program that only reads your code."
            }
        }
    }

    pub(super) fn contents(self) -> &'static str {
        match self {
            Self::Compiler(Family::Avr) => {
                "SiFlux installs Arduino CLI, the AVR compiler and the Arduino core in a private folder."
            }
            Self::Compiler(Family::Esp32) => {
                "SiFlux puts Arduino-ESP32 3.3.12 with its compilers and esptool 5.3.1 into the tool folder."
            }
            Self::Compiler(Family::Esp8266) => {
                "SiFlux puts Arduino-ESP8266 3.1.2 with its compiler into the tool folder."
            }
            Self::Helper => "SiFlux puts clangd 23.1.0 into the tool folder.",
        }
    }

    /// What the button for it says.
    pub(super) fn action(self) -> &'static str {
        match self {
            Self::Compiler(Family::Avr) => "Install compiler",
            Self::Compiler(Family::Esp32) => "Install for ESP32",
            Self::Compiler(Family::Esp8266) => "Install for ESP8266",
            Self::Helper => "Add code helper",
        }
    }

    /// What to do once it is there.
    pub(super) fn installed(self) -> &'static str {
        match self {
            Self::Compiler(Family::Avr) => "The compiler is installed. Press F5 in a sketch to run it.",
            Self::Compiler(Family::Esp32) => "You can build sketches for ESP32 boards now.",
            Self::Compiler(Family::Esp8266) => "You can build sketches for ESP8266 boards now.",
            Self::Helper => "The code helper is installed and starts by itself.",
        }
    }

    /// What this computer needs.
    fn archives(self) -> Result<Vec<Archive>> {
        if !matches!((OS, ARCH), ("linux" | "windows", "x86_64") | ("macos", "aarch64")) {
            return Err(format!(
                "SiFlux cannot install the Arduino compiler on this kind of computer ({OS}, {ARCH}) yet."
            )
            .into());
        }
        let mut pins: std::collections::BTreeMap<String, Vec<Archive>> = serde_json::from_str(match self {
            Self::Compiler(Family::Avr) => include_str!("../../../tools/archives.json"),
            Self::Compiler(Family::Esp32) => include_str!("../../../tools/esp32-archives.json"),
            Self::Compiler(Family::Esp8266) => include_str!("../../../tools/esp8266-archives.json"),
            Self::Helper => include_str!("../../../tools/clangd-archives.json"),
        })?;
        Ok(["common", OS].into_iter().filter_map(|key| pins.remove(key)).flatten().collect())
    }

    /// How many bytes an installation downloads.
    pub(super) fn download_size(self) -> u64 {
        self.archives().map_or(0, |list| list.iter().map(|a| a.size).sum())
    }

    /// How many megabytes it takes once it is installed.
    pub(super) fn space(self) -> u64 {
        match self {
            Self::Compiler(Family::Avr) => 350,
            Self::Compiler(Family::Esp32) => 5200,
            // Only macOS gets a complete Python with it.
            Self::Compiler(Family::Esp8266) => {
                if cfg!(target_os = "macos") {
                    480
                } else {
                    400
                }
            }
            Self::Helper => 250,
        }
    }

    /// The host with the archives, and the only one it may send a download to.
    fn hosts(self) -> (Host, Option<Host>) {
        match self {
            Self::Compiler(Family::Avr) => (net::HOST, None),
            Self::Compiler(Family::Esp32 | Family::Esp8266) | Self::Helper => (GITHUB, Some(RELEASES)),
        }
    }

    pub(super) fn source(self) -> &'static str {
        match self {
            Self::Compiler(Family::Avr) => "Arduino",
            Self::Compiler(Family::Esp32 | Family::Esp8266) | Self::Helper => "GitHub",
        }
    }

    /// What to download for a computer without a network.
    pub(super) fn download_list(self) -> String {
        let host = self.hosts().0.header();
        let entry = |a: &Archive| format!("{}\nhttps://{host}{}\nSHA-256: {}\n", a.name(), a.path, a.sha256);
        self.archives()
            .map_or_else(|e| e.to_string(), |list| list.iter().map(entry).collect::<Vec<_>>().join("\n"))
    }

    fn download(self, archive: &Archive, transfer: &Transfer, out: &mut dyn Write) -> Result<()> {
        let (host, files) = self.hosts();
        net::save(Remote { host, files, path: &archive.path, size: archive.size }, transfer, out)
    }

    /// The folder in the tool folder that has only this part.
    pub(super) fn folder(self) -> Option<&'static str> {
        match self {
            Self::Compiler(family) => packages::folder(family),
            Self::Helper => Some(language::FOLDER),
        }
    }

    fn target(self, root: &Path) -> PathBuf {
        self.folder().map_or_else(|| root.to_owned(), |folder| root.join(folder))
    }

    /// Says why this part cannot work in this tool folder.
    fn check(self, root: &Path) -> Result<()> {
        match self {
            Self::Compiler(family) => packages::check_folder(root, family),
            Self::Helper => Ok(platform::check_tool_path(root)?),
        }
    }

    /// Bring what the tool folder already has.
    fn begin(self, folder: &Path, root: &Path, shared: &Shared) -> Result<()> {
        match self {
            Self::BASE | Self::Helper => Ok(()),
            Self::Compiler(_) => copy(&root.join(BUILTIN), &folder.join(BUILTIN), shared)
                .map_err(|e| because("Cannot copy the tools of the Arduino compiler.", e)),
        }
    }

    /// Make the unpacked files ready for use.
    fn finish(self, folder: &Path) -> Result<()> {
        let programs = match self {
            Self::Compiler(Family::Avr) => PROGRAMS.map(|name| tool(folder, name)).to_vec(),
            Self::Compiler(Family::Esp32 | Family::Esp8266) => vec![],
            Self::Helper => vec![tool(&folder.join("bin"), "clangd")],
        };
        for program in programs {
            platform::make_program(&program).map_err(|e| {
                let name = program.file_stem().unwrap_or_default().to_string_lossy();
                format!("The download has no working {name}. {e}")
            })?;
        }
        let Self::Compiler(family) = self else { return Ok(()) };
        // No packages to choose from, so that nothing else can be installed.
        fs::write(folder.join("data/package_index.json"), r#"{"packages":[]}"#)?;
        fs::write(folder.join("data/library_index.json"), r#"{"libraries":[]}"#)?;
        if family == Family::Avr {
            fs::write(folder.join("ready"), [])?;
        } else {
            fs::write(folder.join(packages::NOTE), packages::note(family))?;
        }
        Ok(())
    }
}

/// Says what went wrong, unless the user stopped it.
fn because(what: &str, e: Box<dyn std::error::Error>) -> Box<dyn std::error::Error> {
    if e.to_string() == "Stopped" { e } else { format!("{what} {e}").into() }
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

    fn cancel(&self) {
        self.transfer.stop.store(true, Ordering::Relaxed);
    }

    fn check(&self) -> Result<()> {
        if self.transfer.stop.load(Ordering::Relaxed) { Err(stopped().into()) } else { Ok(()) }
    }
}

/// The folder under construction or on its way out. Dropping it removes what is left of it.
struct Stage<'a>(&'a Dir);

impl Stage<'_> {
    fn path(&self) -> PathBuf {
        self.0.join(STAGE)
    }

    fn clear(&self) -> io::Result<()> {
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

/// An archive on its way to the disk.
struct Arrival<'a> {
    file: File,
    hash: digest::Context,
    size: u64,
    shared: &'a Shared,
}

impl Write for Arrival<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.shared.transfer.stop.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let n = self.file.write(bytes)?;
        self.hash.update(&bytes[..n]);
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Opens an archive in the folder that the user filled.
fn local(folder: &Dir, archive: &Archive) -> Result<File> {
    let file = platform::open_file(&folder.join(archive.name())).map_err(|e| match e.kind() {
        ErrorKind::NotFound => "It is not in the folder. Copy the download list for all the files.".into(),
        _ => e.to_string(),
    })?;
    if file.metadata()?.len() == archive.size {
        Ok(file)
    } else {
        Err("Its size is wrong. Download it again.".into())
    }
}

fn cannot_get(archive: &Archive, e: Box<dyn std::error::Error>) -> Box<dyn std::error::Error> {
    because(&format!("Cannot get {}.", archive.name()), e)
}

/// Takes the folder with the part for this job, and names the part in it.
fn hold(part: Part, target: &Path) -> Result<(Dir, &str)> {
    let (Some(parent), Some(name)) = (target.parent(), target.file_name().and_then(|n| n.to_str())) else {
        return Err("Choose a new folder for the compiler. Check SIFLUX_TOOLS.".into());
    };
    if !parent.try_exists()? {
        if part != Part::BASE {
            return Err("Install the Arduino compiler first.".into());
        }
        if let Some(above) = parent.parent() {
            fs::create_dir_all(above)?;
        }
        platform::create_dir(parent)?;
    } else if part != Part::BASE {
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

fn lock(part: Part, dir: &Dir) -> Result<platform::Lock> {
    let busy = match part {
        Part::BASE => "Another setup is running. Wait for it to finish.",
        // Every build and simulation holds the same lock.
        _ => "The compiler is in use by a sketch or another setup. Stop it or wait for it, then try again.",
    };
    Ok(dir.try_lock().map_err(|e| format!("{busy} ({e})"))?)
}

/// Repeats a step while a virus scanner blocks it.
fn patiently(shared: &Shared, mut step: impl FnMut() -> io::Result<()>) -> Result<()> {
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

fn install(
    part: Part,
    root: &Path,
    archives: &[Archive],
    shared: &Shared,
    mut get: impl FnMut(&Archive, &mut dyn Write) -> Result<()>,
) -> Result<()> {
    part.check(root)?;
    let target = part.target(root);
    let (dir, name) = hold(part, &target)?;
    let _lock = lock(part, &dir)?;
    if target.symlink_metadata().is_ok() {
        return Err(
            format!("{} already exists. SiFlux never replaces it. Move it away first.", target.display()).into()
        );
    }
    let stage = Stage(&dir);
    // What a crash left.
    stage.clear()?;
    platform::create_dir(&stage.path())?;
    part.begin(&stage.path(), root, shared)?;
    let file = stage.path().join(ARCHIVE);
    for archive in archives {
        shared.check()?;
        let name = archive.name();
        let mut arrival = Arrival {
            file: platform::create_file(&file)?,
            hash: digest::Context::new(&digest::SHA256),
            size: 0,
            shared,
        };
        get(archive, &mut arrival).map_err(|e| cannot_get(archive, e))?;
        let Arrival { file: written, hash, size, .. } = arrival;
        drop(written);
        let sha: String = hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if size != archive.size || sha != archive.sha256 {
            return Err(format!("{name} is not the file that SiFlux expects. Download it again.").into());
        }
        shared.say(format!("Unpacking {name}…"));
        let to = stage.path().join(&archive.to);
        fs::create_dir_all(&to)?;
        let unwrap = part != Part::BASE || !archive.to.is_empty();
        unpack::unpack(name, &platform::open_file(&file)?, &to, unwrap, &shared.transfer.stop)
            .map_err(|e| because(&format!("Cannot unpack {name}."), e))?;
        patiently(shared, || fs::remove_file(&file))?;
    }
    shared.say("Finishing…".into());
    part.finish(&stage.path())?;
    patiently(shared, || dir.rename_new(STAGE, name))
}

/// Removes a part that has its own folder.
fn remove(part: Part, root: &Path, shared: &Shared) -> Result<()> {
    if part.folder().is_none() {
        return Err("Everything else needs the Arduino compiler.".into());
    }
    let target = part.target(root);
    let (dir, name) = hold(part, &target)?;
    let _lock = lock(part, &dir)?;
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
        .map_err(|e| format!("Some files are left in {}. {e}", root.join(STAGE).display()).into())
}

fn install_all(parts: &[Part], root: &Path, offline: Option<&Path>, shared: &Shared) -> Result<()> {
    platform::check_tool_support()?;
    // Before the first download or archive, not after it.
    let folder =
        offline.map(Dir::open_unlinked).transpose().map_err(|e| format!("Cannot open the folder. {e}"))?;
    for part in parts {
        part.check(root)?;
        if let Some(folder) = &folder {
            for archive in part.archives()? {
                local(folder, &archive).map_err(|e| cannot_get(&archive, e))?;
            }
        }
    }
    for &part in parts {
        let archives = part.archives()?;
        match &folder {
            Some(folder) => install(part, root, &archives, shared, |archive, out| {
                shared.say(format!("Checking {}…", archive.name()));
                let file = local(folder, archive)?.take(archive.size);
                io::copy(&mut io::BufReader::with_capacity(1 << 20, file), out)?;
                Ok(())
            }),
            None => install(part, root, &archives, shared, |archive, out| {
                shared.say(format!("Downloading {}…", archive.name()));
                part.download(archive, &shared.transfer, out)
            }),
        }?;
    }
    Ok(())
}

/// Work in the tool folder, on a thread of its own.
pub(super) struct Job {
    /// Bytes to download in all.
    pub(super) size: u64,
    /// What goes away. This cannot be cancelled.
    pub(super) removed: Option<Part>,
    shared: Arc<Shared>,
    task: Option<JoinHandle<std::result::Result<(), String>>>,
}

impl Job {
    /// Install parts one after the other.
    pub(super) fn install(parts: Vec<Part>, root: &Path, offline: Option<&Path>) -> Result<Self> {
        let size = parts.iter().map(|part| part.download_size()).sum();
        let (root, offline) = (root.to_owned(), offline.map(Path::to_owned));
        let task = move |shared: &Shared| install_all(&parts, &root, offline.as_deref(), shared);
        Self::start("Starting setup…", size, None, task)
    }

    pub(super) fn remove(part: Part, root: &Path) -> Result<Self> {
        let root = root.to_owned();
        Self::start("Removing files…", 0, Some(part), move |shared| remove(part, &root, shared))
    }

    fn start(
        message: &str,
        size: u64,
        removed: Option<Part>,
        work: impl FnOnce(&Shared) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.say(message.into());
        let task = thread::Builder::new().name("siflux-setup".into()).spawn({
            let shared = shared.clone();
            move || work(&shared).map_err(|e| e.to_string())
        })?;
        Ok(Self { size, removed, shared, task: Some(task) })
    }

    pub(super) fn cancel(&self) {
        self.shared.cancel();
    }

    pub(super) fn message(&self) -> String {
        if self.shared.transfer.lost.load(Ordering::Relaxed) {
            return "The connection was lost. Trying again…".into();
        }
        self.shared.message.lock().map(|m| m.clone()).unwrap_or_default()
    }

    /// Bytes downloaded so far.
    pub(super) fn received(&self) -> u64 {
        self.shared.transfer.received.load(Ordering::Relaxed)
    }

    /// Whether the job is done.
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
