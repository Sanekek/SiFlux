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
const CONNECT: u64 = 1 << 16;
/// Rights that apply to a file rather than a folder.
const FILE_RIGHTS: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE;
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
        let access = if meta.is_dir() { access } else { access & FILE_RIGHTS };
        self.0.push((CString::new(path.as_os_str().as_bytes())?, access));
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
