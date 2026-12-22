//! Restricted launching of separately installed command-line agents. Each
//! client is a fixed, root-owned package binary. It runs in a private temporary
//! directory with a cleared environment, its own process group and a Linux
//! Landlock ruleset that allows executing only that binary and its ELF loader
//! and limits files to system paths, the private directory and the client's
//! own data.
use crate::Result;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileExt, MetadataExt, PermissionsExt},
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
pub fn trusted(binary: &str) -> bool {
    let path = Path::new(binary);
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

/// Finds `major.minor.patch` after an optional `v` in the first matching word.
pub fn version_at_least(output: &str, minimum: [u64; 3]) -> bool {
    output.split_whitespace().take(4).any(|word| {
        let core = word.strip_prefix('v').unwrap_or(word);
        let core = core.split_once(['-', '+']).map_or(core, |(core, _)| core);
        let parts = core.split('.').collect::<Vec<_>>();
        if parts.len() != 3 || !parts.iter().all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit())) {
            return false;
        }
        let numbers = parts.iter().map(|p| p.parse().unwrap_or(0)).collect::<Vec<u64>>();
        numbers.as_slice() >= minimum.as_slice()
    })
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
fn executables(binary: &str) -> Result<Vec<std::ffi::CString>> {
    let mut paths = vec![std::ffi::CString::new(binary)?];
    if let Some(loader) = interpreter(binary)? {
        let loader = fs::canonicalize(loader)?;
        if !loader.to_str().is_some_and(trusted) {
            return Err("The client's system loader is not a root-owned file.".into());
        }
        paths.push(std::ffi::CString::new(loader.into_os_string().into_vec())?);
    }
    Ok(paths)
}

// Landlock filesystem rights, ABI v1 to v3.
const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
/// Remove and make directories, regular files, sockets, FIFOs and symbolic links.
const CHANGE_TREE: u64 = (1 << 4) | (1 << 5) | (1 << 7) | (1 << 8) | (1 << 9) | (1 << 10) | (1 << 12);
const MAKE_DEVICES: u64 = (1 << 6) | (1 << 11);
const REFER: u64 = 1 << 13;
const TRUNCATE: u64 = 1 << 14;
const READ: u64 = READ_FILE | READ_DIR;
const WRITE: u64 = READ | WRITE_FILE | CHANGE_TREE | REFER | TRUNCATE;
/// Rights that apply to a file rather than a directory.
const FILE_RIGHTS: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE;
const CONFINED: u64 = EXECUTE | WRITE | MAKE_DEVICES;

/// Paths a confined client may use. Everything else on the filesystem is denied.
pub struct Confinement {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    /// Private temporary directory, passed as TMPDIR.
    pub tmp: PathBuf,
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
        Ok(Self { read, write: vec![work.into(), "/dev/null".into()], tmp })
    }

    /// The client's own directories or files under HOME, such as its sign-in and state.
    pub fn home(mut self, write: &[&str]) -> Result<Self> {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?);
        self.write.extend(write.iter().map(|path| home.join(path)));
        Ok(self)
    }
}

/// The kernel's Landlock ABI version, or an error without Landlock.
fn landlock_abi() -> io::Result<i64> {
    // SAFETY: LANDLOCK_CREATE_RULESET_VERSION takes no attribute.
    let abi = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u64>(), 0usize, 1u32) };
    if abi < 0 { Err(io::Error::last_os_error()) } else { Ok(abi) }
}

/// Rules for existing paths. Missing paths are skipped and stay denied.
fn rules(paths: &[PathBuf], access: u64, rules: &mut Vec<(std::ffi::CString, u64)>) -> Result<()> {
    for path in paths {
        let Ok(meta) = fs::metadata(path) else { continue };
        let access = if meta.is_dir() { access } else { access & FILE_RIGHTS };
        rules.push((std::ffi::CString::new(path.as_os_str().as_bytes())?, access));
    }
    Ok(())
}

/// The client process, running in `cwd` and limited to `files`. Callers add
/// arguments and fixed variables.
pub fn confined(binary: &'static str, cwd: &Path, files: &Confinement) -> Result<Command> {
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
    let parent = std::process::id() as i32;
    // ABI 3 adds truncation; without it a confined client could still truncate files.
    if landlock_abi().map_err(|e| format!("Linux Landlock is unavailable ({e})"))? < 3 {
        return Err("Assistant clients need Linux 6.2 or newer with Landlock.".into());
    }
    let mut allowed = Vec::new();
    for path in executables(binary)? {
        allowed.push((path, EXECUTE | READ_FILE));
    }
    rules(&files.read, READ, &mut allowed)?;
    rules(&files.write, WRITE, &mut allowed)?;
    let handled = CONFINED;
    // SAFETY: only system calls after fork; `allowed` was built before it.
    // Landlock ruleset_attr with the v1 field only and packed
    // path_beneath_attr. Fail closed before exec.
    unsafe {
        cmd.pre_exec(move || {
            #[repr(C, packed)]
            struct Rule {
                access: u64,
                fd: i32,
            }
            let rules = libc::syscall(libc::SYS_landlock_create_ruleset, &handled, 8usize, 0);
            if rules < 0 {
                return Err(io::Error::last_os_error());
            }
            for (path, access) in &allowed {
                let fd = libc::open(path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
                let rule = Rule { access: *access, fd };
                if fd < 0 || libc::syscall(libc::SYS_landlock_add_rule, rules, 1, &rule, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
                libc::close(fd);
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(libc::SYS_landlock_restrict_self, rules, 0) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
            {
                return Err(io::Error::last_os_error());
            }
            libc::close(rules as i32);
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

pub struct Finished {
    /// The client exited with status zero.
    pub success: bool,
    /// What `read` returned from standard output.
    pub output: io::Result<Vec<u8>>,
    /// The first 16 KiB of diagnostics. Never show them: they may hold private data.
    pub diagnostics: Vec<u8>,
    pub input: io::Result<()>,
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
        // SAFETY: process_group(0) created this group and its leader is unreaped.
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

/// Reads at most `limit` bytes; one more byte marks an overflow.
pub fn bounded(output: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    output.take(limit + 1).read_to_end(&mut buf)?;
    Ok(buf)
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
        if landlock_abi().is_ok_and(|abi| abi < 3) || landlock_abi().is_err() {
            eprintln!("skipped: Landlock ABI 3 is unavailable");
            return;
        }
        let read = |path: &Path| {
            workspace(|work| {
                fs::write(work.join("inside"), "listed")?;
                let files = Confinement {
                    read: vec!["/usr".into(), "/proc".into()],
                    write: vec![work.into()],
                    tmp: work.into(),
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
    fn versions_compare_numerically() {
        for (output, ok) in [
            ("2.1.353 (Claude Code)", true),
            ("2.1.400 (Claude Code)", true),
            ("2.1.99 (Claude Code)", false),
            ("opencode v2.6.4", true),
            ("v2.10.0", true),
            ("2.6", false),
            ("2.6.x", false),
            ("2.6.4-beta.1", true),
        ] {
            assert_eq!(
                version_at_least(output, [2, 1, 353]) || version_at_least(output, [2, 6, 4]),
                ok,
                "{output}"
            );
        }
        assert!(!version_at_least("2.6.3", [2, 6, 4]));
    }
}
