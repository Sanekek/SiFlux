//! macOS Seatbelt (`sandbox-exec`) confinement and Developer ID signature verification
//! for separately installed command-line assistants.
use super::Finished;
use crate::Result;
use embedded_lab::platform::create_dir;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
const CODESIGN: &str = "/usr/bin/codesign";
/// Apple Developer ID Application anchor + intermediate + leaf OIDs.
const DEVELOPER_ID_REQ: &str = "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] /* exists */ and certificate leaf[field.1.2.840.113635.100.6.1.13] /* exists */";

fn sandbox_available() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| Path::new(SANDBOX_EXEC).is_file())
}

/// A signed executable binary anchored to Apple's Developer ID Application CA
/// (rejecting unsigned, ad-hoc, and self-signed binaries).
pub fn trusted(binary: impl AsRef<Path>) -> bool {
    let path = binary.as_ref();
    if !path.is_absolute() {
        return false;
    }
    let Ok(resolved) = fs::canonicalize(path) else {
        return false;
    };
    let Ok(meta) = fs::symlink_metadata(&resolved) else {
        return false;
    };
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return false;
    }
    Command::new(CODESIGN)
        .args(["--verify", "--strict", "-R", DEVELOPER_ID_REQ])
        .arg(&resolved)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Paths a confined client may use. Everything else on the filesystem is denied.
pub struct Confinement {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub tmp: PathBuf,
}

impl Confinement {
    pub fn new(work: &Path) -> Result<Self> {
        let tmp = work.join("tmp");
        match fs::create_dir(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        Ok(Self { read: Vec::new(), write: vec![work.to_path_buf()], tmp })
    }

    pub fn home(mut self, write: &[&str]) -> Result<Self> {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?);
        self.write.extend(write.iter().map(|path| home.join(path)));
        Ok(self)
    }

    pub fn session_bus(self) -> Self {
        self
    }
}

fn escape_scheme_path(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Non-UTF-8 path in macOS sandbox"))?;
    if text.is_empty() || !text.starts_with('/') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "macOS sandbox path must be absolute"));
    }
    let trimmed = if text == "/" { "/" } else { text.trim_end_matches('/') };
    if trimmed.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid root path in macOS sandbox"));
    }
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_control() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Control character in macOS sandbox path"));
        }
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    Ok(out)
}

fn canonicalize_best_effort(path: &Path) -> Option<PathBuf> {
    if let Ok(canon) = fs::canonicalize(path) {
        return Some(canon);
    }
    let mut tail = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else { break };
        if let Ok(mut resolved) = fs::canonicalize(parent) {
            for part in tail.into_iter().rev() {
                resolved.push(part);
            }
            return Some(resolved);
        }
        cur = parent;
    }
    None
}

#[derive(Clone, Copy)]
enum PathFilter {
    Literal,
    Subpath,
    SiblingPrefix,
}

fn format_path_rule(action: &str, filter: PathFilter, escaped: &str) -> String {
    match filter {
        PathFilter::Literal => format!("(allow {action} (literal \"{escaped}\"))\n"),
        PathFilter::Subpath => format!("(allow {action} (subpath \"{escaped}\"))\n"),
        PathFilter::SiblingPrefix => format!("(allow {action} (prefix \"{escaped}.\"))\n"),
    }
}

fn push_rule(out: &mut String, action: &str, path: &Path, filter: PathFilter) -> io::Result<()> {
    let raw = escape_scheme_path(path)?;
    if raw == "/" && action.contains("file-write*") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Refusing writable root in macOS sandbox"));
    }
    out.push_str(&format_path_rule(action, filter, &raw));
    if let Some(canon) = canonicalize_best_effort(path) {
        let resolved = escape_scheme_path(&canon)?;
        if resolved != raw {
            if resolved == "/" && action.contains("file-write*") {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Refusing writable root in macOS sandbox",
                ));
            }
            out.push_str(&format_path_rule(action, filter, &resolved));
        }
    }
    Ok(())
}

fn build_profile(binary: &Path, files: &Confinement) -> io::Result<String> {
    let mut profile = String::from(
        "(version 1)\n\
         (deny default)\n\
         (allow process-fork)\n\
         (allow signal (target same-sandbox))\n\
         (allow process-info* (target same-sandbox))\n\
         (allow sysctl-read)\n\
         (allow network-outbound)\n\
         (allow mach-lookup\n\
           (global-name \"com.apple.system.logger\")\n\
           (global-name \"com.apple.system.notification_center\")\n\
           (global-name \"com.apple.SecurityServer\")\n\
           (global-name \"com.apple.securityd.xpc\")\n\
           (global-name \"com.apple.SystemConfiguration.configd\")\n\
           (global-name \"com.apple.trustd.agent\")\n\
           (global-name \"com.apple.mDNSResponder\")\n\
           (global-name \"com.apple.bsd.dirhelper\")\n\
           (global-name \"com.apple.oahd\")\n\
           (global-name \"com.apple.oahd-root-helper\"))\n\
         (allow ipc-posix-shm-read-data (ipc-posix-name \"apple.shm.notification_center\"))\n\
         (allow file-read-metadata)\n\
         (allow file-read-data (literal \"/\"))\n\
         (allow file-read* file-map-executable process-exec*\n\
           (subpath \"/System\")\n\
           (subpath \"/usr/lib\")\n\
           (subpath \"/usr/bin\")\n\
           (subpath \"/usr/share\")\n\
           (subpath \"/usr/libexec\")\n\
           (subpath \"/bin\")\n\
           (subpath \"/sbin\")\n\
           (subpath \"/Library/Apple\")\n\
           (subpath \"/private/var/db/dyld\")\n\
           (subpath \"/private/var/db/oah\"))\n\
         (allow file-read*\n\
           (subpath \"/Library/Keychains\")\n\
           (subpath \"/private/var/db/mds\")\n\
           (subpath \"/private/var/db/timezone\")\n\
           (subpath \"/private/etc/ssl\")\n\
           (literal \"/private/etc/resolv.conf\")\n\
           (literal \"/etc/resolv.conf\")\n\
           (literal \"/private/etc/hosts\")\n\
           (literal \"/etc/hosts\")\n\
           (literal \"/private/etc/localtime\")\n\
           (literal \"/etc/localtime\")\n\
           (literal \"/dev/null\")\n\
           (literal \"/dev/zero\")\n\
           (literal \"/dev/random\")\n\
           (literal \"/dev/urandom\")\n\
           (literal \"/dev/dtracehelper\")\n\
           (subpath \"/dev/fd\"))\n\
         (allow file-write*\n\
           (literal \"/dev/null\")\n\
           (literal \"/dev/zero\")\n\
           (literal \"/dev/dtracehelper\"))\n\
         (allow file-ioctl (literal \"/dev/dtracehelper\"))\n",
    );

    if let Some(home) = std::env::var_os("HOME") {
        let keychains = PathBuf::from(home).join("Library/Keychains");
        push_rule(&mut profile, "file-read*", &keychains, PathFilter::Subpath)?;
    }

    push_rule(&mut profile, "file-read* file-map-executable process-exec*", binary, PathFilter::Literal)?;
    if let Some(parent) = binary.parent() {
        let s = parent.to_string_lossy();
        if s.starts_with("/opt/homebrew/")
            || s.starts_with("/usr/local/Cellar/")
            || s.contains("/.local/share/claude")
        {
            push_rule(&mut profile, "file-read* file-map-executable process-exec*", parent, PathFilter::Subpath)?;
        }
    }
    for path in &files.read {
        let filter =
            if fs::metadata(path).is_ok_and(|m| !m.is_dir()) { PathFilter::Literal } else { PathFilter::Subpath };
        push_rule(&mut profile, "file-read* file-map-executable process-exec*", path, filter)?;
    }
    for path in &files.write {
        let is_file = match fs::metadata(path) {
            Ok(meta) => !meta.is_dir(),
            Err(_) => path.extension().is_some(),
        };
        if is_file {
            push_rule(&mut profile, "file-read* file-write* file-map-executable", path, PathFilter::Literal)?;
            push_rule(&mut profile, "file-read* file-write*", path, PathFilter::SiblingPrefix)?;
        } else {
            push_rule(&mut profile, "file-read* file-write* file-map-executable", path, PathFilter::Subpath)?;
        }
    }
    Ok(profile)
}

pub fn confined(binary: impl AsRef<Path>, cwd: &Path, files: &Confinement) -> Result<Command> {
    if !sandbox_available() {
        return Err("Assistant clients need macOS sandbox-exec.".into());
    }
    let resolved = fs::canonicalize(binary.as_ref())?;
    let profile = build_profile(&resolved, files)?;
    let mut cmd = Command::new(SANDBOX_EXEC);
    cmd.args(["-p", &profile])
        .arg(&resolved)
        .current_dir(cwd)
        .env_clear()
        .env("HOME", std::env::var_os("HOME").ok_or("Missing HOME")?)
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("TMPDIR", &files.tmp)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(cmd)
}

/// A fresh mode 0700 directory, removed when dropped.
pub struct Workspace(PathBuf);

impl Workspace {
    pub fn new() -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "siflux-chat-{}-{}-{n}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
            ));
            match create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err("Cannot create temporary workspace directory".into())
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

pub fn workspace<T>(action: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let work = Workspace::new()?;
    let result = action(work.path());
    fs::remove_dir_all(work.path())?;
    result
}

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
    let mut child =
        cmd.spawn().map_err(|e| format!("Cannot start {name}. Check the installation and macOS sandbox ({e})"))?;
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
        let pid = child.id() as libc::pid_t;
        let result = loop {
            if stop.load(Ordering::Relaxed) {
                break Err("Stopped".to_owned());
            }
            if Instant::now() >= deadline {
                break Err(format!("{name} timed out"));
            }
            if input.is_none() && out.is_finished() {
                break Ok(());
            }
            // SAFETY: waitid writes a siginfo_t without reaping so the process group stays owned.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                if libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                ) != 0
                {
                    if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                        break Err(format!("Cannot supervise {name}"));
                    }
                } else if info.si_pid != 0 {
                    break Ok(());
                }
            }
            thread::sleep(Duration::from_millis(20));
        };
        // SAFETY: `pid` leads its own process group and has not been reaped yet.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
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
    fn unsigned_and_missing_binaries_are_not_trusted() {
        for path in ["/nonexistent/codex", "relative/codex", "", "/usr/bin"] {
            assert!(!trusted(path), "{path}");
        }
        workspace(|work| {
            let fake = work.join("claude");
            fs::write(&fake, "#!/bin/sh\necho hi\n")?;
            fs::set_permissions(&fake, fs::Permissions::from_mode(0o755))?;
            assert!(!trusted(&fake));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn macos_profile_blocks_inbound_and_serial_ports() {
        workspace(|work| {
            let files = Confinement::new(work)?.home(&[".codex"])?;
            let profile = build_profile(Path::new("/opt/homebrew/bin/codex"), &files)?;
            assert!(profile.contains("(deny default)"));
            assert!(profile.contains("(allow network-outbound)"));
            assert!(!profile.contains("network-inbound"));
            assert!(!profile.contains("network-bind"));
            assert!(!profile.contains("(subpath \"/dev\")"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn macos_profile_allows_keychain_reads_and_atomic_file_writes() {
        workspace(|work| {
            let files = Confinement::new(work)?.home(&[".claude", ".claude.json"])?;
            let profile = build_profile(Path::new("/usr/bin/true"), &files)?;
            assert!(profile.contains("(subpath \"/Library/Keychains\")"));
            assert!(profile.contains("(subpath \"/private/var/db/mds\")"));
            assert!(profile.contains("Library/Keychains\")"));
            assert!(!profile.lines().any(|line| line.contains("file-write*") && line.contains("Keychains")));
            assert!(profile.lines().any(|line| {
                line.contains("file-write*") && line.contains("(literal \"") && line.contains(".claude.json\")")
            }));
            assert!(profile.lines().any(|line| {
                line.contains("file-write*") && line.contains("(prefix \"") && line.contains(".claude.json.\")")
            }));
            if sandbox_available() {
                let status = Command::new(SANDBOX_EXEC)
                    .args(["-p", &profile, "/usr/bin/true"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?;
                assert!(status.success(), "sandbox-exec rejected generated profile");
            }
            Ok(())
        })
        .unwrap();
    }
}
