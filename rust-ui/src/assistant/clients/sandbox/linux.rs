//! Confinement with Landlock and process groups.
use super::Finished;
use crate::Result;
use embedded_lab::platform::{kill_group, limit};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileExt, FileTypeExt, MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

/// A package binary that only root can replace. Ancestors must also be
/// root-owned and not writable by group or others. Links are rejected.
pub fn trusted(binary: impl AsRef<Path>) -> bool {
    let path = binary.as_ref();
    let owned = |meta: &fs::Metadata| meta.uid() == 0 && meta.permissions().mode() & 0o022 == 0;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    meta.is_file()
        && owned(&meta)
        && meta.permissions().mode() & 0o111 != 0
        && path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
            .all(|dir| fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir() && owned(&meta)))
}

/// The program interpreter execve loads for a dynamically linked 64-bit
/// little-endian ELF binary, or nothing for a static one.
fn interpreter(binary: &str) -> io::Result<Option<PathBuf>> {
    let file = fs::File::open(binary)?;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Unsupported client executable format");
    let mut header = [0u8; 64];
    file.read_exact_at(&mut header, 0)?;
    if header[..4] != *b"\x7fELF" || header[4] != 2 || header[5] != 1 {
        return Err(invalid());
    }
    let word = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().expect("eight bytes"));
    let half = |bytes: &[u8]| u64::from(u16::from_le_bytes(bytes.try_into().expect("two bytes")));
    let (table, size, count) = (word(&header[32..40]), half(&header[54..56]), half(&header[56..58]));
    if size < 56 || count > 256 {
        return Err(invalid());
    }
    let mut entry = [0u8; 56];
    for index in 0..count {
        file.read_exact_at(&mut entry, table.checked_add(index * size).ok_or_else(invalid)?)?;
        // PT_INTERP holds a NUL-terminated path.
        if entry[..4] == 3u32.to_le_bytes() {
            let length = word(&entry[32..40]);
            if !(2..=4096).contains(&length) {
                return Err(invalid());
            }
            let mut path = vec![0; length as usize];
            file.read_exact_at(&mut path, word(&entry[8..16]))?;
            if path.pop() != Some(0) || path.contains(&0) {
                return Err(invalid());
            }
            return Ok(Some(PathBuf::from(std::ffi::OsString::from_vec(path))));
        }
    }
    Ok(None)
}

/// Paths execve needs: the binary and, if dynamically linked, its loader.
/// The loader is resolved through links and must be trusted too.
fn executables(binary: &str) -> Result<Vec<PathBuf>> {
    let mut paths = vec![PathBuf::from(binary)];
    if let Some(loader) = interpreter(binary)? {
        let loader = fs::canonicalize(loader)?;
        if !loader.to_str().is_some_and(trusted) {
            return Err("The client's system loader is not a root-owned file.".into());
        }
        paths.push(loader);
    }
    Ok(paths)
}

/// Paths a confined client may use. Everything else on the filesystem is denied.
pub struct Confinement {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    /// Unix sockets outside the sandbox the client may connect to.
    pub connect: Vec<PathBuf>,
    /// Private temporary directory, passed as TMPDIR.
    pub tmp: PathBuf,
    /// Session D-Bus socket to expose through DBUS_SESSION_BUS_ADDRESS.
    bus: Option<PathBuf>,
}

/// Resolves the user's session D-Bus Unix socket, if one exists.
fn session_bus_socket() -> Option<PathBuf> {
    let address = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    // SAFETY: geteuid has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    session_bus_from(address.as_deref(), runtime.as_deref(), uid)
}

/// Percent-decodes a D-Bus address value.
fn dbus_unescape(raw: &[u8]) -> Option<Vec<u8>> {
    let hex = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    };
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hi = hex(*raw.get(i + 1)?)?;
            let lo = hex(*raw.get(i + 2)?)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    Some(out)
}

/// Formats `unix:path=...` with D-Bus address percent-escaping.
fn dbus_unix_address(path: &Path) -> String {
    let mut out = String::from("unix:path=");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/' | b'.' | b'\\') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

fn session_bus_from(
    address: Option<&std::ffi::OsStr>,
    runtime: Option<&std::ffi::OsStr>,
    uid: u32,
) -> Option<PathBuf> {
    let valid = |path: PathBuf| -> Option<PathBuf> {
        if !path.is_absolute() {
            return None;
        }
        let target = fs::canonicalize(&path).ok()?;
        fs::metadata(&target).ok()?.file_type().is_socket().then_some(target)
    };
    if let Some(address) = address {
        for part in address.as_bytes().split(|&b| b == b';') {
            let Some(rest) = part.strip_prefix(b"unix:") else { continue };
            for field in rest.split(|&b| b == b',') {
                if let Some(socket) = field
                    .strip_prefix(b"path=")
                    .and_then(dbus_unescape)
                    .and_then(|bytes| valid(PathBuf::from(std::ffi::OsString::from_vec(bytes))))
                {
                    return Some(socket);
                }
            }
        }
    }
    if let Some(socket) = runtime.and_then(|dir| valid(PathBuf::from(dir).join("bus"))) {
        return Some(socket);
    }
    valid(PathBuf::from(format!("/run/user/{uid}/bus")))
}

impl Confinement {
    /// Read-only system files, `work` and a private temporary directory inside it.
    /// Within /proc, Landlock still hides other processes' environment, memory and
    /// open files, because it denies ptrace access outside the client's own domain.
    pub fn new(work: &Path) -> Result<Self> {
        let tmp = work.join("tmp");
        match fs::create_dir(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        let mut read: Vec<PathBuf> =
            ["/usr", "/etc", "/proc", "/dev/urandom", "/dev/random"].map(PathBuf::from).into();
        // Landlock checks a link's target. systemd-resolved links resolv.conf into /run, and
        // clients with their own resolver, such as the static Codex, need that one file.
        read.extend(fs::canonicalize("/etc/resolv.conf"));
        Ok(Self { read, write: vec![work.into(), "/dev/null".into()], connect: Vec::new(), tmp, bus: None })
    }

    /// The client's own directories or files under HOME, such as its sign-in and state.
    pub fn home(mut self, write: &[&str]) -> Result<Self> {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?);
        self.write.extend(write.iter().map(|path| home.join(path)));
        Ok(self)
    }

    /// Allows connecting to the user's session D-Bus socket, e.g. for keyring-backed sign-in.
    pub fn session_bus(mut self) -> Self {
        if let Some(socket) = session_bus_socket() {
            self.connect.push(socket.clone());
            self.bus = Some(socket);
        }
        self
    }
}

/// The client process, running in `cwd` and limited to `files`. Callers add
/// arguments and fixed variables.
pub fn confined(binary: impl AsRef<Path>, cwd: &Path, files: &Confinement) -> Result<Command> {
    let binary = binary.as_ref().to_str().ok_or("Non-UTF-8 client binary path")?;
    let mut cmd = Command::new(binary);
    cmd.current_dir(cwd)
        .env_clear()
        .env("HOME", std::env::var_os("HOME").ok_or("Missing HOME")?)
        .env("PATH", "/usr/bin")
        .env("LANG", "C.UTF-8")
        .env("TMPDIR", &files.tmp)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(bus) = &files.bus {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", dbus_unix_address(bus));
    }
    let parent = std::process::id() as i32;
    if !limit::supported() {
        return Err("Assistant clients need Linux 6.2 or newer with Landlock.".into());
    }
    let mut allowed = limit::Files::default();
    for path in executables(binary)? {
        allowed.allow(&path, limit::RUN)?;
    }
    for path in &files.read {
        allowed.allow(path, limit::READ)?;
    }
    for path in &files.write {
        allowed.allow(path, limit::WRITE)?;
    }
    for path in &files.connect {
        allowed.allow(path, limit::CONNECT)?;
    }
    allowed.limit(&mut cmd);
    // SAFETY: only system calls after fork.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
    Ok(cmd)
}

/// A fresh mode 0700 directory, removed when dropped.
pub struct Workspace(PathBuf);

impl Workspace {
    pub fn new() -> Result<Self> {
        let mut name = *b"/tmp/siflux-chat-XXXXXX\0";
        // SAFETY: writable NUL-terminated template, mkdtemp creates mode 0700.
        if unsafe { libc::mkdtemp(name.as_mut_ptr().cast()) }.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self(std::ffi::OsStr::from_bytes(&name[..name.len() - 1]).into()))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs `action` in a fresh private directory and removes it afterwards.
pub fn workspace<T>(action: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let work = Workspace::new()?;
    let result = action(work.path());
    fs::remove_dir_all(work.path())?;
    result
}

/// Spawns `cmd`, writes `input`, drains both streams concurrently and stops
/// the whole process group on exit, timeout or `stop`. Without `input`,
/// `read` receives standard input for an interactive exchange, and the group
/// is stopped as soon as `read` returns.
pub fn supervise<R>(
    cmd: &mut Command,
    name: &str,
    input: Option<&str>,
    stop: &AtomicBool,
    timeout: Duration,
    read: R,
) -> Result<Finished>
where
    R: FnOnce(ChildStdout, Option<ChildStdin>) -> io::Result<Vec<u8>> + Send,
{
    if stop.load(Ordering::Relaxed) {
        return Err("Stopped".into());
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Cannot start {name}. Check the installation and Linux Landlock ({e})"))?;
    // All three streams are explicitly piped by sandboxed().
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("piped output");
    let mut stderr = child.stderr.take().expect("piped diagnostics");
    let deadline = Instant::now() + timeout;
    thread::scope(|s| {
        let write = input.map(|text| {
            let mut pipe = stdin.take().expect("piped input");
            s.spawn(move || pipe.write_all(text.as_bytes()))
        });
        let out = s.spawn(move || read(stdout, stdin));
        let err = s.spawn(move || -> io::Result<Vec<u8>> {
            let mut prefix = Vec::new();
            stderr.by_ref().take(16384).read_to_end(&mut prefix)?;
            io::copy(&mut stderr, &mut io::sink())?;
            Ok(prefix)
        });
        let pid = child.id() as i32;
        let result = loop {
            if stop.load(Ordering::Relaxed) {
                break Err("Stopped".to_owned());
            }
            if Instant::now() >= deadline {
                break Err(format!("{name} timed out"));
            }
            // Servers stay alive after a response. Stop the group as soon as
            // the bounded exchange finishes, even on protocol error.
            if input.is_none() && out.is_finished() {
                break Ok(());
            }
            // SAFETY: waitid writes a siginfo_t. Keep the leader unreaped
            // until its process group is stopped, including on normal exit.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                if libc::waitid(libc::P_PID, pid as u32, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT)
                    != 0
                {
                    if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                        break Err(format!("Cannot supervise {name}"));
                    }
                } else if info.si_pid() != 0 {
                    break Ok(());
                }
            }
            thread::sleep(Duration::from_millis(20));
        };
        kill_group(&child, libc::SIGKILL);
        let status = child.wait()?;
        result?;
        let diagnostics = err.join().map_err(|_| format!("{name} diagnostics failed"))??;
        let output = out.join().map_err(|_| format!("{name} output failed"))?;
        let input = match write {
            Some(write) => write.join().map_err(|_| format!("{name} input failed"))?,
            None => Ok(()),
        };
        Ok(Finished { success: status.success(), output, diagnostics, input })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_root_owned_package_binaries_are_trusted() {
        assert!(trusted("/usr/bin/env"));
        for path in ["/usr/bin", "/nonexistent/client", "/tmp", "relative/client", ""] {
            assert!(!trusted(path), "{path}");
        }
        let dir = std::env::temp_dir().join(format!("siflux-trust-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("client");
        fs::write(&file, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        // Owned by the test user, not root.
        assert!(!trusted(file.to_str().unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clients_get_only_system_files_and_their_own_state() {
        workspace(|work| {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap());
            let files = Confinement::new(work)?.home(&[".codex"])?;
            assert_eq!(files.tmp, work.join("tmp"));
            assert!(files.tmp.is_dir());
            for path in files.read.iter().chain(&files.write) {
                assert!(!path.starts_with(&home) || *path == home.join(".codex"), "{path:?}");
                for broad in ["/", "/home", "/run", "/tmp", "/var", "/dev", "/sys"] {
                    assert_ne!(path, Path::new(broad));
                }
            }
            assert!(
                files
                    .write
                    .iter()
                    .all(|p| p.starts_with(work) || p == &home.join(".codex") || p == Path::new("/dev/null"))
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn confined_clients_reach_only_listed_paths() {
        if !limit::supported() {
            eprintln!("skipped: Landlock ABI 3 is unavailable");
            return;
        }
        let read = |path: &Path| {
            workspace(|work| {
                fs::write(work.join("inside"), "listed")?;
                let files = Confinement {
                    read: vec!["/usr".into(), "/proc".into()],
                    write: vec![work.into()],
                    connect: Vec::new(),
                    tmp: work.into(),
                    bus: None,
                };
                let target = if path.is_relative() { work.join(path) } else { path.into() };
                let out = confined("/usr/bin/cat", work, &files)?.arg(target).output()?;
                Ok(out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
            })
            .unwrap()
        };
        assert_eq!(read(Path::new("inside")).as_deref(), Some("listed"));
        // A file outside every listed path.
        workspace(|other| {
            fs::write(other.join("private"), "secret")?;
            assert_eq!(read(&other.join("private")), None);
            Ok(())
        })
        .unwrap();
        assert_eq!(read(Path::new("/etc/hostname")), None);
        // Landlock denies ptrace-level access to processes outside the client's own domain,
        // so a readable /proc still hides this process's environment and memory map.
        let me = std::process::id();
        for private in ["environ", "maps", "mem"] {
            assert_eq!(read(Path::new(&format!("/proc/{me}/{private}"))), None, "{private}");
        }
        assert!(read(Path::new("/proc/self/maps")).is_some());
    }

    #[test]
    fn loaders_of_dynamic_binaries_are_found() {
        // The test harness itself is a dynamically linked ELF binary.
        let me = std::env::current_exe().unwrap();
        let loader = interpreter(me.to_str().unwrap()).unwrap().unwrap();
        assert!(loader.is_absolute());
        assert_eq!(executables(me.to_str().unwrap()).unwrap().len(), 2);
        assert!(interpreter("/etc/hostname").is_err() || interpreter("/etc/passwd").is_err());
    }

    #[test]
    fn session_bus_accepts_only_real_unix_sockets() {
        workspace(|work| {
            let sock = work.join("bus");
            let _listener = std::os::unix::net::UnixListener::bind(&sock)?;
            let regular = work.join("file");
            fs::write(&regular, "not a socket")?;

            let addr = format!("unix:path={},guid=123", sock.display());
            assert_eq!(session_bus_from(Some(addr.as_ref()), None, u32::MAX), Some(sock.clone()));

            // Non-sockets and relative paths are skipped in favour of a later valid socket.
            let mixed =
                format!("unix:path={};unix:path=relative/bus;unix:path={}", regular.display(), sock.display());
            assert_eq!(session_bus_from(Some(mixed.as_ref()), None, u32::MAX), Some(sock.clone()));

            // Falls back to XDG_RUNTIME_DIR/bus when DBUS_SESSION_BUS_ADDRESS has no valid socket.
            let bad = format!("unix:path={}", regular.display());
            assert_eq!(session_bus_from(Some(bad.as_ref()), Some(work.as_os_str()), u32::MAX), Some(sock));

            // Directories and non-sockets alone yield nothing.
            let dir_addr = format!("unix:path={}", work.display());
            assert_eq!(session_bus_from(Some(dir_addr.as_ref()), None, u32::MAX), None);

            // Escaped paths with spaces round-trip cleanly.
            let spaced = work.join("my bus");
            let _spaced_listener = std::os::unix::net::UnixListener::bind(&spaced)?;
            let encoded = dbus_unix_address(&spaced);
            assert!(encoded.contains("my%20bus"), "{encoded}");
            assert_eq!(session_bus_from(Some(encoded.as_ref()), None, u32::MAX), Some(spaced));
            Ok(())
        })
        .unwrap();
    }
}
