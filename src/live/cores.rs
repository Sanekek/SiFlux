//! Compiled Arduino cores. The core is most of a build and the same for every sketch, so `cores/`
//! in the tool folder keeps it for the next build with the same board and options.
use super::*;
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

/// Enough for every board, with a second one where the debugger or the simulator needs another core.
const LIMIT: usize = 64;
const MAX: u64 = 64 << 20;
const NEW: &str = "new";

#[derive(serde::Serialize, serde::Deserialize)]
struct About {
    /// Where Arduino CLI looks for this core.
    folder: String,
    /// Arduino CLI builds the core again if one of its sources is newer. In nanoseconds since 1970.
    built: u64,
    sha256: String,
}

/// The place of the core for one kind of build.
pub(super) struct Core {
    all: PathBuf,
    key: String,
    /// When the core that the build got was built.
    given: Option<u64>,
}

fn nanoseconds(time: SystemTime) -> Result<u64> {
    Ok(time.duration_since(UNIX_EPOCH)?.as_nanos().try_into()?)
}

/// The core that Arduino CLI has in this build.
fn built_core(work: &Path) -> Result<PathBuf> {
    let mut found = fs::read_dir(work.join("cores"))?;
    match (found.next(), found.next()) {
        (Some(folder), None) => Ok(folder?.path().join("core.a")),
        _ => Err("Expected one compiled core".into()),
    }
}

impl Core {
    pub fn new(root: &Path, board: Board, args: &[String], tabs: &BTreeMap<String, String>) -> Self {
        let mut parts = json!([root.to_string_lossy(), CLI_SHA256, CORE, OBJCOPY, args]);
        match board.family() {
            Family::Avr => {}
            Family::Esp8266 => parts = json!([parts, packages::note(Family::Esp8266)]),
            family @ (Family::Esp32 | Family::Added) => {
                let platform = board.platform().map(|platform| platform.fingerprint());
                let note = platform.unwrap_or_else(|| packages::note(family).into());
                // Here the core sees the folder of the sketch, so a header there can replace one of its own.
                let source = |name: &str| [".ino", ".c", ".cpp", ".S"].iter().any(|end| name.ends_with(end));
                let headers: BTreeMap<_, _> = tabs.iter().filter(|(name, _)| !source(name)).collect();
                parts = json!([parts, note, headers]);
            }
        }
        Self { all: root.join("cores"), key: sha(parts.to_string().as_bytes()), given: None }
    }

    /// Gives the build the core from before, if there is one that is intact.
    pub fn give(&mut self, work: &Path) -> Result<()> {
        let entry = self.all.join(&self.key);
        if !entry.try_exists()? {
            return Ok(());
        }
        check_unlinked(&entry)?;
        let about: About = serde_json::from_slice(&read(&entry.join("about.json"), 4096)?)?;
        let core = read(&entry.join("core.a"), MAX)?;
        let name = about.folder.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if sha(&core) != about.sha256 || about.folder.is_empty() || !name {
            return Err("Damaged core".into());
        }
        // The one that was not used for longest goes first when there are too many.
        fs::OpenOptions::new().write(true).open(entry.join("core.a"))?.set_modified(SystemTime::now())?;
        let folder = work.join("cores").join(&about.folder);
        fs::create_dir_all(&folder)?;
        // Arduino CLI trusts any file with the right name, so it only gets that name when complete.
        let part = folder.join("part");
        fs::write(&part, core)?;
        let built = UNIX_EPOCH + Duration::from_nanos(about.built);
        fs::OpenOptions::new().write(true).open(&part)?.set_modified(built)?;
        fs::rename(part, folder.join("core.a"))?;
        self.given = Some(nanoseconds(fs::metadata(folder.join("core.a"))?.modified()?)?);
        Ok(())
    }

    /// Keeps the core of a build that succeeded. Returns true if it is the one from before.
    pub fn keep(&self, work: &Path) -> Result<bool> {
        let path = built_core(work)?;
        let built = nanoseconds(fs::metadata(&path)?.modified()?)?;
        if self.given == Some(built) {
            return Ok(true);
        }
        let core = read(&path, MAX)?;
        let folder = path.parent().and_then(Path::file_name).and_then(|name| name.to_str());
        let about = About { folder: folder.ok_or("Unexpected core name")?.into(), built, sha256: sha(&core) };
        if !self.all.try_exists()? {
            create_dir(&self.all)?;
        }
        check_unlinked(&self.all)?;
        let new = self.all.join(NEW);
        // Left over from a crash.
        if new.try_exists()? {
            fs::remove_dir_all(&new)?;
        }
        create_dir(&new)?;
        fs::write(new.join("core.a"), core)?;
        fs::write(new.join("about.json"), serde_json::to_vec(&about)?)?;
        let entry = self.all.join(&self.key);
        if entry.try_exists()? {
            fs::remove_dir_all(&entry)?;
        }
        self.make_room()?;
        fs::rename(new, entry)?;
        Ok(false)
    }

    fn make_room(&self) -> Result<()> {
        let mut entries = vec![];
        for entry in fs::read_dir(&self.all)? {
            let entry = entry?;
            if entry.file_name() != NEW && entry.file_type()?.is_dir() {
                let used = fs::metadata(entry.path().join("core.a")).and_then(|core| core.modified());
                entries.push((used.unwrap_or(UNIX_EPOCH), entry.path()));
            }
        }
        entries.sort();
        for (_, path) in entries.iter().take((entries.len() + 1).saturating_sub(LIMIT)) {
            fs::remove_dir_all(path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
