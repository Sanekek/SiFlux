//! Project libraries: originals live read-only in the sketchbook library
//! store, keyed by tree digest. A project keeps its own copy only after the
//! user chooses to edit one, so edits never reach other projects.
pub mod catalog;
pub mod compare;
mod view;
pub(crate) mod zip;

use crate::{Result, project::diff};
use embedded_lab::{
    library::{self as engine, Kind},
    platform::{Dir, open_file},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

pub use compare::{COMPARE, is_tab_of, tab_label};
pub use view::Pane;
pub(crate) use view::{Action, FROM_CATALOG, FROM_FOLDER, FROM_ZIP, add_menu};
pub(crate) use zip::read_archive;
#[cfg(test)]
pub(crate) use zip::tests::{archive, item};

/// Library files by relative path. Arcs keep clones and comparisons cheap.
pub type Files = BTreeMap<String, Arc<String>>;

/// Editor tabs for library files use this prefix. Sketch file names never contain a slash.
pub const PREFIX: &str = "libraries/";

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Library {
    /// Folder ID in the project and build, such as `Adafruit_GFX_Library`.
    pub dir: String,
    pub name: String,
    pub version: String,
    /// Tree digest of the original files.
    pub base: String,
    /// The project's own copy, present once the library is editable here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<Files>,
    /// Original files from the library store, verified against `base`.
    #[serde(skip)]
    pub original: Option<Arc<Files>>,
}

// The original is determined by `base`, so equality never compares its contents.
impl PartialEq for Library {
    fn eq(&self, other: &Self) -> bool {
        self.dir == other.dir
            && self.name == other.name
            && self.version == other.version
            && self.base == other.base
            && self.edited == other.edited
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Original,
    /// Editable in this project; counts files that differ from the original.
    Edited(usize),
    /// Editable, but the original is not in this sketchbook, so nothing can be compared.
    EditedUnknown,
    /// Neither the original nor a project copy is available.
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Added,
    Removed,
    Modified,
}

pub fn split_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(PREFIX)?.split_once('/')
}

pub fn key(dir: &str, path: &str) -> String {
    format!("{PREFIX}{dir}/{path}")
}

pub fn plain(files: &Files) -> BTreeMap<String, String> {
    files.iter().map(|(k, v)| (k.clone(), v.as_str().to_owned())).collect()
}

pub fn shared(files: BTreeMap<String, String>) -> Files {
    files.into_iter().map(|(k, v)| (k, Arc::new(v))).collect()
}

impl Library {
    /// Current files: the project copy when editable, otherwise the original.
    pub fn files(&self) -> Option<&Files> {
        self.edited.as_ref().or(self.original.as_deref())
    }
    pub fn label(&self) -> String {
        if self.version.is_empty() { self.name.clone() } else { format!("{} {}", self.name, self.version) }
    }
    pub fn changes(&self) -> Vec<(String, Change)> {
        let (Some(edited), Some(original)) = (&self.edited, &self.original) else { return vec![] };
        let mut out: Vec<_> = original
            .iter()
            .filter_map(|(path, text)| match edited.get(path) {
                None => Some((path.clone(), Change::Removed)),
                Some(now) if now != text => Some((path.clone(), Change::Modified)),
                Some(_) => None,
            })
            .collect();
        out.extend(edited.keys().filter(|p| !original.contains_key(*p)).map(|p| (p.clone(), Change::Added)));
        out.sort();
        out
    }
    /// The changed files, and how much changed in each.
    pub fn amounts(&self) -> Vec<(String, String)> {
        let (Some(edited), Some(original)) = (&self.edited, &self.original) else { return vec![] };
        let amount = |path: &str, change| match change {
            Change::Added => "new file".into(),
            Change::Removed => "deleted".into(),
            Change::Modified => match diff::changed(&diff::lines(&original[path], &edited[path])) {
                1 => "1 line".into(),
                n => format!("{n} lines"),
            },
        };
        self.changes().into_iter().map(|(path, change)| (path.clone(), amount(&path, change))).collect()
    }
    pub fn status(&self) -> Status {
        match (&self.edited, &self.original) {
            (None, Some(_)) => Status::Original,
            (None, None) => Status::Missing,
            (Some(_), None) => Status::EditedUnknown,
            (Some(_), Some(_)) => Status::Edited(self.changes().len()),
        }
    }
    pub fn file_changed(&self, path: &str) -> bool {
        match (&self.edited, &self.original) {
            (Some(edited), Some(original)) => edited.get(path) != original.get(path),
            _ => false,
        }
    }
    /// Make the library editable in this project. Returns false when it already is.
    pub fn make_editable(&mut self) -> Result<bool> {
        if self.edited.is_some() {
            return Ok(false);
        }
        let original = self.original.as_ref().ok_or_else(|| self.missing())?;
        self.edited = Some((**original).clone());
        Ok(true)
    }
    pub fn revert_file(&mut self, path: &str) -> Result<()> {
        let original = self.original.clone().ok_or("The original is not in this sketchbook")?;
        let edited = self.edited.as_mut().ok_or("This library is not edited")?;
        match original.get(path) {
            Some(text) => edited.insert(path.into(), text.clone()),
            None => edited.remove(path),
        };
        Ok(())
    }
    pub fn revert_all(&mut self) -> Result<()> {
        if self.original.is_none() {
            return Err(
                "The original is not in this sketchbook. Keep the edited copy or remove the library.".into()
            );
        }
        self.edited = None;
        Ok(())
    }
    pub fn missing(&self) -> String {
        format!(
            "{} is missing from this sketchbook’s library store. Add it again to restore the original.",
            self.label()
        )
    }
    /// Metadata checks that stay cheap for every project check.
    pub fn check_metadata(&self) -> Result<()> {
        if !engine::valid_dir(&self.dir) {
            return Err(format!("Invalid library folder name “{}”", self.dir.escape_default()).into());
        }
        if !valid_text(&self.name, 200) || self.name.trim().is_empty() || !valid_text(&self.version, 64) {
            return Err(format!("{}: invalid library name or version", self.dir).into());
        }
        if self.base.len() != 64 || !self.base.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(format!("{}: invalid library digest", self.dir).into());
        }
        Ok(())
    }
    /// Full validation of the current files, including the include guard.
    pub fn check(&self) -> Result<()> {
        self.check_metadata()?;
        if let Some(edited) = &self.edited {
            engine::check(&self.dir, &plain(edited))?;
        }
        Ok(())
    }
    pub fn source(&self) -> Result<engine::Source> {
        let files = self.files().ok_or_else(|| self.missing())?;
        Ok(engine::Source { dir: self.dir.clone(), files: plain(files) })
    }
    /// Headers a sketch includes to use this library, the one named after it first.
    /// The author's own list wins over the headers next to the sources.
    pub fn headers(&self) -> Vec<String> {
        let Some(files) = self.files() else { return vec![] };
        let props = files.get("library.properties").map(|t| engine::properties(t)).unwrap_or_default();
        let named = |s: &str| s.split(',').map(|h| h.trim().to_owned()).filter(|h| !h.is_empty()).collect();
        let mut out: Vec<String> = props.get("includes").map(|s| named(s)).unwrap_or_default();
        if out.is_empty() {
            let root = if files.keys().any(|p| p.starts_with("src/")) { "src/" } else { "" };
            let top = files.keys().filter_map(|p| p.strip_prefix(root)).filter(|p| !p.contains('/'));
            out = top.filter(|p| p.ends_with(".h") || p.ends_with(".hpp")).map(Into::into).collect();
        }
        let plain = |s: &str| s.to_lowercase().replace([' ', '_', '-'], "");
        let own = plain(&self.name);
        out.sort_by_cached_key(|h| plain(h.rsplit_once('.').map_or(h, |(stem, _)| stem)) != own);
        out
    }
    /// Example sketches as a short name and the file to open.
    pub fn examples(&self) -> Vec<(String, String)> {
        let sketches = self.files().into_iter().flat_map(|f| f.keys());
        sketches
            .filter(|p| engine::kind(p) == Some(Kind::Example) && (p.ends_with(".ino") || p.ends_with(".pde")))
            .map(|p| {
                let folder = p.rsplit_once('/').map_or("", |(folder, _)| folder);
                (folder.split_once('/').map_or(p.as_str(), |(_, name)| name).to_owned(), p.clone())
            })
            .collect()
    }
    /// Files listed in the tree: sources and metadata, without examples.
    pub fn listed(&self) -> impl Iterator<Item = &String> {
        self.files().into_iter().flat_map(|f| f.keys()).filter(|p| engine::kind(p) != Some(Kind::Example))
    }
}

/// Whether a source file includes `header`, in either form.
pub fn includes(source: &str, header: &str) -> bool {
    source.lines().filter_map(include).any(|name| name == header)
}

/// The header named by an `#include` line.
fn include(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
    let close = match rest.chars().next()? {
        '<' => '>',
        '"' => '"',
        _ => return None,
    };
    rest[1..].split_once(close).map(|(name, _)| name.trim())
}

/// `source` with `#include <header>` after its last unconditional include, or at the top.
pub fn with_include(source: &str, header: &str) -> String {
    let (mut at, mut end, mut depth, mut comment) = (None, 0, 0_usize, false);
    for line in source.split_inclusive('\n') {
        end += line.len();
        let word = line.trim_start();
        if !comment {
            if word.starts_with("#if") {
                depth += 1;
            } else if word.starts_with("#endif") {
                depth = depth.saturating_sub(1);
            } else if depth == 0 && include(line).is_some() {
                at = Some(end);
            }
        }
        comment = match (line.rfind("/*"), line.rfind("*/")) {
            (Some(open), close) => close.is_none_or(|close| close < open),
            (None, Some(_)) => false,
            (None, None) => comment,
        };
    }
    let (before, after) = source.split_at(at.unwrap_or(0));
    let start = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
    let gap = if at.is_none() && !after.is_empty() && !after.starts_with('\n') { "\n" } else { "" };
    format!("{before}{start}#include <{header}>\n{gap}{after}")
}

/// Display text from library.properties: one line without control characters.
pub fn valid_text(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(char::is_control)
}

/// A library read from a folder or archive, before it joins a project.
#[derive(Debug)]
pub struct Imported {
    pub library: Library,
    /// Files left out because SiFlux does not keep them, such as images and docs.
    pub skipped: usize,
    /// Include directives to review before trusting a build.
    pub warnings: Vec<String>,
}

/// Build the library record for imported files and validate them.
pub fn imported(folder_name: &str, files: BTreeMap<String, String>, skipped: usize) -> Result<Imported> {
    let props = files.get("library.properties").map(|t| engine::properties(t)).unwrap_or_default();
    let name = props
        .get("name")
        .filter(|n| !n.trim().is_empty() && valid_text(n, 200))
        .cloned()
        .unwrap_or_else(|| folder_name.chars().filter(|c| !c.is_control()).take(200).collect());
    let version = props.get("version").filter(|v| valid_text(v, 64)).cloned().unwrap_or_default();
    let dir = engine::dir_for(&name);
    let name = if name.trim().is_empty() { dir.clone() } else { name };
    engine::check(&dir, &files)?;
    let warnings = engine::warnings(&files);
    let base = engine::tree_sha(&files);
    let original = Some(Arc::new(shared(files)));
    Ok(Imported { library: Library { dir, name, version, base, edited: None, original }, skipped, warnings })
}

/// Something about a library that the user should look at before it is kept.
#[derive(Debug, PartialEq)]
pub struct Finding {
    pub what: String,
    pub means: &'static str,
    /// It is about an include. The trust prompt shows the same ones before a build.
    pub include: bool,
}

/// Result of reading a folder or archive: a library, or what to ask about once before it is kept.
#[derive(Debug)]
pub enum Reading {
    Ready(Imported),
    Confirm(Vec<Finding>),
}

pub(crate) fn size(bytes: usize) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1 << 20) as f64),
        b => format!("{} KB", b.div_ceil(1024)),
    }
}

/// Top-level folders that never hold library sources.
const SKIP_DIRS: &[&str] = &["extras", "docs", "doc", "test", "tests", "images", "img"];
/// Reading stops to ask after this many entries, in case the wrong folder was chosen.
const MANY_ENTRIES: usize = 50_000;
/// Guards the recursion only. File system path limits end real trees much earlier.
const DEPTH: usize = 256;

struct Walk {
    files: BTreeMap<String, String>,
    skipped: usize,
    visited: usize,
    force: bool,
    /// Files that were not UTF-8 and were read as Latin-1.
    converted: Vec<String>,
}

impl Walk {
    fn new(force: bool) -> Self {
        Self { files: BTreeMap::new(), skipped: 0, visited: 0, force, converted: vec![] }
    }
    /// Whether SiFlux keeps this file. Counts the ones left out and refuses precompiled code.
    fn wanted(&mut self, path: &str) -> Result<bool> {
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if engine::BINARY.contains(&ext.as_str()) {
            return Err(format!("{path}: precompiled libraries are not supported yet").into());
        }
        let keep = engine::kind(path).is_some();
        self.skipped += usize::from(!keep);
        Ok(keep)
    }
    fn add(&mut self, path: String, bytes: Vec<u8>) {
        let text = String::from_utf8(bytes).unwrap_or_else(|e| {
            // Older libraries often use Latin-1 comments. Every byte maps to one character.
            self.converted.push(path.clone());
            e.into_bytes().into_iter().map(char::from).collect()
        });
        self.files.insert(path, text);
    }
}

fn walk(
    dir: &Dir,
    root: &Path,
    prefix: &str,
    depth: usize,
    seen: &mut BTreeSet<PathBuf>,
    w: &mut Walk,
) -> Result<()> {
    for item in std::fs::read_dir(dir.path())? {
        w.visited += 1;
        if w.visited > MANY_ENTRIES && !w.force {
            return Ok(());
        }
        let item = item?;
        let Ok(name) = item.file_name().into_string() else {
            w.skipped += 1;
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let kind = item.file_type()?;
        if kind.is_dir() {
            if depth == 0 && SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            if depth + 1 >= DEPTH {
                return Err(format!("{path}: folders nest too deeply to read").into());
            }
            let sub = Dir::open(&dir.join(&name)).map_err(|e| format!("{path}: {e}"))?;
            if let Ok(loc) = std::fs::canonicalize(sub.path()) {
                seen.insert(loc);
            }
            walk(&sub, root, &path, depth + 1, seen, w)?;
            continue;
        }
        if kind.is_symlink() {
            let target = std::fs::canonicalize(dir.join(&name)).map_err(|e| format!("{path}: {e}"))?;
            if !target.starts_with(root) {
                return Err(format!("{path}: symlink points outside the library folder").into());
            }
            if target.is_dir() {
                if depth == 0 && SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str()) {
                    continue;
                }
                if !seen.insert(target.clone()) {
                    continue;
                }
                if depth + 1 >= DEPTH {
                    return Err(format!("{path}: folders nest too deeply to read").into());
                }
                let sub = Dir::open(&target).map_err(|e| format!("{path}: {e}"))?;
                walk(&sub, root, &path, depth + 1, seen, w)?;
                continue;
            }
            if target.is_file() {
                if !w.wanted(&path)? {
                    continue;
                }
                engine::check_path(&path)?;
                let file = open_file(&target).map_err(|e| format!("{path}: {e}"))?;
                let mut bytes = Vec::new();
                { file }.read_to_end(&mut bytes)?;
                w.add(path, bytes);
                continue;
            }
            return Err(format!("{path}: links and special files are not supported in libraries").into());
        }
        if !w.wanted(&path)? {
            continue;
        }
        if !kind.is_file() {
            return Err(format!("{path}: links and special files are not supported in libraries").into());
        }
        engine::check_path(&path)?;
        let file = open_file(&dir.join(&name)).map_err(|e| format!("{path}: {e}"))?;
        let mut bytes = Vec::new();
        { file }.read_to_end(&mut bytes)?;
        w.add(path, bytes);
    }
    Ok(())
}

/// A folder holds a library when it has library.properties or source files at its root or in src/.
fn looks_like_library(dir: &Dir) -> Result<bool> {
    for item in std::fs::read_dir(dir.path())?.take(4096) {
        let name = item?.file_name().into_string().unwrap_or_default();
        if name == "library.properties" || name == "src" || engine::kind(&name) == Some(Kind::Source) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The library folder for a chosen path: choosing a library's own `src` folder means the library.
pub fn library_root(path: PathBuf) -> PathBuf {
    let properties = |dir: &Path| dir.join("library.properties").metadata().is_ok_and(|m| m.is_file());
    match path.parent() {
        Some(parent) if path.ends_with("src") && !properties(&path) && properties(parent) => parent.to_owned(),
        _ => path,
    }
}

/// Read a library from a folder or `.zip` archive chosen by the user.
pub fn read(path: &Path, force: bool) -> Result<Reading> {
    if std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        zip::read_zip(path, force)
    } else {
        read_folder(path, force)
    }
}

/// Read a library from a local folder chosen by the user. Runs off the UI thread.
/// Without `force`, anything unusual comes back as questions instead of a library.
pub fn read_folder(path: &Path, force: bool) -> Result<Reading> {
    let mut folder_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("Library").to_owned();
    let resolved = std::fs::canonicalize(path).map_err(|e| format!("Cannot open the folder. {e}"))?;
    let mut dir = Dir::open(&resolved).map_err(|e| format!("Cannot open the folder. {e}"))?;
    // Unpacked archives often wrap the library in one more folder.
    if !looks_like_library(&dir)? {
        let mut children = Vec::new();
        for item in std::fs::read_dir(dir.path())?.take(64) {
            let item = item?;
            let name = item.file_name().into_string().unwrap_or_default();
            if item.file_type()?.is_dir() && !name.starts_with('.') {
                children.push(name);
            }
        }
        let inner = match children.as_slice() {
            [only] => Dir::open(&dir.join(only)).ok().filter(|d| looks_like_library(d).unwrap_or(false)),
            _ => None,
        };
        let Some(inner) = inner else {
            return Err("No library found. Choose the folder that contains library.properties or src/.".into());
        };
        folder_name = children.remove(0);
        dir = inner;
    }
    let root = std::fs::canonicalize(dir.path())?;
    let mut seen = BTreeSet::from([root.clone()]);
    let mut w = Walk::new(force);
    walk(&dir, &root, "", 0, &mut seen, &mut w)?;
    if w.visited > MANY_ENTRIES && !force {
        return Ok(Reading::Confirm(vec![Finding {
            what: format!("More than {MANY_ENTRIES} files and folders"),
            means: "Check that you chose the library itself, not a folder around it.",
            include: false,
        }]));
    }
    finish(&folder_name, w)
}

/// Validate what was read and collect everything the user should look at first.
fn finish(folder_name: &str, w: Walk) -> Result<Reading> {
    let mut findings = Vec::new();
    let mut find = |what: String, means| findings.push(Finding { what, means, include: false });
    let total: usize = w.files.values().map(String::len).sum();
    let mut large: Vec<_> = w.files.iter().filter(|(_, t)| t.len() > engine::LARGE_FILE).collect();
    large.sort_by_key(|(_, t)| std::cmp::Reverse(t.len()));
    match large[..] {
        [] => {}
        [(path, text)] => {
            find(format!("{path} is {}", size(text.len())), "Saving and opening it can be slow.");
        }
        [(path, text), ref more @ ..] => find(
            format!("{path} is {}, and {} more are large", size(text.len()), more.len()),
            "Saving and opening them can be slow.",
        ),
    }
    if total > engine::LARGE_LIBRARY {
        find(format!("{} of text", size(total)), "Each project that edits it keeps a copy.");
    }
    if w.files.len() > engine::MANY_FILES {
        find(format!("{} files", w.files.len()), "Check that you chose the library itself.");
    }
    match &w.converted[..] {
        [] => {}
        [path] => find(format!("{path} is not UTF-8"), "Special characters in its texts can change."),
        [path, more @ ..] => find(
            format!("{path} and {} more are not UTF-8", more.len()),
            "Special characters in their texts can change.",
        ),
    }
    let imported = imported(folder_name, w.files, w.skipped)?;
    findings.extend(imported.warnings.iter().map(|what| Finding {
        what: what.clone(),
        means: "SiFlux shows it again before the first build.",
        include: true,
    }));
    if findings.is_empty() || w.force { Ok(Reading::Ready(imported)) } else { Ok(Reading::Confirm(findings)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servo() -> Library {
        let files = BTreeMap::from([
            ("library.properties".to_owned(), "name=Servo\nversion=1.2.2\n".to_owned()),
            ("src/Servo.h".to_owned(), "#pragma once\nint a;\n".to_owned()),
            ("src/Servo.cpp".to_owned(), "#include \"Servo.h\"\n".to_owned()),
            ("examples/Sweep/Sweep.ino".to_owned(), "void setup(){}\nvoid loop(){}\n".to_owned()),
        ]);
        imported("Servo-master", files, 2).unwrap().library
    }

    #[test]
    fn edit_compare_and_revert() {
        let mut lib = servo();
        let clean = lib.clone();
        assert!(lib.make_editable().unwrap());
        assert!(!lib.make_editable().unwrap());
        assert_eq!(lib.status(), Status::Edited(0));
        assert_ne!(lib, clean, "an editable copy is a project change");
        let edited = lib.edited.as_mut().unwrap();
        *Arc::make_mut(edited.get_mut("src/Servo.h").unwrap()) = "#pragma once\n".into();
        edited.remove("library.properties");
        edited.insert("src/extra.h".into(), Arc::new(String::new()));
        assert_eq!(
            lib.changes(),
            [
                ("library.properties".into(), Change::Removed),
                ("src/Servo.h".into(), Change::Modified),
                ("src/extra.h".into(), Change::Added),
            ]
        );
        assert!(lib.file_changed("src/Servo.h") && !lib.file_changed("src/Servo.cpp"));
        lib.revert_file("src/Servo.h").unwrap();
        lib.revert_file("src/extra.h").unwrap();
        lib.revert_file("library.properties").unwrap();
        assert_eq!(lib.status(), Status::Edited(0));
        lib.revert_all().unwrap();
        assert_eq!(lib, clean);
    }

    #[test]
    fn edited_copies_are_validated() {
        let mut lib = servo();
        lib.make_editable().unwrap();
        lib.edited.as_mut().unwrap().insert("src/x.png".into(), Arc::new(String::new()));
        assert!(lib.check().is_err());
        let mut bad = servo();
        bad.dir = "../x".into();
        assert!(bad.check_metadata().is_err());
        assert_eq!(split_key("libraries/Servo/src/Servo.h"), Some(("Servo", "src/Servo.h")));
        assert_eq!(split_key("Servo.h"), None);
        assert_eq!(key("Servo", "src/Servo.h"), "libraries/Servo/src/Servo.h");
    }

    #[test]
    fn reads_folders_safely() {
        use crate::tests::symlink;
        use std::fs;
        let root = std::env::temp_dir().join(format!("siflux-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        // An unpacked archive wraps the library in one more folder.
        let lib = root.join("Servo-1.2.2").join("Servo");
        fs::create_dir_all(lib.join("src/avr")).unwrap();
        fs::create_dir_all(lib.join("extras/big")).unwrap();
        fs::create_dir_all(lib.join(".git")).unwrap();
        fs::write(lib.join("library.properties"), "name=Servo\nversion=1.2.2\n").unwrap();
        fs::write(lib.join("src/Servo.h"), "#pragma once\n").unwrap();
        fs::write(lib.join("src/avr/Servo.cpp"), "#include \"../Servo.h\"\n").unwrap();
        fs::write(lib.join("logo.png"), [0u8, 159]).unwrap();
        fs::write(lib.join("extras/big/lib.a"), "x").unwrap();
        fs::write(lib.join(".git/config"), "x").unwrap();
        let ready = |path: &Path, force| match read_folder(path, force).unwrap() {
            Reading::Ready(imported) => imported,
            Reading::Confirm(questions) => panic!("unexpected questions {questions:?}"),
        };
        let questions = |path: &Path| match read_folder(path, false).unwrap() {
            Reading::Confirm(findings) => findings.into_iter().map(|f| f.what).collect::<Vec<_>>().join("\n"),
            Reading::Ready(_) => panic!("expected questions"),
        };
        let read = ready(&root.join("Servo-1.2.2"), false);
        assert_eq!(read.library.label(), "Servo 1.2.2");
        assert_eq!(read.skipped, 1, "the image");
        let files: Vec<_> = read.library.files().unwrap().keys().cloned().collect();
        assert_eq!(files, ["library.properties", "src/Servo.h", "src/avr/Servo.cpp"]);

        assert_eq!(library_root(lib.join("src")), lib, "choosing src means the library around it");
        assert_eq!(library_root(lib.join("src/avr")), lib.join("src/avr"));
        assert_eq!(library_root(lib.clone()), lib);
        assert_eq!(library_root(root.join("src")), root.join("src"), "no library around it");

        fs::write(root.join("outside.h"), "secret").unwrap();
        symlink(root.join("outside.h"), lib.join("src/leak.h")).unwrap();
        assert!(
            read_folder(&lib, true).unwrap_err().to_string().contains("outside"),
            "symlinks escaping the library are rejected"
        );
        fs::remove_file(lib.join("src/leak.h")).unwrap();
        // Intra-library symlinks (e.g., alias headers inside the same library) are followed safely.
        symlink(lib.join("src/Servo.h"), lib.join("src/alias.h")).unwrap();
        assert!(ready(&lib, true).library.files().unwrap().contains_key("src/alias.h"));
        fs::remove_file(lib.join("src/alias.h")).unwrap();
        fs::write(lib.join("src/libservo.a"), "x").unwrap();
        assert!(read_folder(&lib, true).unwrap_err().to_string().contains("precompiled"));
        fs::remove_file(lib.join("src/libservo.a")).unwrap();

        // Unusual content asks once, and the answer keeps everything.
        fs::write(lib.join("src/latin1.h"), [b'/', b'/', 0xa9, b'\n']).unwrap();
        assert!(questions(&lib).contains("src/latin1.h is not UTF-8"));
        assert_eq!(ready(&lib, true).library.files().unwrap()["src/latin1.h"].as_str(), "//©\n");
        fs::remove_file(lib.join("src/latin1.h")).unwrap();
        fs::write(lib.join("src/leak.cpp"), "#include \"/etc/passwd\"\n").unwrap();
        assert!(questions(&lib).contains("src/leak.cpp: includes the absolute path"));
        assert_eq!(ready(&lib, true).warnings.len(), 1);
        fs::remove_file(lib.join("src/leak.cpp")).unwrap();
        fs::write(lib.join("src/fonts.c"), "x".repeat(engine::LARGE_FILE + 1)).unwrap();
        assert!(questions(&lib).contains("src/fonts.c is 4.0 MB"));
        assert!(ready(&lib, true).library.files().unwrap().contains_key("src/fonts.c"));
        fs::remove_file(lib.join("src/fonts.c")).unwrap();
        fs::create_dir_all(lib.join("src/a/b/c/d/e/f/g/h/i/j")).unwrap();
        fs::write(lib.join("src/a/b/c/d/e/f/g/h/i/j/deep.h"), "").unwrap();
        assert!(ready(&lib, false).library.files().unwrap().contains_key("src/a/b/c/d/e/f/g/h/i/j/deep.h"));
        symlink(&lib, root.join("linked")).unwrap();
        assert_eq!(ready(&root.join("linked"), true).library.label(), "Servo 1.2.2");
        assert!(read_folder(&root.join("missing"), true).is_err());
        fs::create_dir(root.join("empty")).unwrap();
        assert!(read_folder(&root.join("empty"), true).unwrap_err().to_string().contains("No library"));
        fs::remove_dir_all(&root).unwrap();
    }
}
