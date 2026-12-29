//! One upload per private tool root. The same nonblocking root lock protects
//! creation, the entire transfer, normal teardown and restart cleanup.
use crate::{Result, live, platform};
#[cfg(unix)]
use std::fs::File;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

const NAME: &str = ".siflux-upload-v1";
const PREP: &str = ".preparing";
const WRITE: &str = ".writing";
const MARKER_MAX: u64 = 128;

#[cfg(target_os = "linux")]
fn pinned(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

#[cfg(not(target_os = "linux"))]
fn pinned(dir: &platform::Dir) -> PathBuf {
    dir.path().to_owned()
}

#[cfg(unix)]
fn dir_stamp(dir: &HeldDir) -> io::Result<String> {
    #[cfg(target_os = "linux")]
    {
        Ok(format!("SiFlux upload v1 {}\n", dir.0.metadata()?.ino()))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(format!("SiFlux upload v1 {}\n", dir.0.file_id()?.1))
    }
}

#[cfg(windows)]
fn dir_stamp_prefix(dir: &HeldDir) -> io::Result<String> {
    let (vol, idx) = dir.0.file_id()?;
    Ok(format!("SiFlux upload v1 {vol}:{idx} "))
}

#[cfg(windows)]
fn valid_windows_stamp(bytes: &[u8], prefix: &str) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let token = text.strip_prefix(prefix)?.strip_suffix('\n')?;
    let hex = token.strip_prefix("s-")?;
    if hex.len() != 32 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    Some(text.to_owned())
}

struct HeldDir(#[cfg(target_os = "linux")] File, #[cfg(not(target_os = "linux"))] platform::Dir);

impl HeldDir {
    fn open(path: &Path) -> Result<Self> {
        #[cfg(target_os = "linux")]
        {
            Ok(Self(super::directory(path)?))
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(Self(platform::Dir::open(path)?))
        }
    }

    fn base(&self) -> PathBuf {
        pinned(&self.0)
    }

    fn matches(&self, other: &Self) -> Result<bool> {
        #[cfg(target_os = "linux")]
        {
            super::same(&self.0, &other.0)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(self.0.same(&other.0)?)
        }
    }
}

pub(super) struct Stage {
    pub(super) path: PathBuf,
    dir: Option<HeldDir>,
}

impl Stage {
    pub(super) fn create(root: &Path) -> Result<Self> {
        let path = root.join(NAME);
        platform::create_dir(&path).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                io::Error::other("Unfinished upload. Restart SiFlux to check the tool folder.")
            } else {
                e
            }
        })?;
        let dir = HeldDir::open(&path)?;
        #[cfg(unix)]
        let stamp = dir_stamp(&dir)?;
        #[cfg(windows)]
        let stamp = format!("{}{}\n", dir_stamp_prefix(&dir)?, live::new_id("s")?);
        let stage = Self { path, dir: Some(dir) };
        stage.write(PREP, stamp.as_bytes(), false)?;
        Ok(stage)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn write_mode(&self, name: &str, bytes: &[u8], mode: u32) -> Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        let dir = self.dir.as_ref().ok_or("Upload directory closed")?;
        File::options().create_new(true).write(true).mode(mode).open(dir.base().join(name))?.write_all(bytes)?;
        Ok(())
    }

    fn join_rel(base: PathBuf, rel: &str) -> PathBuf {
        rel.split('/').filter(|part| !part.is_empty()).fold(base, |path, part| path.join(part))
    }

    pub(super) fn write(&self, name: &str, bytes: &[u8], executable: bool) -> Result<()> {
        let dir = self.dir.as_ref().ok_or("Upload directory closed")?;
        let target = Self::join_rel(dir.base(), name);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mode = if executable { 0o500 } else { 0o400 };
            File::options().create_new(true).write(true).mode(mode).open(target)?.write_all(bytes)?;
            Ok(())
        }
        #[cfg(windows)]
        {
            let _ = executable;
            let mut file = platform::create_file(&target)?;
            file.write_all(bytes)?;
            Ok(())
        }
    }

    pub(super) fn folder(&self, name: &str) -> Result<()> {
        let dir = self.dir.as_ref().ok_or("Upload directory closed")?;
        Ok(platform::create_dir(&Self::join_rel(dir.base(), name))?)
    }

    pub(super) fn writing(&self) -> Result<()> {
        let dir = self.dir.as_ref().ok_or("Upload directory closed")?;
        if !dir.matches(&HeldDir::open(&self.path)?)? {
            return Err("Upload directory changed".into());
        }
        let base = dir.base();
        fs::rename(base.join(PREP), base.join(WRITE))?;
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if let Some(dir) = self.dir.take()
            && HeldDir::open(&self.path).and_then(|fresh| dir.matches(&fresh)).unwrap_or(false)
            && let Ok((marker, stamp)) = clean(&dir)
        {
            let _ = finish(dir, &self.path, marker, &stamp);
        }
    }
}

/// An interrupted write stays visible across restarts until acknowledged.
/// Holds only the directory identity, never device access or a tool lock.
pub struct Interrupted {
    root: PathBuf,
    #[cfg(unix)]
    dir: Mutex<Option<HeldDir>>,
    #[cfg(windows)]
    identity: Mutex<Option<((u64, u64), String)>>,
}

impl Interrupted {
    pub fn acknowledge(&self) -> Result<()> {
        let tools = live::desktop_tools(&self.root)?;
        let path = tools.root.join(NAME);
        #[cfg(unix)]
        {
            let mut slot = self.dir.lock().map_err(|_| "Upload recovery unavailable")?;
            let Some(dir) = slot.take() else {
                return Err("Upload directory already acknowledged".into());
            };
            let stamp = dir_stamp(&dir)?;
            finish(dir, &path, WRITE, &stamp)?;
        }
        #[cfg(windows)]
        {
            let mut slot = self.identity.lock().map_err(|_| "Upload recovery unavailable")?;
            let Some((expected_id, expected_stamp)) = slot.take() else {
                return Err("Upload directory already acknowledged".into());
            };
            let dir = HeldDir::open(&path)?;
            if !dir.0.is_private().unwrap_or(false) || dir.0.file_id()? != expected_id {
                return Err("Upload directory changed".into());
            }
            finish(dir, &path, WRITE, &expected_stamp)?;
        }
        Ok(())
    }
}

fn finish(dir: HeldDir, path: &Path, marker: &str, expected_stamp: &str) -> Result<()> {
    let base = dir.base();
    let fresh = HeldDir::open(path)?;
    if !dir.matches(&fresh)?
        || fs::read_dir(&base)?.take(2).count() != 1
        || live::read(&base.join(marker), MARKER_MAX)? != expected_stamp.as_bytes()
    {
        return Err("Upload directory changed".into());
    }
    fs::remove_file(base.join(marker))?;
    // Windows refuses to remove a directory while any non-delete-shared handle to it stays open.
    drop(fresh);
    drop(dir);
    fs::remove_dir(path)?;
    Ok(())
}

/// Only visit the private staging slot, never glob historical or user folders.
pub fn recover_upload(root: &Path) -> Result<Option<Interrupted>> {
    let path = root.join(NAME);
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => {
            other?;
        }
    }
    let tools = live::desktop_tools(root)?;
    let dir = HeldDir::open(&path)?;
    #[cfg(unix)]
    {
        let meta = dir.0.metadata()?;
        let parent = tools.root.metadata()?;
        if meta.mode() & 0o777 != 0o700 || meta.uid() != parent.uid() || meta.dev() != parent.dev() {
            return Err("Unsafe upload directory".into());
        }
    }
    #[cfg(windows)]
    {
        if !dir.0.is_private().unwrap_or(false) {
            return Err("Unsafe upload directory".into());
        }
    }
    let (marker, stamp) = clean(&dir)?;
    if marker == WRITE {
        #[cfg(unix)]
        {
            return Ok(Some(Interrupted { root: tools.root.clone(), dir: Mutex::new(Some(dir)) }));
        }
        #[cfg(windows)]
        {
            let id = dir.0.file_id()?;
            // Drop the handle so a second window or caller can still remove the directory on acknowledge.
            drop(dir);
            return Ok(Some(Interrupted { root: tools.root.clone(), identity: Mutex::new(Some((id, stamp))) }));
        }
    }
    finish(dir, &path, PREP, &stamp)?;
    Ok(None)
}

fn clean(dir: &HeldDir) -> Result<(&'static str, String)> {
    let base = dir.base();
    let mut marker = None;
    let mut found_stamp = None;
    let mut files = Vec::new();
    let mut budget = 4096;
    #[cfg(unix)]
    let expected_stamp = dir_stamp(dir)?;
    #[cfg(windows)]
    let stamp_prefix = dir_stamp_prefix(dir)?;
    #[cfg(unix)]
    let owner = {
        let meta = dir.0.metadata()?;
        (meta.dev(), meta.uid())
    };
    #[cfg(windows)]
    let owner = dir.0.file_id()?.0;
    let mut unpacked = None;
    for entry in fs::read_dir(&base)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("Invalid upload filename")?;
        match name {
            PREP | WRITE if marker.is_none() && entry.file_type()?.is_file() => {
                let bytes = live::read(&entry.path(), MARKER_MAX)?;
                #[cfg(unix)]
                {
                    if bytes != expected_stamp.as_bytes() {
                        return Err("Invalid upload marker".into());
                    }
                    found_stamp = Some(expected_stamp.clone());
                }
                #[cfg(windows)]
                {
                    found_stamp = Some(valid_windows_stamp(&bytes, &stamp_prefix).ok_or("Invalid upload marker")?);
                }
                marker = Some(if name == WRITE { WRITE } else { PREP });
            }
            "esptool" | "esptool.exe" | "esptool.py" | "launcher.py" | "bootloader.bin" | "partitions.bin"
            | "boot_app0.bin" | "application.bin" | "avrdude" | "avrdude.exe" | "avrdude.conf"
            | "application.hex"
                if entry.file_type()?.is_file() =>
            {
                files.push(entry.path())
            }
            _ if (name == "serial" || unpacked_by_esptool(name))
                && unpacked.is_none()
                && entry.file_type()?.is_dir() =>
            {
                let tree = HeldDir::open(&entry.path())?;
                check_tree(&tree, owner, &mut budget, 16)?;
                unpacked = Some((entry.path(), tree));
            }
            _ => return Err("Unexpected upload directory contents".into()),
        }
    }
    let (marker, stamp) = marker.zip(found_stamp).ok_or("Missing upload marker")?;
    if let Some((path, tree)) = unpacked {
        if !tree.matches(&HeldDir::open(&path)?)? {
            return Err("Unpacked tool changed".into());
        }
        drop(tree);
        remove_patiently(|| fs::remove_dir_all(&path))?;
    }
    for file in files {
        remove_patiently(|| fs::remove_file(&file))?;
    }
    Ok((marker, stamp))
}

/// On Windows, a terminated PyInstaller child or antivirus scanner can briefly hold `_MEI...` DLLs
/// after `TerminateJobObject` returns. Retry transient access/sharing errors before giving up.
fn remove_patiently(mut step: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    #[cfg(windows)]
    {
        for _ in 0..25 {
            match step() {
                Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 145)) => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                result => return result,
            }
        }
    }
    step()
}

/// PyInstaller unpacks esptool 5 below `_MEI...` (6 chars on Unix, PID+counter digits on Windows).
fn unpacked_by_esptool(name: &str) -> bool {
    name.strip_prefix("_MEI")
        .is_some_and(|s| (1..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

// Reject links and foreign trees before removing anything. Bound both traversal and descriptor depth.
#[cfg(unix)]
fn check_tree(dir: &HeldDir, owner: (u64, u32), left: &mut usize, depth: usize) -> Result<()> {
    let base = dir.base();
    let m = dir.0.metadata()?;
    if depth == 0 || (m.dev(), m.uid()) != owner {
        return Err("Unsafe unpacked tool directory".into());
    }
    for entry in fs::read_dir(&base)? {
        *left = left.checked_sub(1).ok_or("Oversize unpacked tool")?;
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            check_tree(&HeldDir::open(&entry.path())?, owner, left, depth - 1)?;
        } else if !kind.is_file() {
            return Err("Unexpected unpacked tool entry".into());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn check_tree(dir: &HeldDir, volume: u64, left: &mut usize, depth: usize) -> Result<()> {
    let base = dir.base();
    if depth == 0 || dir.0.file_id()?.0 != volume || !dir.0.is_private().unwrap_or(false) {
        return Err("Unsafe unpacked tool directory".into());
    }
    for entry in fs::read_dir(&base)? {
        *left = left.checked_sub(1).ok_or("Oversize unpacked tool")?;
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            check_tree(&HeldDir::open(&entry.path())?, volume, left, depth - 1)?;
        } else if !kind.is_file() {
            return Err("Unexpected unpacked tool entry".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
