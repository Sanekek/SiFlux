//! The private sketchbook. Open folders before touching anything inside, so none can be swapped.
//! All file names come from validated single components. Never recurse on cleanup.
use crate::{
    Result,
    app::{preferences::Preferences, session::Session},
    libraries::{self, Files, Library},
    project::{AGENTS, CIRCUIT, LOCK, Project, SETTINGS, check_name, is_document},
    shortcuts,
};
use embedded_lab::{
    desktop::Board,
    library as engine,
    platform::{self, Dir, create_dir, create_file},
};
use std::{
    collections::BTreeMap,
    env, fs,
    hash::{Hash, Hasher},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub mod chats;

/// A sketchbook folder pinned by open directory handle.
pub struct Book(Dir);

/// Exclusive lock on a single open sketch folder so multiple windows can share a sketchbook.
/// Stored outside the sketch folder so external sketches stay clean and remain movable on Windows.
pub struct SketchLock(#[allow(dead_code, reason = "held for its drop")] fs::File);

/// Whether a chosen path points directly at a single sketch or at a sketchbook folder.
pub enum FolderKind {
    Sketch { book: Book, name: String },
    Book(Book),
}

fn has_ino(dir: &Path) -> bool {
    fs::read_dir(dir).ok().into_iter().flatten().flatten().any(|entry| {
        entry.file_type().is_ok_and(|t| t.is_file())
            && entry.path().extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ino"))
    })
}

/// Detect whether `path` is a `.ino` file, a single sketch folder (containing a `.ino` file), or a sketchbook.
pub fn detect_folder(path: &Path) -> Result<FolderKind> {
    let resolved = fs::canonicalize(path)?;
    let target = if resolved.is_file()
        && resolved.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ino"))
    {
        resolved.parent().ok_or("Sketch file has no parent folder")?.to_path_buf()
    } else {
        resolved
    };
    if target.is_dir() && has_ino(&target) {
        let name = target.file_name().and_then(|n| n.to_str()).ok_or("Invalid sketch folder name")?;
        check_name(name)?;
        let parent = target.parent().ok_or("Sketch folder has no parent directory")?;
        let book = Book::existing(parent)?;
        return Ok(FolderKind::Sketch { book, name: name.to_owned() });
    }
    Ok(FolderKind::Book(Book::existing(&target)?))
}

/// A sketch as a list shows it. None of its files are read for this.
pub struct Listed {
    pub name: String,
    pub circuit: bool,
    /// Missing if the sketch has no files or its folder does not open.
    pub edited: Option<SystemTime>,
}

/// When a file of the sketch last changed. Its own sources and libraries count, other folders do not.
fn edited(dir: &Dir, depth: usize) -> Option<SystemTime> {
    let mut newest = None;
    for item in fs::read_dir(dir.path()).ok()?.flatten() {
        let name = item.file_name();
        let Ok(kind) = item.file_type() else { continue };
        if name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let time = if kind.is_file() {
            item.metadata().and_then(|meta| meta.modified()).ok()
        } else if kind.is_dir() && depth < 32 && (depth > 0 || name == SOURCES || name == LIBRARY_DIR) {
            Dir::open(&dir.join(&name)).ok().and_then(|dir| edited(&dir, depth + 1))
        } else {
            None
        };
        newest = newest.max(time);
    }
    newest
}

/// Opens a folder inside the sketchbook without following symlinks.
fn open(path: &Path) -> Result<Dir> {
    Ok(Dir::open(path)?)
}
fn read(path: &Path, limit: u64) -> Result<String> {
    let mut s = String::new();
    platform::open_file(path)?.take(limit + 1).read_to_string(&mut s)?;
    if s.len() as u64 > limit {
        return Err("File too large".into());
    }
    Ok(s)
}
fn read_private(path: &Path, limit: u64) -> Result<String> {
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
const SOURCES: &str = "src";
const LIBRARY_DIR: &str = "libraries";
pub const CHANGED: &str = "Files changed on disk. Save again to choose a version, or save a copy.";
const STORE: &str = ".siflux-libraries";
const CATALOG: &str = ".siflux-catalog";
const SESSION: &str = ".rust-session.json";
pub const PLAIN_KEYS: &str = ".rust-api-keys.json";
const PLAIN_KEYS_STAGING: &str = ".rust-api-keys.tmp";
const DRAFT: &str = ".rust-draft";
/// Holds new files until they are complete.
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

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    schema: u32,
    board: Board,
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

const UNLISTED_SKIP_DIRS: &[&str] = &["extras", "docs", "doc", "test", "tests", "images", "img"];

/// Read an unlisted project library folder, keeping only library sources/metadata and skipping hidden/extra dirs.
fn read_unlisted_tree(dir: &Dir, prefix: &str, depth: usize, files: &mut BTreeMap<String, String>) -> Result<()> {
    if depth >= 256 {
        return Err(format!("{prefix}: folders nest too deeply to read").into());
    }
    for item in fs::read_dir(dir.path())? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else { continue };
        if name.starts_with('.') {
            continue;
        }
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let kind = item.file_type()?;
        if kind.is_dir() {
            if depth == 0 && UNLISTED_SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            read_unlisted_tree(&open(&dir.join(&name))?, &path, depth + 1, files)?;
            continue;
        }
        if engine::kind(&path).is_none() || engine::check_path(&path).is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        embedded_lab::platform::open_file(&dir.join(&name))
            .map_err(|e| format!("{path}: {e}"))?
            .read_to_end(&mut bytes)?;
        let text =
            String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect());
        files.insert(path, text);
    }
    Ok(())
}

fn unlisted_tree(dir: &Dir) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    read_unlisted_tree(dir, "", 0, &mut files)?;
    Ok(files)
}

/// Opens a child folder without following symlinks, creating it the first time.
fn private_child(parent: &Dir, name: &str) -> Result<Dir> {
    let path = parent.join(name);
    match create_dir(&path) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    open(&path)
}

/// Tells versions of a saved project apart.
pub fn mark(p: &Project) -> Result<String> {
    let hash = ring::digest::digest(&ring::digest::SHA256, &serde_json::to_vec(p)?);
    Ok(hash.as_ref().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Every file of a project folder that SiFlux writes.
fn contents(p: &Project) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut out: BTreeMap<_, _> =
        p.files.iter().map(|(name, text)| (name.clone(), text.clone().into_bytes())).collect();
    if let Some(graph) = &p.graph {
        out.insert(CIRCUIT.into(), serde_json::to_vec(graph)?);
    }
    if !p.libraries.is_empty() {
        out.insert(LOCK.into(), lock_bytes(p)?);
    }
    if let Some(board) = p.board {
        let mut bytes = serde_json::to_vec_pretty(&SettingsFile { schema: 1, board })?;
        bytes.push(b'\n');
        out.insert(SETTINGS.into(), bytes);
    }
    for library in &p.libraries {
        for (path, text) in library.edited.iter().flatten() {
            out.insert(format!("{LIBRARY_DIR}/{}/{path}", library.dir), text.as_bytes().to_vec());
        }
    }
    Ok(out)
}

/// Put a file of a project in place, or remove it. Its folders are opened one by one, so that none can be
/// a link, and come and go with their files. A `fresh` file never replaces one.
fn put(root: &Dir, path: &str, from: Option<&Path>, fresh: bool) -> Result<()> {
    let mut parts: Vec<_> = path.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    let mut dirs = vec![root.try_clone()?];
    for part in &parts {
        let folder = dirs[dirs.len() - 1].join(part);
        if from.is_some()
            && let Err(e) = create_dir(&folder)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        dirs.push(open(&folder)?);
    }
    let target = dirs[dirs.len() - 1].join(name);
    if let Some(from) = from {
        if fresh && target.symlink_metadata().is_ok() {
            return Err("The project folder already has something else with this name.".into());
        }
        fs::rename(from, target)?;
        return Ok(());
    }
    fs::remove_file(target)?;
    while let Some(part) = parts.pop() {
        dirs.pop();
        // Something that is not SiFlux's can still be in there.
        if fs::remove_dir(dirs[dirs.len() - 1].join(part)).is_err() {
            break;
        }
    }
    Ok(())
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
    /// Create the folders of a file first.
    fn file_below(&mut self, stage: &Dir, path: &str, data: &[u8]) -> Result<()> {
        for (end, _) in path.match_indices('/') {
            let folder = Path::new(&path[..end]);
            if !stage.join(folder).exists() {
                self.dir(stage, folder)?;
            }
        }
        self.file(stage, path.as_ref(), data)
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

/// The files below `src` that a build uses. Everything else stays where it is.
fn read_sources(dir: &Dir, prefix: &str, files: &mut BTreeMap<String, String>) -> Result<()> {
    if prefix.split('/').count() > 32 {
        return Err(format!("{prefix}: folders nest too deeply to read").into());
    }
    for item in fs::read_dir(dir.path())? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else { continue };
        let path = format!("{prefix}/{name}");
        if item.file_type()?.is_dir() {
            if !name.starts_with('.') {
                read_sources(&open(&dir.join(&name))?, &path, files)?;
            }
        } else if embedded_lab::desktop::is_source(&path) {
            let text = read(&dir.join(&name), MAX_FILE as u64).map_err(|e| format!("{path}: {e}"))?;
            files.insert(path, text);
        }
    }
    Ok(())
}

/// Read a project without resolving library originals. What SiFlux does not know stays in the folder.
fn load(dir: &Dir, name: &str) -> Result<Project> {
    let mut p =
        Project { name: name.into(), files: Default::default(), graph: None, libraries: vec![], board: None };
    let mut copies = None;
    let mut lock = None;
    for item in fs::read_dir(dir.path())? {
        let item = item?;
        let Ok(key) = item.file_name().into_string() else { continue };
        let path = item.path();
        if key == LIBRARY_DIR {
            copies = Some(open(&path)?);
            continue;
        }
        if key == SOURCES {
            read_sources(&open(&path)?, SOURCES, &mut p.files)?;
            continue;
        }
        if key == CIRCUIT {
            let text =
                read(&path, embedded_lab::desktop::MAX_CIRCUIT as u64).map_err(|e| format!("{key}: {e}"))?;
            p.graph = Some(embedded_lab::desktop::describe(text.as_bytes())?["graph"].take());
        } else if key == LOCK {
            let text = read(&path, MAX_FILE as u64).map_err(|e| format!("{key}: {e}"))?;
            lock = Some(serde_json::from_str::<LockFile>(&text).map_err(|e| format!("{LOCK}: {e}"))?);
        } else if key == SETTINGS {
            let text = read(&path, 4096).map_err(|e| format!("{key}: {e}"))?;
            let help = "Update SiFlux, or delete this file and pick the board again.";
            let file: SettingsFile =
                serde_json::from_str(&text).map_err(|e| format!("{SETTINGS}: {e}. {help}"))?;
            if file.schema != 1 {
                return Err(format!("{SETTINGS}: unsupported schema {}. {help}", file.schema).into());
            }
            p.board = Some(file.board);
        } else if embedded_lab::desktop::is_source(&key) || key == AGENTS {
            p.files.insert(key.clone(), read(&path, MAX_FILE as u64).map_err(|e| format!("{key}: {e}"))?);
        } else if is_document(&key)
            && embedded_lab::library::check_path(&key).is_ok()
            && let Ok(text) = read(&path, MAX_FILE as u64)
            && !text.contains('\0')
        {
            // Links, other encodings and huge files among these are left alone too.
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
            let Ok(dir) = item.file_name().into_string() else { continue };
            if dir.starts_with('.') || !item.file_type()?.is_dir() {
                continue;
            }
            if let Some(library) = p.libraries.iter_mut().find(|l| l.dir == dir) {
                let files = tree(&open(&item.path())?).map_err(|e| format!("libraries/{dir}: {e}"))?;
                library.edited = Some(libraries::shared(files));
            } else if engine::valid_dir(&dir) {
                let lib_dir = open(&item.path()).map_err(|e| format!("libraries/{dir}: {e}"))?;
                let files = unlisted_tree(&lib_dir).map_err(|e| format!("libraries/{dir}: {e}"))?;
                if engine::check(&dir, &files).is_ok() {
                    let props = files.get("library.properties").map(|t| engine::properties(t)).unwrap_or_default();
                    let name = props
                        .get("name")
                        .filter(|n| !n.trim().is_empty() && libraries::valid_text(n, 200))
                        .cloned()
                        .unwrap_or_else(|| dir.clone());
                    let version =
                        props.get("version").filter(|v| libraries::valid_text(v, 64)).cloned().unwrap_or_default();
                    let base = engine::tree_sha(&files);
                    p.libraries.push(Library {
                        dir,
                        name,
                        version,
                        base,
                        edited: Some(libraries::shared(files)),
                        original: None,
                    });
                }
            }
        }
        p.libraries.sort_by(|a, b| a.dir.cmp(&b.dir));
    }
    p.check()?;
    Ok(p)
}

impl Book {
    pub fn from_env() -> Result<Self> {
        let path = match env::var_os("SIFLUX_HOME").filter(|p| !p.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => match crate::app::config::load().sketchbook {
                Some(p) => p,
                None => env::home_dir().ok_or("Set SIFLUX_HOME")?.join("SiFlux"),
            },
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
    pub fn same(&self, other: &Self) -> bool {
        self.0.same(&other.0).unwrap_or(false)
    }
    pub fn lock_sketch(&self, name: &str) -> Result<SketchLock> {
        check_name(name)?;
        // Verify the sketch folder exists and is not a symlink, then release the directory handle
        // immediately so Windows never blocks moving or renaming the sketch folder.
        let canonical = open(&self.0.join(name))?.location()?;
        let lock_dir = crate::app::config::locks_dir().unwrap_or_else(|| self.0.join(".siflux-locks"));
        fs::create_dir_all(&lock_dir)?;
        let key = {
            #[cfg(windows)]
            let raw = canonical.to_string_lossy().to_ascii_lowercase().into_bytes();
            #[cfg(not(windows))]
            let raw = canonical.as_os_str().as_encoded_bytes().to_vec();
            let digest = ring::digest::digest(&ring::digest::SHA256, &raw);
            digest.as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let lock_path = lock_dir.join(format!("{key}.lock"));
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
                .open(&lock_path)
                .map_err(|_| format!("{name} is already open in another window"))?
        };
        #[cfg(not(windows))]
        let file = {
            let file =
                fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&lock_path)?;
            file.try_lock().map_err(|_| format!("{name} is already open in another window"))?;
            file
        };
        Ok(SketchLock(file))
    }
    fn access(path: &Path, create: bool) -> Result<Self> {
        if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err("Use an absolute sketchbook path without traversal".into());
        }
        if create {
            match create_dir(path) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
        }
        // Resolve symlinks in the sketchbook root or its parents, then pin the real folder so
        // symlinks inside a sketch still cannot escape it.
        let resolved = fs::canonicalize(path)?;
        let dir = open(&resolved)?;
        Ok(Self(dir))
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
    pub fn list(&self) -> Result<Vec<Listed>> {
        let look = |name: String| {
            let dir = Dir::open(&self.0.join(&name)).ok();
            let circuit = dir
                .as_ref()
                .is_some_and(|dir| dir.join(CIRCUIT).symlink_metadata().is_ok_and(|meta| meta.is_file()));
            Listed { name, circuit, edited: dir.and_then(|dir| edited(&dir, 0)) }
        };
        Ok(self.names()?.into_iter().map(look).collect())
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
                for (path, text) in original.iter() {
                    written.file_below(&stage, &format!("files/{path}"), text.as_bytes())?;
                }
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
    /// Save a project. `base` is what the folder held before, and must still hold: only the files that
    /// differ from it are written, so that everything else in the folder stays.
    #[cfg(test)]
    pub fn save(&self, p: &Project, base: Option<&Project>) -> Result<()> {
        self.save_with_store(p, base, self)
    }
    /// Save a project while keeping library originals in `library_store` (the user's main sketchbook).
    pub fn save_with_store(&self, p: &Project, base: Option<&Project>, library_store: &Book) -> Result<()> {
        p.check()?;
        // Keep originals in the main sketchbook so external folders are never polluted with `.siflux-libraries`.
        for library in p.libraries.iter().filter(|l| l.original.is_some()) {
            library_store.store_library(library)?;
        }
        if let Some(old) = base
            && (old.name != p.name || &self.load(&p.name)? != old)
        {
            return Err(CHANGED.into());
        }
        let new = contents(p)?;
        let before = base.map(contents).transpose()?.unwrap_or_default();
        // Nothing for a file that goes away.
        let edits: Vec<_> = before
            .keys()
            .filter(|path| !new.contains_key(*path))
            .map(|path| (path, None))
            .chain(
                new.iter().filter(|(path, data)| before.get(*path) != Some(data)).map(|(p, data)| (p, Some(data))),
            )
            .collect();
        let stage = self.0.join(STAGE);
        create_dir(&stage).map_err(|e| format!("Check {STAGE} for an interrupted save: {e}"))?;
        let mut written = Written::default();
        let staged = (|| -> Result<()> {
            // Closed before the rename, because Windows cannot rename an open folder.
            let dir = open(&stage)?;
            for (index, (path, data)) in edits.iter().enumerate() {
                let Some(data) = data else { continue };
                match base {
                    Some(_) => written.file(&dir, index.to_string().as_ref(), data)?,
                    None => written.file_below(&dir, path, data)?,
                }
            }
            Ok(dir.sync()?)
        })();
        let result = staged.and_then(|()| match base {
            None => self.0.rename_new(STAGE, &p.name).map_err(|e| match e.kind() {
                ErrorKind::AlreadyExists => super::taken(&p.name),
                _ => e.into(),
            }),
            Some(old) => {
                let dir = open(&self.0.join(&p.name))?;
                if &load(&dir, &p.name)? != old {
                    return Err(CHANGED.into());
                }
                let mut done = 0;
                let result = edits.iter().enumerate().try_for_each(|(index, (path, data))| {
                    let from = data.map(|_| stage.join(index.to_string()));
                    put(&dir, path, from.as_deref(), !before.contains_key(*path))
                        .map_err(|e| format!("Could not save {path}. {e}"))?;
                    done = index + 1;
                    Ok(())
                });
                if result.is_err() {
                    // All or nothing: what was already replaced gets its old text back.
                    let back = stage.join("back");
                    for (path, _) in edits[..done].iter().rev() {
                        let data = before.get(*path);
                        let restored = data.map_or(Ok(()), |data| write_new(&back, data));
                        let restored =
                            restored.and_then(|()| put(&dir, path, data.map(|_| back.as_path()), false));
                        if let Err(e) = restored {
                            return Err(format!("Only a part of the project was saved. {path}: {e}").into());
                        }
                    }
                }
                dir.sync()?;
                result
            }
        });
        if result.is_err() || base.is_some() {
            written.undo(&stage);
        }
        result?;
        self.0.sync()?;
        Ok(())
    }
    /// Entries of a project folder that SiFlux does not open, without hidden ones.
    pub fn left_alone(&self, p: &Project) -> Result<Vec<String>> {
        let dir = open(&self.0.join(&p.name))?;
        let mut names = Vec::new();
        for item in fs::read_dir(dir.path())? {
            let name = item?.file_name().to_string_lossy().into_owned();
            let known =
                p.files.contains_key(&name) || matches!(&*name, CIRCUIT | LOCK | SETTINGS | LIBRARY_DIR | SOURCES);
            if !known && !name.starts_with('.') {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }
    /// Changes whenever a file of a saved project does. Only looks at names, sizes and times.
    pub fn stamp(&self, name: &str) -> Result<u64> {
        fn add(dir: &Path, depth: usize, hash: &mut impl Hasher) -> Result<()> {
            let mut rows = Vec::new();
            for item in fs::read_dir(dir)? {
                let item = item?;
                let name = item.file_name();
                // Tools such as Git write to their hidden folders all the time.
                if name.to_string_lossy().starts_with('.') {
                    continue;
                }
                let data = item.metadata()?;
                rows.push((name, data.len(), data.modified().ok(), data.is_dir()));
            }
            rows.sort();
            rows.hash(hash);
            for (name, .., folder) in rows {
                let ours = depth > 0 || name == SOURCES || name == LIBRARY_DIR;
                if folder && ours && depth < 32 {
                    add(&dir.join(name), depth + 1, hash)?;
                }
            }
            Ok(())
        }
        check_name(name)?;
        let mut hash = std::hash::DefaultHasher::new();
        add(open(&self.0.join(name))?.path(), 0, &mut hash)?;
        Ok(hash.finish())
    }
    fn read_json<T: serde::de::DeserializeOwned>(&self, name: &str, limit: u64) -> Result<Option<T>> {
        let path = self.0.join(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            Ok(_) => Ok(Some(serde_json::from_str(&read(&path, limit)?)?)),
        }
    }
    // Only preference, shortcut and trust writes can discard an interrupted staging file under the book lock.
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
                platform::open_file(&path)?.read_to_end(&mut bytes)?;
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
    /// The keys that the user chose for commands, as they wrote them.
    pub fn shortcuts(&self) -> Result<Option<String>> {
        match read(&self.0.join(shortcuts::FILE), 64 << 10) {
            Err(_) if !self.has_shortcuts()? => Ok(None),
            read => read.map(Some),
        }
    }
    fn has_shortcuts(&self) -> Result<bool> {
        match self.0.join(shortcuts::FILE).symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            meta => Ok(meta.map(|_| true)?),
        }
    }
    pub fn save_shortcuts(&self, text: &str) -> Result<()> {
        self.replace_record(".rust-shortcuts.tmp", &self.0.join(shortcuts::FILE), text.as_bytes())?;
        self.0.sync()?;
        Ok(())
    }
    /// Where the file is, for a text editor. Creates an overrides template if missing.
    pub fn shortcuts_to_edit(&self) -> Result<PathBuf> {
        if !self.has_shortcuts()? {
            self.save_shortcuts(&shortcuts::Shortcuts::default().overrides_file())?;
        }
        Ok(self.location()?.join(shortcuts::FILE))
    }
    /// API keys by provider id that were saved without encryption.
    pub fn plain_keys(&self) -> Result<std::collections::BTreeMap<String, String>> {
        let path = self.0.join(PLAIN_KEYS);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Default::default()),
            Err(e) => Err(e.into()),
            Ok(_) => Ok(serde_json::from_str(&read_private(&path, 8192)?)?),
        }
    }
    /// Deletes what a write of that file left when it was interrupted.
    pub fn clear_plain_keys(&self) -> Result<()> {
        match fs::remove_file(self.0.join(PLAIN_KEYS_STAGING)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
    /// Takes one of them out of the file. The last one takes the file along.
    pub fn forget_plain_key(&self, id: &str) -> Result<()> {
        let path = self.0.join(PLAIN_KEYS);
        if path.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            return Ok(());
        }
        let mut keys = match self.plain_keys() {
            // Nothing in a damaged file is of use any more.
            Err(e) if e.is::<serde_json::Error>() => Default::default(),
            // A link or a file that others can write may have keys that nobody saved elsewhere.
            keys => keys?,
        };
        keys.remove(id);
        if keys.is_empty() {
            fs::remove_file(&path)?;
        } else {
            let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&keys)?);
            self.replace_record(PLAIN_KEYS_STAGING, &path, &bytes)?;
        }
        self.0.sync()?;
        Ok(())
    }
    pub fn session(&self) -> Result<Option<Session>> {
        self.read_json(SESSION, 1_000_000)
    }
    pub fn save_session(&self, session: Option<&Session>) -> Result<()> {
        let path = self.0.join(SESSION);
        match session {
            Some(session) => self.replace_record(".rust-session.tmp", &path, &serde_json::to_vec(session)?),
            None => match fs::remove_file(&path) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            },
        }
    }
    pub fn draft(&self) -> Result<Option<Project>> {
        // SiFlux writes drafts itself, and edited library copies have no size limit.
        let mut draft: Option<Project> = self.read_json(DRAFT, u64::MAX >> 1)?;
        if let Some(p) = &mut draft {
            p.check()?;
            self.hydrate(p)?;
        }
        Ok(draft)
    }
    /// Keep a draft that cannot be opened where the next one does not replace it. Returns its new name.
    pub fn set_draft_aside(&self) -> Result<String> {
        for n in 1..=u32::MAX {
            let name = format!("Unreadable draft {n}.json");
            let path = self.0.join(&name);
            if path.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                fs::rename(self.0.join(DRAFT), path)?;
                return Ok(name);
            }
        }
        Err("No free name for the unreadable draft".into())
    }
    pub fn recoverable(&self, p: Option<&Project>) -> Result<()> {
        let path = self.0.join(DRAFT);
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

    /// Of everything that a build uses. Switching boards or changing board settings needs no new trust.
    fn fingerprint(project: &Project) -> Result<String> {
        let files: Vec<_> = project.firmware().collect();
        let parts = (&project.name, files, &project.graph, &project.libraries);
        let bytes = serde_json::to_vec(&("local-build-v3", parts))?;
        let hash = ring::digest::digest(&ring::digest::SHA256, &bytes);
        Ok(serde_json::to_string(hash.as_ref())?)
    }

    pub fn trusted(&self, project: &Project) -> bool {
        self.trust_path(&project.name)
            .and_then(|path| read(&path, 128))
            .is_ok_and(|saved| Self::fingerprint(project).is_ok_and(|current| current == saved))
    }

    pub fn trust(&self, project: &Project) -> Result<()> {
        let path = self.trust_path(&project.name)?;
        self.replace_record(".rust-trust-new.tmp", &path, Self::fingerprint(project)?.as_bytes())
    }

    pub fn forget_trust(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.trust_path(name)?) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}
