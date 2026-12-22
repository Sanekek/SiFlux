//! The private sketchbook. Open folders before touching anything inside, so none can be swapped.
//! All file names come from validated single components. Never recurse on cleanup.
use crate::{
    Result,
    app::preferences::Preferences,
    libraries::{self, Files, Library},
    project::{Project, check_name},
};
use embedded_lab::{
    library as engine,
    platform::{self, Dir, create_dir, create_file},
};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub mod chats;

/// One window at a time holds a sketchbook.
pub struct Book(Dir, #[allow(dead_code, reason = "held for its drop")] platform::Lock);

/// A folder that the user owns and nobody else can change.
fn open(path: &Path) -> Result<Dir> {
    let dir = Dir::open(path)?;
    if !dir.is_own()? {
        return Err("Use owned local files without links or shared write access".into());
    }
    Ok(dir)
}
fn read(path: &Path, limit: u64) -> Result<String> {
    let mut s = String::new();
    platform::open_own_file(path)?.take(limit + 1).read_to_string(&mut s)?;
    if s.len() as u64 > limit {
        return Err("File too large".into());
    }
    Ok(s)
}
fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = create_file(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}
const LOCK: &str = "siflux.lock";
const LIBRARY_DIR: &str = "libraries";
const STORE: &str = ".siflux-libraries";
const CATALOG: &str = ".siflux-catalog";
const STAGE: &str = ".siflux-stage";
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
fn read_tree(dir: &Dir, prefix: &str, depth: usize, tree: &mut Tree) -> Result<()> {
    // Guards the recursion only. Path length limits end real trees much earlier.
    if depth >= 256 {
        return Err(format!("{prefix}: folders nest too deeply to read").into());
    }
    for item in fs::read_dir(dir.path())? {
        let item = item?;
        let name = item.file_name().into_string().map_err(|_| "Invalid library filename")?;
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        engine::check_path(&path)?;
        let child = dir.join(&name);
        if item.file_type()?.is_dir() {
            read_tree(&open(&child)?, &path, depth + 1, tree)?;
            continue;
        }
        // Sizes were accepted on import. These are the user's own private files.
        let text = read(&child, u64::MAX >> 1).map_err(|e| format!("{path}: {e}"))?;
        tree.files.insert(path, text);
    }
    Ok(())
}

fn tree(dir: &Dir) -> Result<BTreeMap<String, String>> {
    let mut tree = Tree { files: BTreeMap::new() };
    read_tree(dir, "", 0, &mut tree)?;
    Ok(tree.files)
}

/// Opens a folder only the user can read, and creates it the first time.
fn private_child(parent: &Dir, name: &str) -> Result<Dir> {
    let path = parent.join(name);
    match create_dir(&path) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    let dir = open(&path)?;
    if !dir.is_private()? {
        return Err(format!("{name} must be private to you").into());
    }
    Ok(dir)
}

/// Files and folders created below a staging folder, removed in reverse order if a write fails.
#[derive(Default)]
struct Written {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Written {
    fn dir(&mut self, stage: &Dir, path: &Path) -> Result<()> {
        create_dir(&stage.join(path))?;
        self.dirs.push(path.into());
        Ok(())
    }
    fn file(&mut self, stage: &Dir, path: &Path, data: &[u8]) -> Result<()> {
        write_new(&stage.join(path), data)?;
        self.files.push(path.into());
        Ok(())
    }
    fn tree(&mut self, stage: &Dir, root: &Path, files: &Files) -> Result<()> {
        self.dir(stage, root)?;
        for (path, text) in files {
            let target = root.join(path);
            let mut parent = root.to_path_buf();
            for part in path.split('/').take(path.split('/').count() - 1) {
                parent.push(part);
                if !stage.join(&parent).exists() {
                    self.dir(stage, &parent)?;
                }
            }
            self.file(stage, &target, text.as_bytes())?;
        }
        Ok(())
    }
    /// Removes the staging folder too, unless something else is in it.
    fn undo(self, stage: &Path) {
        for file in self.files {
            let _ = fs::remove_file(stage.join(file));
        }
        for dir in self.dirs.into_iter().rev() {
            let _ = fs::remove_dir(stage.join(dir));
        }
        let _ = fs::remove_dir(stage);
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
fn load(dir: &Dir, name: &str) -> Result<Project> {
    let mut p = Project { name: name.into(), files: Default::default(), graph: None, libraries: vec![] };
    let mut copies = None;
    let mut lock = None;
    for item in fs::read_dir(dir.path())? {
        let item = item?;
        let key = item.file_name().into_string().map_err(|_| "Invalid filename")?;
        if key == LIBRARY_DIR {
            copies = Some(open(&item.path())?);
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
        for item in fs::read_dir(copies.path())? {
            let item = item?;
            let dir = item.file_name().into_string().map_err(|_| "Invalid library folder name")?;
            let library = p
                .libraries
                .iter_mut()
                .find(|l| l.dir == dir)
                .ok_or_else(|| format!("libraries/{dir} is not listed in {LOCK}. Add it to the lock file or move it out of the project."))?;
            let files = tree(&open(&item.path())?).map_err(|e| format!("libraries/{dir}: {e}"))?;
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
            None => env::home_dir().ok_or("Set SIFLUX_HOME")?.join("SiFlux"),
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
        Ok(self.0.location()?)
    }
    fn access(path: &Path, create: bool) -> Result<Self> {
        if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err("Use an absolute private sketchbook path without traversal".into());
        }
        // An existing private sketchbook may live under a shared temporary directory.
        let parent = Dir::open_unlinked(path.parent().ok_or("Choose a private folder")?)?;
        let root = parent.join(path.file_name().ok_or("Missing folder name")?);
        if !parent.keeps_entries()? {
            return Err("Use a trusted sketchbook parent".into());
        }
        if create {
            match create_dir(&root) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
        }
        let dir = open(&root)?;
        if !dir.is_private()? {
            return Err("Use a sketchbook folder that only you can open".into());
        }
        let lock = dir.try_lock().map_err(|_| "Sketchbook is already in use")?;
        dir.repair_swap(STAGE)?;
        Ok(Self(dir, lock))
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
                let dir = private_child(&root, "Signal captures")?;
                for n in 1..=u32::MAX {
                    let name = format!("trace-{n:02}.{}", format.extension());
                    let mut f = match create_file(&dir.join(&name)) {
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
    /// Lets another process open the sketchbook, before this one exits.
    #[cfg(windows)]
    pub fn unlock(&mut self) {
        self.1 = platform::Lock::default();
    }
    #[cfg(windows)]
    pub fn lock(&mut self) -> Result<()> {
        self.1 = self.0.try_lock()?;
        Ok(())
    }
    pub fn names(&self) -> Result<Vec<String>> {
        let mut names = vec![];
        for item in fs::read_dir(self.0.path())? {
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
        load(&open(&self.0.join(name))?, name)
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
        let path = self.0.join(STORE).join(base).join("files");
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        let store = open(&self.0.join(STORE))?;
        let entry = open(&store.join(base))?;
        let files = tree(&open(&entry.join("files"))?)?;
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
        let store = private_child(&self.0, STORE)?;
        if store.join(&library.base).symlink_metadata().is_ok() {
            return Ok(());
        }
        let name = format!(".stage-{}", library.base);
        let path = store.join(&name);
        create_dir(&path).map_err(|e| format!("Check {STORE}/{name} for an interrupted library import: {e}"))?;
        let mut written = Written::default();
        let result = (|| -> Result<()> {
            // Closed before the rename, because Windows cannot rename an open folder.
            {
                let stage = open(&path)?;
                written.tree(&stage, Path::new("files"), original)?;
                stage.sync()?;
            }
            Ok(store.rename_new(&name, &library.base)?)
        })();
        if let Err(e) = result {
            written.undo(&path);
            return Err(e);
        }
        store.sync()?;
        Ok(())
    }
    pub fn save(&self, p: &Project, base: Option<&Project>) -> Result<()> {
        p.check()?;
        let stage = self.0.join(STAGE);
        // Keep originals here too, for example after opening a copy from another sketchbook.
        for library in p.libraries.iter().filter(|l| l.original.is_some()) {
            self.store_library(library)?;
        }
        if let Some(old) = base
            && (old.name != p.name || &self.load(&p.name)? != old)
        {
            return Err("Files changed on disk. Save a copy.".into());
        }
        create_dir(&stage).map_err(|e| format!("Check {STAGE} for an interrupted save: {e}"))?;
        let mut written = Written::default();
        let result = (|| -> Result<()> {
            // Closed before the rename, because Windows cannot rename an open folder.
            {
                let dir = open(&stage)?;
                for (name, text) in &p.files {
                    written.file(&dir, name.as_ref(), text.as_bytes())?;
                }
                if let Some(graph) = &p.graph {
                    written.file(&dir, "circuit.json".as_ref(), &serde_json::to_vec(graph)?)?;
                }
                if !p.libraries.is_empty() {
                    written.file(&dir, LOCK.as_ref(), &lock_bytes(p)?)?;
                }
                if p.libraries.iter().any(|l| l.edited.is_some()) {
                    written.dir(&dir, LIBRARY_DIR.as_ref())?;
                }
                for library in &p.libraries {
                    if let Some(files) = &library.edited {
                        written.tree(&dir, &Path::new(LIBRARY_DIR).join(&library.dir), files)?;
                    }
                }
                dir.sync()?;
            }
            if let Some(old) = base
                && &self.load(&p.name)? != old
            {
                return Err("Project changed while saving".into());
            }
            match base {
                Some(_) => self.0.swap(STAGE, &p.name)?,
                None => self.0.rename_new(STAGE, &p.name)?,
            }
            Ok(())
        })();
        if let Err(e) = result {
            written.undo(&stage);
            return Err(e);
        }
        self.0.sync()?;
        if let Some(old) = base {
            {
                let previous = open(&stage)?;
                if &load(&previous, &p.name)? != old {
                    return Err(format!("Conflict. Previous directory preserved in {STAGE}").into());
                }
                for key in old.files.keys() {
                    fs::remove_file(previous.join(key))?
                }
                if old.graph.is_some() {
                    fs::remove_file(previous.join("circuit.json"))?
                }
                if !old.libraries.is_empty() {
                    fs::remove_file(previous.join(LOCK))?
                }
                let copies: Vec<_> =
                    old.libraries.iter().filter_map(|l| Some((&l.dir, l.edited.as_ref()?))).collect();
                if !copies.is_empty() {
                    let folder = previous.join(LIBRARY_DIR);
                    for (dir, files) in copies {
                        remove_tree(&folder.join(dir), files)?;
                    }
                    fs::remove_dir(folder)?;
                }
            }
            fs::remove_dir(stage)?;
        }
        Ok(())
    }
    fn read_json<T: serde::de::DeserializeOwned>(&self, name: &str, limit: u64) -> Result<Option<T>> {
        let path = self.0.join(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            Ok(_) => Ok(Some(serde_json::from_str(&read(&path, limit)?)?)),
        }
    }
    // Only preference and trust writes can discard an interrupted staging file under the book lock.
    fn replace_record(&self, tmp: &str, path: &Path, bytes: &[u8]) -> Result<()> {
        let temp = self.0.join(tmp);
        if temp.symlink_metadata().is_ok() {
            fs::remove_file(&temp)?;
        }
        write_new(&temp, bytes)?;
        fs::rename(temp, path)?;
        Ok(())
    }
    /// The saved library catalog, unverified. Reading it checks the signature again.
    pub fn catalog(&self) -> Result<Option<Vec<u8>>> {
        let path = self.0.join(CATALOG);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            Ok(_) => {
                let mut bytes = Vec::new();
                platform::open_own_file(&path)?.read_to_end(&mut bytes)?;
                Ok(Some(bytes))
            }
        }
    }
    pub fn save_catalog(&self, bytes: &[u8]) -> Result<()> {
        self.replace_record(".siflux-catalog.tmp", &self.0.join(CATALOG), bytes)?;
        self.0.sync()?;
        Ok(())
    }
    pub fn preferences(&self) -> Result<Option<Preferences>> {
        self.read_json(".rust-preferences.json", 4096)
    }
    pub fn save_preferences(&self, preferences: &Preferences) -> Result<()> {
        let path = self.0.join(".rust-preferences.json");
        self.replace_record(".rust-preferences.tmp", &path, &serde_json::to_vec(preferences)?)?;
        self.0.sync()?;
        Ok(())
    }
    /// Remembered API keys by provider id. Never part of preferences or exports.
    pub fn api_keys(&self) -> Result<std::collections::BTreeMap<String, String>> {
        Ok(self.read_json(".rust-api-keys.json", 8192)?.unwrap_or_default())
    }
    pub fn save_api_keys(&self, keys: &std::collections::BTreeMap<&str, &str>) -> Result<()> {
        let path = self.0.join(".rust-api-keys.json");
        if keys.is_empty() {
            match fs::remove_file(&path) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            let bytes = zeroize::Zeroizing::new(serde_json::to_vec(keys)?);
            self.replace_record(".rust-api-keys.tmp", &path, &bytes)?;
        }
        self.0.sync()?;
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
        let path = self.0.join(".rust-draft");
        if let Some(project) = p {
            project.check()?;
            let tmp = self.0.join(".rust-draft-new");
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
        Ok(self.0.join(format!(".rust-trust-{name}")))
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
