//! Which files a program and everything it starts can use, with Landlock. Everything that is not on
//! the list is denied. Needs Linux 6.2, which added a limit for shortening files.
//! Newer ones can also keep it from the sockets of other programs.
use std::{
    ffi::CString,
    fs, io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::Command,
};

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
/// Remove and make folders, regular files, sockets, FIFOs and symbolic links.
const CHANGE_TREE: u64 = (1 << 4) | (1 << 5) | (1 << 7) | (1 << 8) | (1 << 9) | (1 << 10) | (1 << 12);
const MAKE_DEVICES: u64 = (1 << 6) | (1 << 11);
const REFER: u64 = 1 << 13;
const TRUNCATE: u64 = 1 << 14;
/// Connect to the socket of a program outside.
pub const CONNECT: u64 = 1 << 16;
/// Rights that apply to a file rather than a folder.
const FILE_RIGHTS: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | CONNECT;
const LIMITED: u64 = EXECUTE | READ | WRITE | MAKE_DEVICES;

pub const READ: u64 = READ_FILE | READ_DIR;
pub const RUN: u64 = READ | EXECUTE;
/// Read and change, but not run.
pub const WRITE: u64 = READ | WRITE_FILE | CHANGE_TREE | REFER | TRUNCATE;
/// Write to files that are there, without reading them.
pub const FILL: u64 = WRITE_FILE;

fn version() -> i64 {
    // SAFETY: LANDLOCK_CREATE_RULESET_VERSION takes no attribute.
    unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u64>(), 0usize, 1u32) }
}

/// Whether this Linux can limit programs.
pub fn supported() -> bool {
    version() >= 3
}

/// Whether the limit also covers sockets, which other programs answer.
pub fn covers_sockets() -> bool {
    version() >= 9
}

/// The files that a program can use.
#[derive(Default)]
pub struct Files(Vec<(CString, u64)>);

impl Files {
    /// Everything in a folder, or one file. Paths that do not exist are skipped and stay denied.
    pub fn allow(&mut self, path: &Path, access: u64) -> io::Result<()> {
        let Ok(meta) = fs::metadata(path) else { return Ok(()) };
        let allowed = if covers_sockets() { !0 } else { !CONNECT };
        let access = (if meta.is_dir() { access } else { access & FILE_RIGHTS }) & allowed;
        if access != 0 {
            self.0.push((CString::new(path.as_os_str().as_bytes())?, access));
        }
        Ok(())
    }

    /// Limits the program before it starts. It does not start if that fails.
    pub fn limit(self, cmd: &mut Command) {
        let handled = LIMITED | if covers_sockets() { CONNECT } else { 0 };
        // SAFETY: only system calls after fork. The list was built before it, and nothing is allocated.
        unsafe {
            cmd.pre_exec(move || {
                #[repr(C, packed)]
                struct Rule {
                    access: u64,
                    fd: i32,
                }
                let failed = || Err(io::Error::last_os_error());
                let rules = libc::syscall(libc::SYS_landlock_create_ruleset, &handled, 8usize, 0);
                if rules < 0 {
                    return failed();
                }
                for (path, access) in &self.0 {
                    let fd = libc::open(path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
                    let rule = Rule { access: *access, fd };
                    if fd < 0 || libc::syscall(libc::SYS_landlock_add_rule, rules, 1, &rule, 0) != 0 {
                        return failed();
                    }
                    libc::close(fd);
                }
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                    || libc::syscall(libc::SYS_landlock_restrict_self, rules, 0) != 0
                {
                    return failed();
                }
                libc::close(rules as i32);
                Ok(())
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::{UnixListener, UnixStream};

    const HELPER: [&str; 3] = ["--exact", "platform::limit::tests::socket_helper", "--nocapture"];

    #[test]
    fn socket_helper() {
        let Ok(list) = std::env::var("SIFLUX_LIMIT_SOCKETS") else { return };
        for path in list.split('\n').filter(|p| !p.is_empty()) {
            println!("{path}={}", UnixStream::connect(path).is_ok());
        }
    }

    #[test]
    fn connect_allows_only_listed_sockets() {
        if !supported() || !covers_sockets() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("siflux-limit-sock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let allowed_sock = dir.join("allowed.sock");
        let denied_sock = dir.join("denied.sock");
        let _a = UnixListener::bind(&allowed_sock).unwrap();
        let _d = UnixListener::bind(&denied_sock).unwrap();

        let me = std::env::current_exe().unwrap();
        let mut files = Files::default();
        for sys in ["/usr", "/lib", "/lib64", "/etc", "/proc"] {
            files.allow(Path::new(sys), RUN).unwrap();
        }
        files.allow(&me, RUN).unwrap();
        files.allow(&allowed_sock, CONNECT).unwrap();

        let mut cmd = Command::new(&me);
        cmd.args(HELPER)
            .env("SIFLUX_LIMIT_SOCKETS", format!("{}\n{}", allowed_sock.display(), denied_sock.display()));
        files.limit(&mut cmd);
        let out = cmd.output().unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(&format!("{}=true", allowed_sock.display())), "{text}");
        assert!(text.contains(&format!("{}=false", denied_sock.display())), "{text}");
    }
}
