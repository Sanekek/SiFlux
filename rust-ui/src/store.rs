//! Linux private sketchbook. Pin directories before resolving any child.
//! All file names come from validated single components. Never recurse on cleanup.
use crate::{
    Result,
    preferences::Preferences,
    project::{Project, check_name},
};
use std::{
    env,
    ffi::CString,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};

pub struct Book(File);

fn pinned(f: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()))
}

fn open(path: &Path, dir: bool) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_PATH | if dir { libc::O_DIRECTORY } else { 0 })
        .open(path)?;
    let meta = file.metadata()?;
    // SAFETY: geteuid has no arguments or memory preconditions.
    if meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o022 != 0
        || (!dir && (!meta.is_file() || meta.nlink() != 1))
    {
        return Err("Use owned local files without links or shared write access".into());
    }
    // O_PATH performs no device open. Reopen only the pinned, checked inode.
    Ok(File::open(pinned(&file))?)
}
fn read(path: &Path, limit: u64) -> Result<String> {
    let mut s = String::new();
    open(path, false)?.take(limit + 1).read_to_string(&mut s)?;
    if s.len() as u64 > limit {
        return Err("File too large".into());
    }
    Ok(s)
}
fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = File::options().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}
fn load(dir: &File, name: &str) -> Result<Project> {
    let mut p = Project { name: name.into(), files: Default::default(), graph: None };
    for (i, item) in fs::read_dir(pinned(dir))?.enumerate() {
        // Nine source/guidance files, the standalone marker and circuit.json.
        if i >= 11 {
            return Err("Too many project entries".into());
        }
        let item = item?;
        let key = item.file_name().into_string().map_err(|_| "Invalid filename")?;
        let text = read(&item.path(), 65536)?;
        if key == "circuit.json" {
            p.graph = Some(embedded_lab::desktop::describe(text.as_bytes())?["graph"].take());
        } else {
            p.files.insert(key, text);
        }
    }
    p.check()?;
    Ok(p)
}

impl Book {
    pub fn from_env() -> Result<Self> {
        let path = match env::var_os("SIFLUX_HOME") {
            Some(p) => PathBuf::from(p),
            None => PathBuf::from(env::var_os("HOME").ok_or("Set SIFLUX_HOME")?).join("SiFlux"),
        };
        Self::new(&path)
    }
    pub fn new(path: &Path) -> Result<Self> {
        Self::access(path, true)
    }
    pub fn existing(path: &Path) -> Result<Self> {
        Self::access(path, false)
    }
    pub fn location(&self) -> Result<PathBuf> {
        Ok(fs::read_link(pinned(&self.0))?)
    }
    fn access(path: &Path, create: bool) -> Result<Self> {
        if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err("Use an absolute private sketchbook path without traversal".into());
        }
        let parent = path.parent().ok_or("Choose a private folder")?;
        let mut ancestor = File::open("/")?;
        for part in parent.components() {
            if let std::path::Component::Normal(name) = part {
                ancestor = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_DIRECTORY)
                    .open(pinned(&ancestor).join(name))?;
            }
        }
        // An existing private sketchbook may live under a sticky temporary directory.
        let parent = ancestor;
        let root = pinned(&parent).join(path.file_name().ok_or("Missing folder name")?);
        let meta = parent.metadata()?;
        if meta.mode() & 0o022 != 0 && meta.mode() & 0o1000 == 0 {
            return Err("Use a trusted sketchbook parent".into());
        }
        if create {
            match DirBuilder::new().mode(0o700).create(&root) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
        }
        let file = open(&root, true)?;
        if file.metadata()?.mode() & 0o077 != 0 {
            return Err("Use a private sketchbook (mode 0700)".into());
        }
        file.try_lock().map_err(|_| "Sketchbook is already in use")?;
        Ok(Self(file))
    }
    /// Reserve a fresh file under the pinned book. A failed export never replaces an earlier capture.
    pub fn export_trace(
        &self,
        format: crate::run::analyzer::Export,
        job: impl FnOnce() -> Result<String> + Send + 'static,
    ) -> Result<std::thread::JoinHandle<String>> {
        let root = self.0.try_clone()?;
        Ok(std::thread::Builder::new().name("siflux-export".into()).spawn(move || {
            let run = || -> Result<String> {
                let data = job()?;
                let dir = pinned(&root).join("Signal captures");
                match DirBuilder::new().mode(0o700).create(&dir) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                    _ => {}
                }
                let dir = open(&dir, true)?;
                if dir.metadata()?.mode() & 0o077 != 0 {
                    return Err("Signal captures must be private (0700)".into());
                }
                for n in 1..=16 {
                    let name = format!("trace-{n:02}.{}", format.extension());
                    let path = pinned(&dir).join(&name);
                    let mut f = match File::options().write(true).create_new(true).mode(0o600).open(&path) {
                        Ok(f) => f,
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                        Err(e) => return Err(e.into()),
                    };
                    if let Err(e) = f.write_all(data.as_bytes()).and_then(|_| f.sync_all()) {
                        return Err(format!("Incomplete Signal captures/{name} · {e}").into());
                    }
                    return Ok(format!("Saved to Signal captures/{name}"));
                }
                Err("Move earlier exports out of Signal captures (16 per format)".into())
            };
            run().unwrap_or_else(|e| format!("Export failed · {e}"))
        })?)
    }
    pub fn names(&self) -> Result<Vec<String>> {
        let mut names = vec![];
        for (i, item) in fs::read_dir(pinned(&self.0))?.enumerate() {
            if i >= 256 {
                return Err("Sketchbook exceeds 256 entries".into());
            }
            let item = item?;
            if item.file_type()?.is_dir()
                && let Ok(name) = item.file_name().into_string()
                && check_name(&name).is_ok()
            {
                names.push(name)
            }
        }
        names.sort();
        Ok(names)
    }
    pub fn open(&self, name: &str) -> Result<Project> {
        check_name(name)?;
        load(&open(&pinned(&self.0).join(name), true)?, name)
    }
    pub fn save(&self, p: &Project, base: Option<&Project>) -> Result<()> {
        p.check()?;
        let root = pinned(&self.0);
        let stage = root.join(".siflux-stage");
        if let Some(old) = base {
            if old.name != p.name || &self.open(&p.name)? != old {
                return Err("Files changed on disk. Save a copy.".into());
            }
        } else if self.names()?.len() >= 250 {
            return Err("Sketchbook full".into());
        }
        DirBuilder::new()
            .mode(0o700)
            .create(&stage)
            .map_err(|e| format!("Check .siflux-stage for an interrupted save: {e}"))?;
        let dir = open(&stage, true)?;
        let dest = pinned(&dir);
        let mut written = Vec::new();
        let mut prepare = || -> Result<()> {
            for (name, text) in &p.files {
                write_new(&dest.join(name), text.as_bytes())?;
                written.push(name.clone());
            }
            if let Some(graph) = &p.graph {
                write_new(&dest.join("circuit.json"), &serde_json::to_vec(graph)?)?;
                written.push("circuit.json".into());
            }
            dir.sync_all()?;
            if let Some(old) = base
                && &self.open(&p.name)? != old
            {
                return Err("Project changed while saving".into());
            }
            let fd = self.0.as_raw_fd();
            let name = CString::new(p.name.as_str())?;
            let flags = if base.is_some() { libc::RENAME_EXCHANGE } else { libc::RENAME_NOREPLACE };
            // SAFETY: both NUL-terminated single names and the pinned directory
            // descriptor stay alive throughout the atomic Linux rename.
            if unsafe { libc::renameat2(fd, c".siflux-stage".as_ptr(), fd, name.as_ptr(), flags) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        };
        if let Err(e) = prepare() {
            for name in written {
                let _ = fs::remove_file(dest.join(name));
            }
            let _ = fs::remove_dir(stage);
            return Err(e);
        }
        self.0.sync_all()?;
        if let Some(old) = base {
            let previous = open(&stage, true)?;
            if &load(&previous, &p.name)? != old {
                return Err("Conflict. Previous directory preserved in .siflux-stage".into());
            }
            for key in old.files.keys() {
                fs::remove_file(pinned(&previous).join(key))?
            }
            if old.graph.is_some() {
                fs::remove_file(pinned(&previous).join("circuit.json"))?
            }
            fs::remove_dir(stage)?;
        }
        Ok(())
    }
    fn read_json<T: serde::de::DeserializeOwned>(&self, name: &str, limit: u64) -> Result<Option<T>> {
        let path = pinned(&self.0).join(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            Ok(_) => Ok(Some(serde_json::from_str(&read(&path, limit)?)?)),
        }
    }
    // Only preference and trust writes can discard an interrupted staging file under the book lock.
    fn replace_record(&self, tmp: &str, path: &Path, bytes: &[u8]) -> Result<()> {
        let temp = pinned(&self.0).join(tmp);
        if temp.symlink_metadata().is_ok() {
            fs::remove_file(&temp)?;
        }
        write_new(&temp, bytes)?;
        fs::rename(temp, path)?;
        Ok(())
    }
    pub fn preferences(&self) -> Result<Option<Preferences>> {
        self.read_json(".rust-preferences.json", 4096)
    }
    pub fn save_preferences(&self, preferences: &Preferences) -> Result<()> {
        let path = pinned(&self.0).join(".rust-preferences.json");
        self.replace_record(".rust-preferences.tmp", &path, &serde_json::to_vec(preferences)?)?;
        self.0.sync_all()?;
        Ok(())
    }
    /// Remembered API keys by provider id. Never part of preferences or exports.
    pub fn api_keys(&self) -> Result<std::collections::BTreeMap<String, String>> {
        Ok(self.read_json(".rust-api-keys.json", 8192)?.unwrap_or_default())
    }
    pub fn save_api_keys(&self, keys: &std::collections::BTreeMap<&str, &str>) -> Result<()> {
        let path = pinned(&self.0).join(".rust-api-keys.json");
        if keys.is_empty() {
            match fs::remove_file(&path) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            let bytes = zeroize::Zeroizing::new(serde_json::to_vec(keys)?);
            self.replace_record(".rust-api-keys.tmp", &path, &bytes)?;
        }
        self.0.sync_all()?;
        Ok(())
    }
    pub fn draft(&self) -> Result<Option<Project>> {
        let draft: Option<Project> = self.read_json(".rust-draft", 4_000_000)?;
        if let Some(p) = &draft {
            p.check()?;
        }
        Ok(draft)
    }
    pub fn recoverable(&self, p: Option<&Project>) -> Result<()> {
        let root = pinned(&self.0);
        let path = root.join(".rust-draft");
        if let Some(project) = p {
            project.check()?;
            let tmp = root.join(".rust-draft-new");
            write_new(&tmp, &serde_json::to_vec(project)?)?;
            fs::rename(tmp, path)?;
        } else if path.try_exists()? {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

impl Book {
    fn trust_path(&self, name: &str) -> Result<PathBuf> {
        check_name(name)?;
        Ok(pinned(&self.0).join(format!(".rust-trust-{name}")))
    }

    fn fingerprint(project: &Project, board: &str) -> Result<String> {
        let bytes = serde_json::to_vec(&("local-build-v1", board, project))?;
        let hash = ring::digest::digest(&ring::digest::SHA256, &bytes);
        Ok(serde_json::to_string(hash.as_ref())?)
    }

    pub fn trusted(&self, project: &Project, board: &str) -> bool {
        self.trust_path(&project.name)
            .and_then(|path| read(&path, 128))
            .is_ok_and(|saved| Self::fingerprint(project, board).is_ok_and(|current| current == saved))
    }

    pub fn trust(&self, project: &Project, board: &str) -> Result<()> {
        let path = self.trust_path(&project.name)?;
        self.replace_record(".rust-trust-new.tmp", &path, Self::fingerprint(project, board)?.as_bytes())
    }

    pub fn forget_trust(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.trust_path(name)?) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}
