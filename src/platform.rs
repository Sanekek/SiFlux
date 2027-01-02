//! Everything that differs between operating systems: private folders, links, locks, atomic
//! renames and child processes. Other modules call this one instead of the system.
//! Features that only work on Linux so far call [`linux_only`], so users read why.
#[cfg(target_os = "linux")]
pub mod limit;
#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(unix, path = "platform/unix.rs")]
mod system;
mod tool;

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};
pub use system::{
    create_dir, create_file, dir_writable, local_time, make_program, open_file, open_own_file, open_text,
    patiently, read_at, show_in_folder, write_at,
};
#[cfg(target_os = "linux")]
pub use system::{kill_group, own_group, unshare_path};
pub use tool::{Pipes, Reach, Tool, limits_files, limits_sockets};

/// Locates an executable in `PATH`, falling back to standard system directories on Unix.
#[cfg(unix)]
pub fn find_program(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let is_exec = |p: &Path| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    let env_paths = std::env::var_os("PATH");
    let from_env = env_paths.as_deref().into_iter().flat_map(std::env::split_paths);
    let defaults = ["/usr/bin", "/bin", "/usr/local/bin"].into_iter().map(PathBuf::from);
    from_env.chain(defaults).map(|dir| dir.join(name)).find(|p| is_exec(p))
}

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
        "The Arduino compiler cannot open {}, because its name has letters from another language than Windows uses. Set SIFLUX_TOOLS to a new folder with plain letters, such as C:\\SiFlux\\Tools, and start SiFlux again.",
        path.display()
    ))
}

/// Fails if programs for Windows cannot open the files of a compiler in this folder. `longest` counts the
/// characters after the folder in the longest path that the compiler asks for.
pub fn check_path_length(folder: &Path, longest: usize) -> Result<(), String> {
    if !cfg!(windows) || has_room(folder, longest) {
        return Ok(());
    }
    Err(format!(
        "The path {} is too long for the compiler. Windows allows 259 characters in the path of a file. Set SIFLUX_TOOLS to a short new folder, such as C:\\SiFlux\\Tools, and start SiFlux again.",
        folder.display()
    ))
}

/// Whether a file `longest` UTF-16 code units inside `folder` fits in Windows' 259-character path limit.
pub fn has_room(folder: &Path, longest: usize) -> bool {
    folder.to_string_lossy().encode_utf16().count() + 1 + longest <= 259
}

/// Fails if the computer lacks something that the compilers need, with what to do about it.
pub fn check_tool_support() -> Result<(), String> {
    system::check_tool_support()
}

/// Fails if tools cannot find Python 3, which the build steps of some boards run.
pub fn check_python() -> Result<(), String> {
    if cfg!(target_os = "macos") {
        // `/usr/bin/python3` is always a stub on macOS; look inside Command Line Tools or Xcode instead.
        let folders =
            ["/Library/Developer/CommandLineTools/usr/bin", "/Applications/Xcode.app/Contents/Developer/usr/bin"];
        if folders.iter().any(|folder| Path::new(folder).join("python3").is_file()) {
            return Ok(());
        }
        return Err(
            "Builds for this board need Python 3. Open Terminal, run “xcode-select --install”, then try again."
                .into(),
        );
    }
    #[cfg(unix)]
    if find_program("python3").is_some() {
        return Ok(());
    }
    python_in(&["/usr/bin", "/bin"])
}

fn python_in(folders: &[&str]) -> Result<(), String> {
    if folders.iter().any(|folder| Path::new(folder).join("python3").is_file()) {
        return Ok(());
    }
    Err("Builds for this board need Python 3. Install python3 with your package manager, then try again.".into())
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

    pub fn file_id(&self) -> io::Result<(u64, u64)> {
        system::file_id(&self.file)
    }

    pub fn same(&self, other: &Self) -> io::Result<bool> {
        Ok(self.file_id()? == other.file_id()?)
    }

    pub fn metadata(&self) -> io::Result<std::fs::Metadata> {
        self.file.metadata()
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

pub fn write_all_at(file: &File, mut buf: &[u8], mut at: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match write_at(file, buf, at) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                buf = &buf[n..];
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
