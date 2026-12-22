//! Linux private sketchbook. Pin directories before resolving any child.
//! All file names come from validated single components. Never recurse on cleanup.
use crate::{
    Result,
    app::preferences::Preferences,
    libraries::{self, Files, Library},
    project::{Project, check_name},
};
use embedded_lab::library as engine;
use std::collections::BTreeMap;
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

pub mod chats;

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
const LOCK: &str = "siflux.lock";
const LIBRARY_DIR: &str = "libraries";
const STORE: &str = ".siflux-libraries";
const CATALOG: &str = ".siflux-catalog";
/// Sketch files are read whole. A file this large could never build anyway.
const MAX_FILE: usize = embedded_lab::desktop::MAX_SNAPSHOT;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LockFile {
    schema: u32,
    libraries: Vec<LockEntry>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LockEntry {
    dir: String,
    name: String,
    version: String,
    sha256: String,
}

/// Deterministic lock file: one entry per library in folder order.
fn lock_bytes(p: &Project) -> Result<Vec<u8>> {
    let lock = LockFile {
        schema: 1,
        libraries: p
            .libraries
            .iter()
            .map(|l| LockEntry {
                dir: l.dir.clone(),
                name: l.name.clone(),
                version: l.version.clone(),
                sha256: l.base.clone(),
            })
            .collect(),
    };
    let mut bytes = serde_json::to_vec_pretty(&lock)?;
    bytes.push(b'\n');
    Ok(bytes)
}

struct Tree {
    files: BTreeMap<String, String>,
}

/// Read a library tree below a pinned directory. Links and special files fail in `open`.
fn read_tree(dir: &File, prefix: &str, depth: usize, tree: &mut Tree) -> Result<()> {
    // Guards the recursion only. Path length limits end real trees much earlier.
    if depth >= 256 {
        return Err(format!("{prefix}: folders nest too deeply to read").into());
    }
    for item in fs::read_dir(pinned(dir))? {
        let item = item?;
        let name = item.file_name().into_string().map_err(|_| "Invalid library filename")?;
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        engine::check_path(&path)?;
        let child = pinned(dir).join(&name);
        if item.file_type()?.is_dir() {
            read_tree(&open(&child, true)?, &path, depth + 1, tree)?;
            continue;
        }
        // Sizes were accepted on import. These are the user's own private files.
        let text = read(&child, u64::MAX >> 1).map_err(|e| format!("{path}: {e}"))?;
        tree.files.insert(path, text);
    }
    Ok(())
}

fn tree(dir: &File) -> Result<BTreeMap<String, String>> {
    let mut tree = Tree { files: BTreeMap::new() };
    read_tree(dir, "", 0, &mut tree)?;
    Ok(tree.files)
}

fn private_child(parent: &Path, name: &str) -> Result<File> {
    let path = parent.join(name);
    match DirBuilder::new().mode(0o700).create(&path) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    let dir = open(&path, true)?;
    if dir.metadata()?.mode() & 0o077 != 0 {
        return Err(format!("{name} must be private (0700)").into());
    }
    Ok(dir)
}

/// Created files and folders, removed in reverse order if a write fails.
#[derive(Default)]
struct Written {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Written {
    fn tree(&mut self, root: &Path, files: &Files) -> Result<()> {
        for (path, text) in files {
            let target = root.join(path);
            let mut parent = root.to_path_buf();
            for part in path.split('/').take(path.split('/').count() - 1) {
                parent.push(part);
                if !parent.exists() {
                    DirBuilder::new().mode(0o700).create(&parent)?;
                    self.dirs.push(parent.clone());
                }
            }
            write_new(&target, text.as_bytes())?;
            self.files.push(target);
        }
        Ok(())
    }
    fn undo(self) {
        for file in self.files {
            let _ = fs::remove_file(file);
        }
        for dir in self.dirs.into_iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// Remove a known library tree file by file, then its now empty folders.
fn remove_tree(root: &Path, files: &Files) -> Result<()> {
    let mut dirs = std::collections::BTreeSet::new();
    for path in files.keys() {
        fs::remove_file(root.join(path))?;
        let mut parts: Vec<_> = path.split('/').collect();
        parts.pop();
        while !parts.is_empty() {
            dirs.insert(parts.join("/"));
            parts.pop();
        }
    }
    // Longer paths first, so children go before parents.
    let mut dirs: Vec<_> = dirs.into_iter().collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.len()));
    for dir in dirs {
        fs::remove_dir(root.join(dir))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

/// Read a project without resolving library originals.
fn load(dir: &File, name: &str) -> Result<Project> {
    let mut p = Project { name: name.into(), files: Default::default(), graph: None, libraries: vec![] };
    let mut copies = None;
    let mut lock = None;
    for item in fs::read_dir(pinned(dir))? {
        let item = item?;
        let key = item.file_name().into_string().map_err(|_| "Invalid filename")?;
        if key == LIBRARY_DIR {
            copies = Some(open(&item.path(), true)?);
            continue;
        }
        let limit = if key == "circuit.json" { embedded_lab::desktop::MAX_CIRCUIT } else { MAX_FILE };
        let text = read(&item.path(), limit as u64).map_err(|e| format!("{key}: {e}"))?;
        if key == "circuit.json" {
            p.graph = Some(embedded_lab::desktop::describe(text.as_bytes())?["graph"].take());
        } else if key == LOCK {
            lock = Some(serde_json::from_str::<LockFile>(&text).map_err(|e| format!("{LOCK}: {e}"))?);
        } else {
            p.files.insert(key, text);
        }
    }
    if let Some(lock) = lock {
        if lock.schema != 1 {
            return Err(format!("{LOCK}: unsupported schema {}. Update SiFlux.", lock.schema).into());
        }
        p.libraries = lock
            .libraries
            .into_iter()
            .map(|e| Library {
                dir: e.dir,
                name: e.name,
                version: e.version,
                base: e.sha256,
                edited: None,
                original: None,
            })
            .collect();
        for library in &p.libraries {
            library.check_metadata().map_err(|e| format!("{LOCK}: {e}"))?;
        }
    }
    if let Some(copies) = copies {
        for item in fs::read_dir(pinned(&copies))? {
            let item = item?;
            let dir = item.file_name().into_string().map_err(|_| "Invalid library folder name")?;
            let library = p
                .libraries
                .iter_mut()
                .find(|l| l.dir == dir)
                .ok_or_else(|| format!("libraries/{dir} is not listed in {LOCK}. Add it to the lock file or move it out of the project."))?;
            let files = tree(&open(&item.path(), true)?).map_err(|e| format!("libraries/{dir}: {e}"))?;
            library.edited = Some(libraries::shared(files));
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
                for n in 1..=u32::MAX {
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
                Err("No free export name in Signal captures".into())
            };
            run().unwrap_or_else(|e| format!("Export failed · {e}"))
        })?)
    }
    pub fn names(&self) -> Result<Vec<String>> {
        let mut names = vec![];
        for item in fs::read_dir(pinned(&self.0))? {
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
        let mut p = self.load(name)?;
        self.hydrate(&mut p)?;
        Ok(p)
    }
    fn load(&self, name: &str) -> Result<Project> {
        check_name(name)?;
        load(&open(&pinned(&self.0).join(name), true)?, name)
    }
    /// Attach verified originals from the library store. Absent originals stay `None`.
    pub fn hydrate(&self, p: &mut Project) -> Result<()> {
        for library in &mut p.libraries {
            if library.original.is_none() {
                library.original = self.library_original(&library.base)?;
            }
        }
        Ok(())
    }
    fn library_original(&self, base: &str) -> Result<Option<std::sync::Arc<Files>>> {
        if base.len() != 64 || !base.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("Invalid library digest".into());
        }
        let path = pinned(&self.0).join(STORE).join(base).join("files");
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        let store = open(&pinned(&self.0).join(STORE), true)?;
        let entry = open(&pinned(&store).join(base), true)?;
        let files = tree(&open(&pinned(&entry).join("files"), true)?)?;
        if engine::tree_sha(&files) != base {
            return Err(format!("Library store entry {STORE}/{base} does not match its digest. Move it aside and add the library again.").into());
        }
        Ok(Some(std::sync::Arc::new(libraries::shared(files))))
    }
    /// Keep the original of `library` in this sketchbook. Existing entries are reused.
    pub fn store_library(&self, library: &Library) -> Result<()> {
        let original = library.original.as_ref().ok_or_else(|| library.missing())?;
        if engine::tree_sha(&libraries::plain(original)) != library.base {
            return Err(format!("{}: original files do not match the recorded digest", library.dir).into());
        }
        let store = private_child(&pinned(&self.0), STORE)?;
        let root = pinned(&store);
        if root.join(&library.base).symlink_metadata().is_ok() {
            return Ok(());
        }
        let stage_name = format!(".stage-{}", library.base);
        let stage = root.join(&stage_name);
        DirBuilder::new()
            .mode(0o700)
            .create(&stage)
            .map_err(|e| format!("Check {STORE}/{stage_name} for an interrupted library import: {e}"))?;
        let mut written = Written::default();
        let result = (|| -> Result<()> {
            let files = stage.join("files");
            DirBuilder::new().mode(0o700).create(&files)?;
            written.dirs.push(files.clone());
            written.tree(&files, original)?;
            File::open(&stage)?.sync_all()?;
            let name = CString::new(library.base.as_str())?;
            let from = CString::new(stage_name.as_str())?;
            let fd = store.as_raw_fd();
            // SAFETY: NUL-terminated single names relative to the pinned, open store descriptor.
            if unsafe { libc::renameat2(fd, from.as_ptr(), fd, name.as_ptr(), libc::RENAME_NOREPLACE) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        })();
        if let Err(e) = result {
            written.undo();
            let _ = fs::remove_dir(&stage);
            return Err(e);
        }
        store.sync_all()?;
        Ok(())
    }
    pub fn save(&self, p: &Project, base: Option<&Project>) -> Result<()> {
        p.check()?;
        let root = pinned(&self.0);
        let stage = root.join(".siflux-stage");
        // Keep originals here too, for example after opening a copy from another sketchbook.
        for library in p.libraries.iter().filter(|l| l.original.is_some()) {
            self.store_library(library)?;
        }
        if let Some(old) = base
            && (old.name != p.name || &self.load(&p.name)? != old)
        {
            return Err("Files changed on disk. Save a copy.".into());
        }
        DirBuilder::new()
            .mode(0o700)
            .create(&stage)
            .map_err(|e| format!("Check .siflux-stage for an interrupted save: {e}"))?;
        let dir = open(&stage, true)?;
        let dest = pinned(&dir);
        let mut written = Written::default();
        let mut prepare = || -> Result<()> {
            for (name, text) in &p.files {
                write_new(&dest.join(name), text.as_bytes())?;
                written.files.push(dest.join(name));
            }
            if let Some(graph) = &p.graph {
                write_new(&dest.join("circuit.json"), &serde_json::to_vec(graph)?)?;
                written.files.push(dest.join("circuit.json"));
            }
            if !p.libraries.is_empty() {
                write_new(&dest.join(LOCK), &lock_bytes(p)?)?;
                written.files.push(dest.join(LOCK));
            }
            let copies: Vec<_> = p.libraries.iter().filter_map(|l| Some((&l.dir, l.edited.as_ref()?))).collect();
            if !copies.is_empty() {
                let folder = dest.join(LIBRARY_DIR);
                DirBuilder::new().mode(0o700).create(&folder)?;
                written.dirs.push(folder.clone());
                for (dir, files) in copies {
                    let root = folder.join(dir);
                    DirBuilder::new().mode(0o700).create(&root)?;
                    written.dirs.push(root.clone());
                    written.tree(&root, files)?;
                }
            }
            dir.sync_all()?;
            if let Some(old) = base
                && &self.load(&p.name)? != old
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
            written.undo();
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
            if !old.libraries.is_empty() {
                fs::remove_file(pinned(&previous).join(LOCK))?
            }
            let copies: Vec<_> = old.libraries.iter().filter_map(|l| Some((&l.dir, l.edited.as_ref()?))).collect();
            if !copies.is_empty() {
                let folder = pinned(&previous).join(LIBRARY_DIR);
                for (dir, files) in copies {
                    remove_tree(&folder.join(dir), files)?;
                }
                fs::remove_dir(folder)?;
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
    /// The saved library catalog, unverified. Reading it checks the signature again.
    pub fn catalog(&self) -> Result<Option<Vec<u8>>> {
        let path = pinned(&self.0).join(CATALOG);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            Ok(_) => {
                let mut bytes = Vec::new();
                open(&path, false)?.read_to_end(&mut bytes)?;
                Ok(Some(bytes))
            }
        }
    }
    pub fn save_catalog(&self, bytes: &[u8]) -> Result<()> {
        self.replace_record(".siflux-catalog.tmp", &pinned(&self.0).join(CATALOG), bytes)?;
        self.0.sync_all()?;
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
        // SiFlux writes drafts itself, and edited library copies have no size limit.
        let mut draft: Option<Project> = self.read_json(".rust-draft", u64::MAX >> 1)?;
        if let Some(p) = &mut draft {
            p.check()?;
            self.hydrate(p)?;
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
