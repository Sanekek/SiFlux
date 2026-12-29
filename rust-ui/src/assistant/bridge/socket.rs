//! The private Unix socket between `siflux mcp` and the window:
//! `$XDG_RUNTIME_DIR/siflux/bridge.sock` on Linux and `~/Library/Application Support/SiFlux/bridge/bridge.sock`
//! on macOS. Only processes of the same user can connect.
use crate::Result;
use embedded_lab::platform::create_dir;
use std::{
    fs, io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const SOCKET: &str = "bridge.sock";
pub type Stream = UnixStream;

/// The window's end. Removes the socket when dropped.
pub struct Socket {
    path: PathBuf,
    listener: UnixListener,
    wake_read: OwnedFd,
    wake_write: OwnedFd,
    closed: AtomicBool,
}

fn wake_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: `fds` has room for 2 file descriptors.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `pipe` succeeded and returned two newly owned descriptors.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in [&read, &write] {
        // SAFETY: `fd` is open and valid.
        unsafe {
            let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
            if flags < 0 || libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok((read, write))
}

impl Socket {
    pub fn listen(runtime: Option<&std::ffi::OsStr>) -> Result<Self> {
        let path = directory(runtime, true)?.join(SOCKET);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_socket() || meta.uid() != uid() {
                return Err("The SiFlux bridge path exists and is not a SiFlux socket.".into());
            }
            if UnixStream::connect(&path).is_ok() {
                return Err("Another SiFlux window already accepts MCP clients.".into());
            }
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        let (wake_read, wake_write) = wake_pipe()?;
        let socket = Self { path, listener, wake_read, wake_write, closed: AtomicBool::new(false) };
        fs::set_permissions(&socket.path, fs::Permissions::from_mode(0o600))?;
        Ok(socket)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Waits for the next client. Fails for other users and after [`Socket::close`].
    pub fn accept(&self) -> io::Result<Stream> {
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let mut fds = [
                libc::pollfd { fd: self.listener.as_raw_fd(), events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: self.wake_read.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            ];
            // SAFETY: `fds` points to 2 valid pollfd entries whose descriptors stay live for `&self`.
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
            if rc < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if self.closed.load(Ordering::Acquire) || fds[1].revents != 0 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if fds[0].revents != 0 {
                let (stream, _) = self.listener.accept()?;
                // The socket mode already excludes other users; check the peer anyway.
                if peer_uid(&stream)? != uid() {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                return Ok(stream);
            }
        }
    }

    /// Makes a waiting [`Socket::accept`] return on both Linux and macOS.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let byte = 1u8;
        // SAFETY: `wake_write` is a live nonblocking pipe descriptor.
        unsafe {
            let _ = libc::write(self.wake_write.as_raw_fd(), (&raw const byte).cast(), 1);
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// The client's end. Tests use their own runtime directory instead of `XDG_RUNTIME_DIR`.
pub fn connect(runtime: Option<&std::ffi::OsStr>) -> std::result::Result<Stream, String> {
    let path =
        socket(runtime).map_err(|e| format!("{e} Turn on External apps in SiFlux's AI menu, then retry."))?;
    let stream = UnixStream::connect(path).map_err(|_| {
        "SiFlux is not running or does not let external apps connect. Open SiFlux, then retry.".to_owned()
    })?;
    if peer_uid(&stream).ok() != Some(uid()) {
        return Err("The SiFlux bridge belongs to another user.".into());
    }
    Ok(stream)
}

fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The user of the process on the other end of a connected socket.
fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    #[cfg(target_os = "linux")]
    {
        let mut cred = libc::ucred { pid: 0, uid: u32::MAX, gid: u32::MAX };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: SO_PEERCRED writes one ucred into the provided buffer.
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut cred).cast(),
                &mut len,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(cred.uid)
    }
    #[cfg(target_os = "macos")]
    {
        let (mut euid, mut egid) = (u32::MAX, u32::MAX);
        // SAFETY: `getpeereid` writes euid and egid into the provided locals.
        if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut euid, &mut egid) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(euid)
    }
}

/// A directory owned by this user with mode 0700, never a link.
fn private(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid() && m.permissions().mode() & 0o777 == 0o700)
}

/// The runtime directory: an absolute `XDG_RUNTIME_DIR`, otherwise systemd-logind's
/// `/run/user/<uid>`. MCP clients such as Claude Desktop may start servers without the
/// variable, so both sides must resolve the same directory.
fn runtime_dir(runtime: Option<&std::ffi::OsStr>, fallback: &Path) -> Option<PathBuf> {
    match runtime {
        Some(dir) => Some(PathBuf::from(dir)).filter(|p| p.is_absolute()),
        None => fallback.is_dir().then(|| fallback.to_path_buf()),
    }
}

/// `<runtime directory>/siflux` on Linux, or `~/Library/Application Support/SiFlux/bridge` on macOS
/// (or `<runtime>/siflux` when `runtime` is explicitly provided). Created when `create` is set.
fn directory(runtime: Option<&std::ffi::OsStr>, create: bool) -> Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        resolve(runtime, &PathBuf::from(format!("/run/user/{}", uid())), create)
    }
    #[cfg(target_os = "macos")]
    {
        if runtime.is_some() {
            return resolve(runtime, Path::new(""), create);
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("HOME is not set. Start SiFlux and the MCP client from your desktop session.")?;
        let app_dir = home.join("Library/Application Support/SiFlux");
        let dir = app_dir.join("bridge");
        if fs::symlink_metadata(&dir).is_err() {
            if !create {
                return Err("SiFlux is not running or does not let external apps connect.".into());
            }
            fs::create_dir_all(&app_dir)?;
            create_dir(&dir)?;
        }
        if !private(&dir) {
            return Err("The SiFlux runtime directory must be private to you (mode 0700).".into());
        }
        Ok(dir)
    }
}

fn resolve(runtime: Option<&std::ffi::OsStr>, fallback: &Path, create: bool) -> Result<PathBuf> {
    let runtime = runtime_dir(runtime, fallback)
        .ok_or("XDG_RUNTIME_DIR is not set. Start SiFlux and the MCP client from your desktop session.")?;
    if !private(&runtime) {
        return Err("XDG_RUNTIME_DIR must be a private directory owned by you (mode 0700).".into());
    }
    let dir = runtime.join("siflux");
    if fs::symlink_metadata(&dir).is_err() {
        if !create {
            return Err("SiFlux is not running or does not let external apps connect.".into());
        }
        create_dir(&dir)?;
    }
    // Messages may reach MCP clients, so they name no host paths.
    if !private(&dir) {
        return Err("The SiFlux runtime directory must be private to you (mode 0700).".into());
    }
    Ok(dir)
}

/// The socket of a running window, checked before connecting.
fn socket(runtime: Option<&std::ffi::OsStr>) -> Result<PathBuf> {
    let path = directory(runtime, false)?.join(SOCKET);
    let meta =
        fs::symlink_metadata(&path).map_err(|_| "SiFlux is not running or does not let external apps connect.")?;
    if !meta.file_type().is_socket() || meta.uid() != uid() {
        return Err("The SiFlux bridge socket is not owned by you.".into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sf-{:x}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn runtime_directory_must_be_private() {
        let missing = Path::new("/nonexistent/run/user");
        assert!(resolve(None, missing, false).unwrap_err().to_string().contains("XDG_RUNTIME_DIR"));
        assert!(directory(Some("relative".as_ref()), false).is_err());
        let dir = runtime();
        // Without the variable, the per-user runtime directory is used and checked the same way.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(resolve(None, &dir, true).unwrap_err().to_string().contains("0700"));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(resolve(None, &dir, true).unwrap(), dir.join("siflux"));
        fs::remove_dir(dir.join("siflux")).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(directory(Some(dir.as_os_str()), true).unwrap_err().to_string().contains("0700"));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let made = directory(Some(dir.as_os_str()), true).unwrap();
        assert_eq!(fs::metadata(&made).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(socket(Some(dir.as_os_str())).unwrap_err().to_string().contains("not running"));
        let empty = dir.join("empty");
        create_dir(&empty).unwrap();
        assert!(directory(Some(empty.as_os_str()), false).unwrap_err().to_string().contains("not running"));
        fs::write(made.join(SOCKET), "").unwrap();
        assert!(socket(Some(dir.as_os_str())).unwrap_err().to_string().contains("not owned"));
        fs::remove_dir_all(dir).unwrap();
    }
}
