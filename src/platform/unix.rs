//! Linux and macOS.
use super::{Dir, linked};
use std::{
    ffi::{CString, OsStr},
    fs::{DirBuilder, File, Metadata, OpenOptions, TryLockError},
    io,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn check(result: libc::c_int) -> io::Result<()> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

pub fn open_dir(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(path)
}

/// Opens a regular file that is not a link. Never waits for a pipe or device.
pub fn open_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Not a regular file"));
    }
    Ok(file)
}

fn owned(meta: &Metadata, others: u32) -> bool {
    // SAFETY: geteuid has no arguments and cannot fail.
    meta.uid() == unsafe { libc::geteuid() } && meta.mode() & others == 0
}

/// Opens a regular file that only the user can change and that has no second name.
pub fn open_own_file(path: &Path) -> io::Result<File> {
    let check = |meta: Metadata| {
        if meta.is_file() && owned(&meta, 0o022) && meta.nlink() == 1 {
            return Ok(());
        }
        let message = "Use owned local files without links or shared write access";
        Err(io::Error::new(io::ErrorKind::PermissionDenied, message))
    };
    // Opening a device can already have an effect, so look before opening.
    #[cfg(target_os = "linux")]
    {
        let held = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_PATH).open(path)?;
        check(held.metadata()?)?;
        File::open(held_path(&held)?)
    }
    #[cfg(target_os = "macos")]
    {
        check(path.symlink_metadata()?)?;
        let file = open_file(path)?;
        check(file.metadata()?)?;
        Ok(file)
    }
}

/// Opens the user's text editor. Returns when the system has started it, or when it closes.
pub fn open_text(path: &Path) -> io::Result<()> {
    if cfg!(target_os = "macos") {
        start("/usr/bin/open", &["-t".as_ref(), path.as_os_str()])
    } else {
        start("xdg-open", &[path.as_os_str()])
    }
}

/// Opens the folder that holds a file or folder. The file manager also selects it there if it can.
pub fn show_in_folder(path: &Path) -> io::Result<()> {
    if cfg!(target_os = "macos") {
        return start("/usr/bin/open", &["-R".as_ref(), path.as_os_str()]);
    }
    let uris = format!("['{}']", file_uri(path));
    let ask = "call --session --timeout 5 --dest org.freedesktop.FileManager1 --object-path /org/freedesktop/FileManager1 --method org.freedesktop.FileManager1.ShowItems";
    let ask: Vec<&OsStr> = ask.split(' ').chain([uris.as_str(), ""]).map(OsStr::new).collect();
    start("gdbus", &ask).or_else(|_| start("xdg-open", &[path.parent().unwrap_or(path).as_os_str()]))
}

fn file_uri(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(byte.into());
        } else {
            _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

/// Runs a program of the system that can stay open when SiFlux ends.
fn start(program: &str, arguments: &[&OsStr]) -> io::Result<()> {
    use std::process::Stdio;
    let mut cmd = std::process::Command::new(program);
    cmd.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    if cmd.status()?.success() { Ok(()) } else { Err(io::Error::other("No program opened it")) }
}

/// Creates a folder that only the user can open. Fails if it exists.
pub fn create_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

/// Creates a file that only the user can open. Fails if it exists.
pub fn create_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Lets the user run a file. Fails if it is missing.
pub fn make_program(path: &Path) -> io::Result<()> {
    open_file(path)?.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
}

/// Whether the current user can create and replace entries in `dir`, without writing to disk.
pub fn dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let Ok(c_path) = CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a valid NUL-terminated path string.
    unsafe { libc::faccessat(libc::AT_FDCWD, c_path.as_ptr(), libc::W_OK | libc::X_OK, libc::AT_EACCESS) == 0 }
}

pub fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    FileExt::read_at(file, buf, at)
}

pub fn write_at(file: &File, buf: &[u8], at: u64) -> io::Result<usize> {
    FileExt::write_at(file, buf, at)
}

pub fn file_id(file: &File) -> io::Result<(u64, u64)> {
    let meta = file.metadata()?;
    if meta.nlink() == 0 {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Directory removed"));
    }
    Ok((meta.dev(), meta.ino()))
}

pub fn is_own(dir: &File) -> io::Result<bool> {
    Ok(owned(&dir.metadata()?, 0o022))
}

pub fn is_private(dir: &File) -> io::Result<bool> {
    Ok(owned(&dir.metadata()?, 0o077))
}

pub fn keeps_entries(dir: &File) -> io::Result<bool> {
    // In a sticky folder such as /tmp only owners can replace their entries.
    let mode = dir.metadata()?.mode();
    Ok(mode & 0o022 == 0 || mode & 0o1000 != 0)
}

pub fn try_lock(dir: &Dir) -> io::Result<Option<File>> {
    // A program that another thread is starting right now shares the lock until it runs, so a
    // released lock can stay for a moment.
    let end = Instant::now() + Duration::from_millis(200);
    loop {
        match dir.file.try_lock() {
            Ok(()) => return Ok(None),
            Err(TryLockError::WouldBlock) if Instant::now() < end => std::thread::sleep(Duration::from_millis(2)),
            Err(e) => return Err(e.into()),
        }
    }
}

pub fn sync(dir: &File) -> io::Result<()> {
    dir.sync_all()
}

pub fn check_unlinked(path: &Path) -> io::Result<()> {
    if path.canonicalize()? != path { Err(linked()) } else { Ok(()) }
}

pub fn rename_new(dir: &Dir, from: &str, to: &str) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    return rename(dir, from, to, libc::RENAME_NOREPLACE);
    #[cfg(target_os = "macos")]
    return rename(dir, from, to, libc::RENAME_EXCL);
}

fn rename(dir: &Dir, from: &str, to: &str, flags: libc::c_uint) -> io::Result<()> {
    let (from, to) = (CString::new(from)?, CString::new(to)?);
    let fd = dir.file.as_raw_fd();
    // SAFETY: both names are NUL-terminated and the folder stays open during the call.
    #[cfg(target_os = "linux")]
    let result = unsafe { libc::renameat2(fd, from.as_ptr(), fd, to.as_ptr(), flags) };
    // SAFETY: as above.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), flags) };
    check(result)
}

/// A path through the descriptor, which stays valid even if the folder moves.
#[cfg(target_os = "linux")]
pub fn held_path(dir: &File) -> io::Result<PathBuf> {
    Ok(PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())))
}

#[cfg(target_os = "linux")]
pub fn location(dir: &File) -> io::Result<PathBuf> {
    std::fs::read_link(held_path(dir)?)
}

/// macOS cannot open paths through a descriptor. Callers check that only the user can move
/// their folders, so the real path is safe to use.
#[cfg(target_os = "macos")]
pub fn held_path(dir: &File) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut path = vec![0_u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes a NUL-terminated path of at most PATH_MAX bytes.
    check(unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) })?;
    path.truncate(path.iter().position(|&b| b == 0).unwrap_or(path.len()));
    Ok(std::ffi::OsString::from_vec(path).into())
}

#[cfg(target_os = "macos")]
pub fn location(dir: &File) -> io::Result<PathBuf> {
    held_path(dir)
}

#[cfg(target_os = "linux")]
pub fn open_unlinked(path: &Path) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Use an absolute path"));
    }
    let mut dir = File::open("/")?;
    for part in path.components() {
        match part {
            std::path::Component::RootDir | std::path::Component::CurDir => {}
            std::path::Component::Normal(name) => {
                // O_PATH, because a parent may allow passing through but not listing.
                dir = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_DIRECTORY)
                    .open(held_path(&dir)?.join(name))?;
            }
            _ => return Err(linked()),
        }
    }
    Ok(dir)
}

#[cfg(target_os = "macos")]
pub fn open_unlinked(path: &Path) -> io::Result<File> {
    let dir = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW_ANY | libc::O_DIRECTORY).open(path)?;
    Ok(dir)
}

/// Year, month, day, hour and minute in the user's time zone.
pub fn local_time(seconds: i64) -> Option<[i32; 5]> {
    // SAFETY: localtime_r initializes the caller-owned value on success.
    let t = unsafe {
        let mut t = std::mem::MaybeUninit::uninit();
        if libc::localtime_r(&seconds, t.as_mut_ptr()).is_null() {
            return None;
        }
        t.assume_init()
    };
    Some([t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min])
}

pub fn patiently(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    action()
}

pub fn understood_by_tools(_: &Path) -> bool {
    true
}

/// Returns a working `unshare` binary if unprivileged user namespaces are supported on this system.
#[cfg(target_os = "linux")]
pub fn unshare_path() -> Option<PathBuf> {
    static UNSHARE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    UNSHARE
        .get_or_init(|| {
            let unshare = super::find_program("unshare")?;
            let probe = super::find_program("true")?;
            let ok = std::process::Command::new(&unshare)
                .args(["--user", "--map-root-user", "--net", "--pid", "--fork", "--kill-child=KILL"])
                .arg(&probe)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            ok.then_some(unshare)
        })
        .clone()
}

#[cfg(target_os = "linux")]
pub fn check_tool_support() -> Result<(), String> {
    // Builds use `unshare` when unprivileged user namespaces are available, and fall back to
    // Landlock + process-group isolation otherwise.
    Ok(())
}

/// Arduino only has an Intel version of the AVR compiler for the Mac.
#[cfg(target_os = "macos")]
pub fn check_tool_support() -> Result<(), String> {
    if cfg!(target_arch = "x86_64") || Path::new("/Library/Apple/usr/libexec/oah/libRosettaRuntime").exists() {
        return Ok(());
    }
    Err("Arduino's compiler needs Rosetta on this Mac. Open Terminal, run “softwareupdate --install-rosetta”, then try again.".into())
}

/// Starts the child in its own process group, which the kernel kills if SiFlux dies.
#[cfg(target_os = "linux")]
pub fn own_group(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: only async-signal-safe system calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            check(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL))?;
            // The parent may have died before the call above.
            if libc::getppid() != parent {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
}

/// Signals a child started with [`own_group`] and everything it started. Call it before `wait`.
#[cfg(target_os = "linux")]
pub fn kill_group(child: &std::process::Child, signal: libc::c_int) {
    // SAFETY: the child leads its own group and is not reaped yet, so the ID is still its own.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_addresses_for_the_file_manager() {
        let path = Path::new("/home/me/Türen & 'Co', 50%/a.ino");
        assert_eq!(file_uri(path), "file:///home/me/T%C3%BCren%20%26%20%27Co%27%2C%2050%25/a.ino");
    }
}
