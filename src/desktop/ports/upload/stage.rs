//! One upload per private tool root. The same nonblocking root lock protects
//! creation, the entire transfer, normal teardown and restart cleanup.
use super::{directory, same};
use crate::{Result, live};
use std::{
    fs::{self, DirBuilder, File},
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const NAME: &str = ".siflux-upload-v1";
const PREP: &str = ".preparing";
const WRITE: &str = ".writing";

fn pinned(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

fn stamp(dir: &File) -> io::Result<String> {
    let m = dir.metadata()?;
    Ok(format!("SiFlux upload v1 {}\n", m.ino()))
}

pub(super) struct Stage(pub(super) PathBuf, File);

impl Stage {
    pub(super) fn create(root: &Path) -> Result<Self> {
        let path = root.join(NAME);
        DirBuilder::new().mode(0o700).create(&path).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                io::Error::other("Unfinished upload. Restart SiFlux to check the tool folder.")
            } else {
                e
            }
        })?;
        let dir = directory(&path)?;
        let stage = Self(path, dir);
        stage.write(PREP, stamp(&stage.1)?.as_bytes(), 0o400)?;
        Ok(stage)
    }

    pub(super) fn write(&self, name: &str, bytes: &[u8], mode: u32) -> Result<()> {
        File::options()
            .create_new(true)
            .write(true)
            .mode(mode)
            .open(pinned(&self.1).join(name))?
            .write_all(bytes)?;
        Ok(())
    }

    pub(super) fn folder(&self, name: &str) -> Result<()> {
        Ok(DirBuilder::new().mode(0o700).create(pinned(&self.1).join(name))?)
    }

    pub(super) fn writing(&self) -> Result<()> {
        if !same(&self.1, &directory(&self.0)?)? {
            return Err("Upload directory changed".into());
        }
        let dir = pinned(&self.1);
        fs::rename(dir.join(PREP), dir.join(WRITE))?;
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if directory(&self.0).and_then(|f| same(&self.1, &f)).unwrap_or(false)
            && let Ok(marker) = clean(&self.1)
        {
            let _ = finish(&self.1, &self.0, marker);
        }
    }
}

/// An interrupted write stays visible across restarts until acknowledged.
/// Holds only the directory identity, never device access or a tool lock.
pub struct Interrupted {
    root: PathBuf,
    dir: File,
}

impl Interrupted {
    pub fn acknowledge(&self) -> Result<()> {
        let tools = live::desktop_tools(&self.root)?;
        let path = tools.root.join(NAME);
        finish(&self.dir, &path, WRITE)
    }
}

fn finish(dir: &File, path: &Path, marker: &str) -> Result<()> {
    let base = pinned(dir);
    if !same(dir, &directory(path)?)?
        || fs::read_dir(&base)?.take(2).count() != 1
        || live::read(&base.join(marker), 80)? != stamp(dir)?.as_bytes()
    {
        return Err("Upload directory changed".into());
    }
    fs::remove_file(base.join(marker))?;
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
    let dir = directory(&path)?;
    let meta = dir.metadata()?;
    let parent = tools.root.metadata()?;
    if meta.mode() & 0o777 != 0o700 || meta.uid() != parent.uid() || meta.dev() != parent.dev() {
        return Err("Unsafe upload directory".into());
    }
    if clean(&dir)? == WRITE {
        return Ok(Some(Interrupted { root: tools.root.clone(), dir }));
    }
    finish(&dir, &path, PREP)?;
    Ok(None)
}

fn clean(dir: &File) -> Result<&'static str> {
    let base = pinned(dir);
    let mut marker = None;
    let mut files = Vec::new();
    let mut budget = 4096;
    let meta = dir.metadata()?;
    let mut unpacked = None;
    for entry in fs::read_dir(&base)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("Invalid upload filename")?;
        match name {
            PREP | WRITE if marker.is_none() && entry.file_type()?.is_file() => {
                if live::read(&entry.path(), 80)? != stamp(dir)?.as_bytes() {
                    return Err("Invalid upload marker".into());
                }
                marker = Some(if name == WRITE { WRITE } else { PREP });
            }
            "esptool" | "esptool.py" | "bootloader.bin" | "partitions.bin" | "boot_app0.bin"
            | "application.bin" | "avrdude" | "avrdude.conf" | "application.hex"
                if entry.file_type()?.is_file() =>
            {
                files.push(entry.path())
            }
            _ if (name == "serial" || unpacked_by_esptool(name))
                && unpacked.is_none()
                && entry.file_type()?.is_dir() =>
            {
                let tree = directory(&entry.path())?;
                check_tree(&tree, &meta, &mut budget, 16)?;
                unpacked = Some((entry.path(), tree));
            }
            _ => return Err("Unexpected upload directory contents".into()),
        }
    }
    let marker = marker.ok_or("Missing upload marker")?;
    if let Some((path, tree)) = unpacked {
        if !same(&tree, &directory(&path)?)? {
            return Err("Unpacked tool changed".into());
        }
        fs::remove_dir_all(path)?;
    }
    for file in files {
        fs::remove_file(file)?;
    }
    Ok(marker)
}

/// PyInstaller unpacks esptool 5 below `_MEIxxxxxx`.
fn unpacked_by_esptool(name: &str) -> bool {
    name.strip_prefix("_MEI").is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

// Reject links and foreign trees before removing anything. Bound both traversal and descriptor depth.
fn check_tree(dir: &File, owner: &fs::Metadata, left: &mut usize, depth: usize) -> Result<()> {
    let m = dir.metadata()?;
    if depth == 0 || m.dev() != owner.dev() || m.uid() != owner.uid() {
        return Err("Unsafe unpacked tool directory".into());
    }
    for entry in fs::read_dir(pinned(dir))? {
        *left = left.checked_sub(1).ok_or("Oversize unpacked tool")?;
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            check_tree(&directory(&entry.path())?, owner, left, depth - 1)?;
        } else if !kind.is_file() {
            return Err("Unexpected unpacked tool entry".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::ports::upload::{serial::isolated_test_parent, tests::Fake};
    use std::os::unix::fs::symlink;

    fn root() -> Result<Fake> {
        let sys = Fake::new()?;
        fs::set_permissions(&sys.0, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(sys)
    }

    #[test]
    fn restart_cleanup_preserves_active_upload_and_repeats_warning_until_ack() -> Result<()> {
        if isolated_test_parent()? {
            return Ok(());
        }
        use std::{os::unix::process::ExitStatusExt, process::Command};
        if std::env::var_os("SIFLUX_TEST_STAGE_CHILD").is_some() {
            let root = std::env::current_dir()?;
            let _lock = live::desktop_tools(&root)?;
            let stage = Stage::create(&root)?;
            stage.write("application.bin", b"firmware", 0o400)?;
            let unpack = stage.0.join("_MEI123abc/lib");
            fs::create_dir_all(&unpack)?;
            fs::write(unpack.join("library"), b"tool")?;
            stage.writing()?;
            assert!(recover_upload(&root).is_err());
            assert!(unpack.exists() && stage.0.join("application.bin").exists());
            // SAFETY: terminate only this isolated fixture process without running Drop.
            unsafe { libc::raise(libc::SIGKILL) };
            unreachable!("SIGKILL returned");
        }
        let sys = root()?;
        let root = &sys.0;
        let status = Command::new(std::env::current_exe()?)
            .current_dir(root)
            .env("SIFLUX_TEST_STAGE_CHILD", "1")
            .args(["--exact", std::thread::current().name().unwrap()])
            .status()?;
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        let first = recover_upload(root)?.unwrap();
        assert_eq!(fs::read_dir(root.join(NAME))?.count(), 1);
        assert!(Stage::create(root).is_err());
        let second = recover_upload(root)?.unwrap();
        first.acknowledge()?;
        assert!(recover_upload(root)?.is_none());
        let fresh = Stage::create(root)?;
        fresh.writing()?;
        assert!(second.acknowledge().is_err());
        assert!(fresh.0.join(WRITE).exists());
        drop(fresh);
        assert!(!root.join(NAME).exists());
        Ok(())
    }

    #[test]
    fn restart_cleanup_rejects_swaps_links_and_unknown_contents() -> Result<()> {
        if isolated_test_parent()? {
            return Ok(());
        }
        let sys = root()?;
        let root = &sys.0;
        let path = root.join(NAME);
        let other = root.join("keep");
        fs::create_dir(&other)?;
        fs::write(other.join("application.hex"), b"keep")?;
        symlink(&other, &path)?;
        assert!(recover_upload(root).is_err());
        fs::remove_file(&path)?;
        let stage = Stage::create(root)?;
        stage.write("application.hex", b"hex", 0o400)?;
        for name in ["_MEIaabbcc", "serial"] {
            stage.folder(name)?;
            symlink(&other, path.join(name).join("link"))?;
            assert!(recover_upload(root).is_err());
            fs::remove_file(path.join(name).join("link"))?;
            fs::remove_dir(path.join(name))?;
        }
        stage.folder("serial")?;
        stage.folder("serial/tools")?;
        stage.write("serial/tools/list_ports.py", b"tool", 0o400)?;
        stage.write("esptool.py", b"tool", 0o400)?;
        fs::write(path.join("unexpected"), b"user")?;
        assert!(recover_upload(root).is_err());
        assert!(path.join("application.hex").exists());
        fs::remove_file(path.join("unexpected"))?;
        fs::rename(&path, root.join("original"))?;
        DirBuilder::new().mode(0o700).create(&path)?;
        fs::copy(root.join("original").join(PREP), path.join(PREP))?;
        drop(stage);
        assert!(recover_upload(root).is_err());
        fs::remove_file(path.join(PREP))?;
        fs::remove_dir(&path)?;
        fs::rename(root.join("original"), &path)?;
        assert!(recover_upload(root)?.is_none());
        assert!(!path.exists());
        assert_eq!(fs::read(other.join("application.hex"))?, b"keep");
        Ok(())
    }
}
