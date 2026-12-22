//! Everything that differs between operating systems: private folders, links, locks, atomic
//! renames and child processes. Other modules call this one instead of the system.
//! Features that only work on Linux so far call [`linux_only`], so users read why.
#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(unix, path = "platform/unix.rs")]
mod system;
mod tool;

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};
pub use system::{create_dir, create_file, local_time, make_program, open_file, open_own_file, read_at};
#[cfg(target_os = "linux")]
pub use system::{kill_group, own_group};
pub use tool::Tool;

/// Refuses a feature that has no Windows or macOS version yet.
pub fn linux_only(what: &str) -> Result<(), String> {
    if cfg!(target_os = "linux") { Ok(()) } else { Err(format!("{what} needs Linux for now.")) }
}

/// Fails if compilers cannot work in a folder with this name. The AVR compiler for Windows only
/// understands the letters of the system's language.
pub fn check_tool_path(path: &Path) -> Result<(), String> {
    if system::understood_by_tools(path) {
        return Ok(());
    }
    Err(format!(
        "The Arduino compiler cannot open {}, because its name has letters from another language than Windows uses. Set SIFLUX_TOOLS to a folder with plain letters, such as C:\\SiFlux\\Tools, and start SiFlux again.",
        path.display()
    ))
}

/// Fails if the computer lacks something that the compilers need, with what to do about it.
pub fn check_tool_support() -> Result<(), String> {
    system::check_tool_support()
}

/// An open folder. Use [`Dir::path`] for its contents: while the folder is open that path cannot
/// start to mean another folder. Windows refuses to rename or remove a folder that is open.
#[derive(Debug)]
pub struct Dir {
    file: File,
    path: PathBuf,
}

impl Dir {
    fn hold(file: File) -> io::Result<Self> {
        Ok(Self { path: system::held_path(&file)?, file })
    }

    /// Opens a folder, unless the last part of `path` is a link.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::hold(system::open_dir(path)?)
    }

    /// Opens a folder for access to its contents, unless any part of `path` is a link.
    pub fn open_unlinked(path: &Path) -> io::Result<Self> {
        Self::hold(system::open_unlinked(path)?)
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Self::hold(self.file.try_clone()?)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.path.join(name)
    }

    /// Where the folder is, for people to read.
    pub fn location(&self) -> io::Result<PathBuf> {
        system::location(&self.file)
    }

    /// The user owns the folder and no other user can change it.
    pub fn is_own(&self) -> io::Result<bool> {
        system::is_own(&self.file)
    }

    /// The user owns the folder and no other user can read or change it.
    pub fn is_private(&self) -> io::Result<bool> {
        system::is_private(&self.file)
    }

    /// No other user can replace an entry that the user owns, as in a home or temporary folder.
    pub fn keeps_entries(&self) -> io::Result<bool> {
        system::keeps_entries(&self.file)
    }

    /// Takes the folder for this process, without waiting. Keep both values to keep the lock.
    pub fn try_lock(&self) -> io::Result<Lock> {
        system::try_lock(self).map(Lock)
    }

    /// Makes created, renamed and removed entries survive a power loss.
    pub fn sync(&self) -> io::Result<()> {
        system::sync(&self.file)
    }

    /// Renames an entry in one step. Fails if `to` exists.
    pub fn rename_new(&self, from: &str, to: &str) -> io::Result<()> {
        system::rename_new(self, from, to)
    }

    /// Puts folder `new` in the place of folder `current`, which takes the name `new`.
    /// One step on Unix. Windows needs three, and [`Dir::repair_swap`] finishes them after a crash.
    pub fn swap(&self, new: &str, current: &str) -> io::Result<()> {
        system::swap(self, new, current)
    }

    /// Finishes or takes back a swap with folder `new` that a crash interrupted.
    pub fn repair_swap(&self, new: &str) -> io::Result<()> {
        system::repair_swap(self, new)
    }
}

/// Released when dropped.
#[derive(Debug, Default)]
pub struct Lock(#[allow(dead_code, reason = "held for its drop")] Option<File>);

/// Fails if any part of `path` is a link.
pub fn check_unlinked(path: &Path) -> io::Result<()> {
    system::check_unlinked(path)
}

pub fn read_exact_at(file: &File, mut buf: &mut [u8], mut at: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match read_at(file, buf, at) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                at += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn linked() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Links are not supported here")
}

#[cfg(test)]
mod tests;
