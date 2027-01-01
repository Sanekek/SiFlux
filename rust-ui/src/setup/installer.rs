//! Installs and removes compilers and the code helper, only when asked. Everything comes from pinned
//! archives and is put together in a private folder, which takes its final name once it is complete.
use super::{
    stage::{self, Checksum, Expected, Job, Shared, Stage, cannot_get},
    *,
};
use crate::{
    http::Host,
    libraries::catalog::net::{self, Redirects, Remote, Transfer},
};
use embedded_lab::{
    desktop::{AVRDUDE, ESP32_SIM_FOLDER, Family, PROGRAMS, language, packages},
    platform::{self, Dir},
};
use serde::Deserialize;
use std::{
    env::consts::{ARCH, OS},
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
};

/// GitHub has the releases of clangd, Espressif and Arduino-ESP8266, and keeps their files on another host.
const GITHUB: Host = Host::Https("github.com", 443);
const RELEASES: Host = Host::Https("release-assets.githubusercontent.com", 443);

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
    /// The compiler for AVR boards, which also has what the others need.
    Avr,
    Esp32,
    /// Patched Espressif QEMU simulator for ESP32 boards.
    Esp32Sim,
    Esp8266,
    /// clangd, which finds errors while the user types.
    Helper,
}

impl Part {
    pub(super) const BASE: Self = Self::Avr;
    pub(super) const ALL: [Self; 5] = [Self::BASE, Self::Esp32, Self::Esp32Sim, Self::Esp8266, Self::Helper];

    /// The boards that it builds for.
    pub(super) fn family(self) -> Option<Family> {
        match self {
            Self::Avr => Some(Family::Avr),
            Self::Esp32 => Some(Family::Esp32),
            Self::Esp8266 => Some(Family::Esp8266),
            Self::Esp32Sim | Self::Helper => None,
        }
    }

    /// What builds for a family need. Added boards bring the rest themselves.
    pub(super) fn of(family: Family) -> Self {
        Self::ALL.into_iter().find(|part| part.family() == Some(family)).unwrap_or(Self::BASE)
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Avr => "Arduino AVR boards",
            Self::Esp32 => "ESP32 boards",
            Self::Esp32Sim => "ESP32 simulator",
            Self::Esp8266 => "ESP8266 boards",
            Self::Helper => "Code helper",
        }
    }

    pub(super) fn about(self) -> &'static str {
        match self {
            Self::Avr => {
                "The Arduino compiler builds sketches for Uno, Nano, Mega and other AVR boards, and SiFlux \
                 runs them. Everything else in this list needs it too."
            }
            Self::Esp32 => {
                "Builds and uploads sketches for ESP32 boards. Install the ESP32 simulator to run them \
                 without a board."
            }
            Self::Esp32Sim => {
                "Runs ESP32 sketches and circuits in SiFlux without a board. Needs the ESP32 boards \
                 compiler too."
            }
            Self::Esp8266 => {
                "Builds sketches for NodeMCU, D1 mini and other ESP8266 boards. SiFlux has no simulator for \
                 them."
            }
            Self::Helper => {
                "Finds errors while you type, completes names, and finds and renames them everywhere. This \
                 is clangd, a free program that only reads your code."
            }
        }
    }

    pub(super) fn contents(self) -> &'static str {
        match self {
            Self::Avr => {
                "SiFlux installs Arduino CLI, the AVR compiler, the Arduino core and AVRDUDE in a private folder."
            }
            Self::Esp32 => {
                "SiFlux puts Arduino-ESP32 3.3.12 with its compilers and esptool 5.3.1 into the tool folder."
            }
            Self::Esp32Sim => {
                "SiFlux puts its patched Espressif QEMU 9.2.2 simulator and ESP32 ROMs into the tool folder."
            }
            Self::Esp8266 => {
                "SiFlux puts Arduino-ESP8266 3.1.2 with its compiler and esptool 3.0 into the tool folder."
            }
            Self::Helper => "SiFlux puts clangd 23.1.0 into the tool folder.",
        }
    }

    /// What the button for it says.
    pub(super) fn action(self) -> &'static str {
        match self {
            Self::Avr => "Install compiler",
            Self::Esp32 => "Install for ESP32",
            Self::Esp32Sim => "Install simulator",
            Self::Esp8266 => "Install for ESP8266",
            Self::Helper => "Add code helper",
        }
    }

    /// What to do once it is there.
    pub(super) fn installed(self) -> &'static str {
        match self {
            Self::Avr => "The compiler is installed. Press Run in a sketch to try it.",
            Self::Esp32 => "You can build sketches for ESP32 boards now.",
            Self::Esp32Sim => "You can simulate ESP32 sketches and circuits now.",
            Self::Esp8266 => "You can build sketches for ESP8266 boards now.",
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
            Self::Avr => include_str!("../../../tools/archives.json"),
            Self::Esp32 => include_str!("../../../tools/esp32-archives.json"),
            Self::Esp32Sim => include_str!("../../../tools/esp32-qemu-archives.json"),
            Self::Esp8266 => include_str!("../../../tools/esp8266-archives.json"),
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
            Self::Avr => 350,
            Self::Esp32 => 5200,
            Self::Esp32Sim => 80,
            // Only macOS gets a complete Python with it.
            Self::Esp8266 => {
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
    fn hosts(self) -> (Host<'static>, Redirects<'static>) {
        match self {
            Self::Avr => (net::HOST, Redirects::None),
            Self::Esp32 | Self::Esp32Sim | Self::Esp8266 | Self::Helper => (GITHUB, Redirects::Once(RELEASES)),
        }
    }

    pub(super) fn source(self) -> &'static str {
        match self {
            Self::Avr => "Arduino",
            Self::Esp32 | Self::Esp32Sim | Self::Esp8266 | Self::Helper => "GitHub",
        }
    }

    pub(super) fn source_url(self) -> &'static str {
        match self {
            Self::Avr => "https://www.arduino.cc/",
            Self::Esp32 => "https://github.com/espressif/arduino-esp32/releases/tag/3.3.12",
            Self::Esp32Sim => "https://github.com/Sanekek/SiFlux/releases/tag/qemu-9.2.2-1",
            Self::Esp8266 => "https://github.com/esp8266/Arduino/releases/tag/3.1.2",
            Self::Helper => "https://github.com/clangd/clangd/releases/tag/23.1.0",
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
        let (host, redirects) = self.hosts();
        net::save(Remote { host, path: &archive.path, size: archive.size, redirects }, transfer, out)
    }

    /// The folder in the tool folder that has only this part.
    pub(super) fn folder(self) -> Option<&'static str> {
        match self {
            Self::Esp32Sim => Some(ESP32_SIM_FOLDER),
            Self::Helper => Some(language::FOLDER),
            _ => self.family().and_then(packages::folder),
        }
    }

    fn target(self, root: &Path) -> PathBuf {
        self.folder().map_or_else(|| root.to_owned(), |folder| root.join(folder))
    }

    /// Says why this part cannot work in this tool folder.
    fn check(self, root: &Path) -> Result<()> {
        match self.family() {
            Some(family) => packages::check_folder(root, family),
            None => Ok(platform::check_tool_path(root)?),
        }
    }

    /// Make the unpacked files ready for use.
    fn finish(self, stage: &Stage) -> Result<()> {
        let folder = &stage.path();
        let programs = match self {
            Self::Avr => PROGRAMS
                .iter()
                .chain([&AVRDUDE])
                .map(|name| stage.join_rel(&format!("{name}{}", env::consts::EXE_SUFFIX)))
                .collect(),
            Self::Esp32Sim => ["qemu-system-xtensa", "qemu-system-riscv32"]
                .iter()
                .map(|name| stage.join_rel(&format!("{name}{}", env::consts::EXE_SUFFIX)))
                .collect(),
            Self::Esp32 | Self::Esp8266 => vec![],
            Self::Helper => vec![stage.join_rel(&format!("bin/clangd{}", env::consts::EXE_SUFFIX))],
        };
        for program in programs {
            platform::make_program(&program).map_err(|e| {
                let name = program.file_stem().unwrap_or_default().to_string_lossy();
                format!("The download has no working {name}. {e}")
            })?;
        }
        let Some(family) = self.family() else { return Ok(()) };
        stage.close_lists()?;
        if self == Self::BASE {
            fs::write(folder.join("ready"), [])?;
        } else {
            fs::write(folder.join(packages::NOTE), packages::note(family))?;
        }
        Ok(())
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

fn install(
    part: Part,
    root: &Path,
    archives: &[Archive],
    shared: &Shared,
    mut get: impl FnMut(&Archive, &mut dyn Write) -> Result<()>,
) -> Result<()> {
    part.check(root)?;
    let target = part.target(root);
    let base = part == Part::BASE;
    let (dir, name) = stage::hold(base, &target)?;
    let _lock = stage::lock(base, &dir)?;
    stage::check_free(&target)?;
    let stage = Stage::new(&dir)?;
    if !matches!(part, Part::BASE | Part::Esp32Sim | Part::Helper) {
        stage.bring_tools(root, shared)?;
    }
    for archive in archives {
        let checksum = Checksum::Sha256(archive.sha256.clone());
        let expected = Expected { name: archive.name(), size: archive.size, checksum: &checksum };
        let to = stage.join_rel(&archive.to);
        let unpack = |file: &File| {
            fs::create_dir_all(&to)?;
            unpack::unpack(archive.name(), file, &to, !base || !archive.to.is_empty(), &shared.transfer.stop)
        };
        stage.receive(&expected, shared, |out| get(archive, out), unpack)?;
    }
    part.finish(&stage)?;
    stage.publish(name, shared)
}

pub(super) fn remove(part: Part, root: &Path) -> Result<Job<Part>> {
    if part.folder().is_none() {
        return Err("Everything else needs the Arduino compiler.".into());
    }
    let target = part.target(root);
    Job::start("Removing files…", 0, Some(part), move |shared| stage::remove(&target, shared))
}

/// Install parts one after the other.
pub(super) fn add(parts: Vec<Part>, root: &Path, offline: Option<&Path>) -> Result<Job<Part>> {
    let size = parts.iter().map(|part| part.download_size()).sum();
    let (root, offline) = (root.to_owned(), offline.map(Path::to_owned));
    let task = move |shared: &Shared| install_all(&parts, &root, offline.as_deref(), shared);
    Job::start("Starting setup…", size, None, task)
}

fn install_all(parts: &[Part], root: &Path, offline: Option<&Path>, shared: &Shared) -> Result<()> {
    platform::check_tool_support()?;
    // Before the first download or archive, not after it.
    let folder = offline
        .map(|path| fs::canonicalize(path).and_then(|resolved| Dir::open(&resolved)))
        .transpose()
        .map_err(|e| format!("Cannot open the folder. {e}"))?;
    for part in parts {
        part.check(root)?;
        if let Some(folder) = &folder {
            for archive in part.archives()? {
                local(folder, &archive).map_err(|e| cannot_get(archive.name(), e))?;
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

#[cfg(test)]
mod tests;
