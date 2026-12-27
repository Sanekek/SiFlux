//! Tools that SiFlux starts: compilers and simulators. A tool ends together with everything it
//! started when it is done, when SiFlux stops it, and when SiFlux itself dies.
use std::{
    io,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
};

pub struct Tool {
    pub child: Child,
    #[cfg(windows)]
    job: windows::Job,
    /// The tool ends when this closes.
    #[cfg(any(target_os = "macos", all(test, unix)))]
    guard: Option<io::PipeWriter>,
}

/// The files that a tool can use, besides its home and those of the system.
#[derive(Clone, Copy)]
pub enum Reach<'a> {
    Everything,
    /// Where [`limits_files`] says so, it can read and run these, and change those in `write`.
    Only {
        read: &'a [&'a Path],
        write: &'a [&'a Path],
    },
}

/// Whether [`Reach::Only`] counts on this computer.
pub fn limits_files() -> bool {
    system::limits_files()
}

/// Whether a tool with that limit also cannot ask other programs of the user, such as the session bus.
pub fn limits_sockets() -> bool {
    system::limits_sockets()
}

impl Tool {
    /// `prepare` adds arguments and pipes. Without a pipe the tool reads nothing. It sees no settings of the user, and `home` is
    /// its home and temporary folder.
    pub fn start(
        program: &Path,
        home: &Path,
        reach: Reach,
        prepare: impl FnOnce(&mut Command),
    ) -> io::Result<Self> {
        let mut cmd = system::command(program);
        cmd.current_dir(home).env_clear();
        system::environment(&mut cmd, home)?;
        if let Reach::Only { read, write } = reach {
            system::limit(&mut cmd, home, read, write)?;
        }
        prepare(&mut cmd);
        system::start(cmd)
    }

    /// The result, once the tool and everything it started have ended.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        #[cfg(windows)]
        if status.is_some() {
            self.job.end()?;
        }
        Ok(status)
    }

    /// End the tool and everything it started.
    pub fn stop(&mut self) -> io::Result<()> {
        system::stop(self)?;
        self.child.wait().map(|_| ())
    }
}

#[cfg(unix)]
pub(super) fn unix_environment(cmd: &mut Command, home: &Path) -> io::Result<()> {
    cmd.env("PATH", "/usr/bin:/bin").env("HOME", home).env("TMPDIR", home);
    Ok(())
}

/// Systems without a limit for files.
#[cfg(not(target_os = "linux"))]
mod unlimited {
    use super::*;

    pub fn limits_files() -> bool {
        false
    }

    pub fn limits_sockets() -> bool {
        false
    }

    /// The window that asks for trust says that nothing limits a build here.
    pub fn limit(_cmd: &mut Command, _home: &Path, _read: &[&Path], _write: &[&Path]) -> io::Result<()> {
        Ok(())
    }
}

/// Tools run in their own process namespace, which ends with them, and without a network.
#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use crate::platform::{
        kill_group,
        limit::{self, Files},
        own_group,
    };

    pub use limit::{covers_sockets as limits_sockets, supported as limits_files};

    pub(super) use super::unix_environment as environment;

    pub fn command(program: &Path) -> Command {
        let mut cmd = Command::new("/usr/bin/unshare");
        cmd.args(["--user", "--map-root-user", "--net", "--pid", "--fork", "--kill-child=KILL"])
            .arg(program)
            .stdin(Stdio::null());
        own_group(&mut cmd);
        cmd
    }

    /// Older systems start the tool without a limit, and the window that asks for trust says so.
    pub fn limit(cmd: &mut Command, home: &Path, read: &[&Path], write: &[&Path]) -> io::Result<()> {
        if !limits_files() {
            return Ok(());
        }
        let mut files = Files::default();
        for system in ["/usr", "/bin", "/lib", "/lib64"] {
            files.allow(Path::new(system), limit::RUN)?;
        }
        for system in ["/etc/ld.so.cache", "/dev/urandom", "/dev/random", "/dev/zero"] {
            files.allow(Path::new(system), limit::READ)?;
        }
        // Python on Debian has its start file there.
        for entry in std::fs::read_dir("/etc")?.flatten() {
            if entry.file_name().to_string_lossy().starts_with("python3") {
                files.allow(&entry.path(), limit::READ)?;
            }
        }
        files.allow(Path::new("/dev/null"), limit::WRITE)?;
        // `unshare` sets up its namespace there. Reading would show other programs and their arguments.
        files.allow(Path::new("/proc"), limit::FILL)?;
        for path in read {
            files.allow(path, limit::RUN)?;
        }
        for path in write.iter().chain([&home]) {
            files.allow(path, limit::RUN | limit::WRITE)?;
        }
        files.limit(cmd);
        Ok(())
    }

    pub fn start(mut cmd: Command) -> io::Result<Tool> {
        Ok(Tool {
            child: cmd.spawn()?,
            #[cfg(test)]
            guard: None,
        })
    }

    pub fn stop(tool: &mut Tool) -> io::Result<()> {
        kill_group(&tool.child, libc::SIGKILL);
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod system {
    pub(super) use super::unix_environment as environment;
    pub use super::{
        guard::{command, start, stop},
        unlimited::{limit, limits_files, limits_sockets},
    };
}

/// macOS cannot tie a process group to another process. So SiFlux starts a guard, a copy of itself
/// that runs nothing but the loop below. The guard starts the tool and ends it once SiFlux closes
/// a pipe, which also happens when SiFlux dies. Tests run it on Linux as well.
#[cfg(any(target_os = "macos", all(test, unix)))]
mod guard {
    use super::*;
    use std::os::{
        fd::{AsRawFd, RawFd},
        unix::process::CommandExt,
    };

    pub fn command(program: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.stdin(Stdio::null()).process_group(0);
        cmd
    }

    pub fn start(mut cmd: Command) -> io::Result<Tool> {
        let (end, guard) = io::pipe()?;
        let end_fd = end.as_raw_fd();
        // SAFETY: `fork_tool` makes only async-signal-safe system calls and allocates nothing.
        unsafe { cmd.pre_exec(move || fork_tool(end_fd)) };
        Ok(Tool { child: cmd.spawn()?, guard: Some(guard) })
    }

    pub fn stop(tool: &mut Tool) -> io::Result<()> {
        drop(tool.guard.take());
        Ok(())
    }

    /// Returns only in the tool, which then starts its program.
    ///
    /// # Safety
    /// Call it between fork and exec, with the reading end of the pipe from SiFlux.
    unsafe fn fork_tool(end: RawFd) -> io::Result<()> {
        // SAFETY: plain system calls on descriptors and processes that this process owns.
        unsafe {
            let tool = libc::fork();
            if tool < 0 {
                return Err(io::Error::last_os_error());
            }
            if tool == 0 {
                return if libc::setpgid(0, 0) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) };
            }
            // The tool sets its group too. Whoever is first does it in time.
            libc::setpgid(tool, tool);
            // SiFlux waits for the end of these pipes, which only the tool may hold.
            for fd in (0..libc::getdtablesize().min(65536)).filter(|fd| *fd != end) {
                libc::close(fd);
            }
            let mut pipe = libc::pollfd { fd: end, events: libc::POLLIN, revents: 0 };
            loop {
                let mut ended: libc::siginfo_t = std::mem::zeroed();
                let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
                let result = libc::waitid(libc::P_PID, tool as libc::id_t, &mut ended, options);
                if result != 0 || ended.si_pid() != 0 || libc::poll(&mut pipe, 1, 10) > 0 {
                    break;
                }
            }
            // The tool is not reaped yet, so its number cannot belong to someone else.
            libc::kill(-tool, libc::SIGKILL);
            libc::kill(tool, libc::SIGKILL);
            let mut status = 0;
            let reaped = libc::waitpid(tool, &mut status, 0) == tool;
            libc::_exit(i32::from(!(reaped && libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0)))
        }
    }
}

/// A job holds the tool and everything it starts. Windows ends all of it when the last handle to
/// the job closes, so also when SiFlux dies.
#[cfg(windows)]
use windows as system;
#[cfg(windows)]
mod windows {
    pub use super::unlimited::{limit, limits_files, limits_sockets};
    use super::*;
    use std::os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    };
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
            },
            JobObjects::*,
            Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };

    pub struct Job(OwnedHandle);

    fn owned(handle: *mut core::ffi::c_void) -> io::Result<OwnedHandle> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a valid new handle that nothing else closes.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn check(result: i32) -> io::Result<()> {
        if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    impl Job {
        fn new() -> io::Result<Self> {
            // SAFETY: no name and default access rules. The handle is not inherited.
            let job = owned(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) })?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: the structure matches the information class and its exact size.
            check(unsafe {
                SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                )
            })?;
            Ok(Self(job))
        }

        pub fn end(&self) -> io::Result<()> {
            // SAFETY: the job is open.
            check(unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) })
        }
    }

    pub fn command(program: &Path) -> Command {
        let mut cmd = Command::new(program);
        // The tool waits until it is in the job, so nothing it starts can be outside.
        cmd.stdin(Stdio::null()).creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        cmd
    }

    pub fn environment(cmd: &mut Command, home: &Path) -> io::Result<()> {
        let system = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot is not set"))?;
        cmd.env("PATH", Path::new(&system).join("System32")).env("SystemRoot", system);
        for name in ["TEMP", "TMP", "HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA"] {
            cmd.env(name, home);
        }
        Ok(())
    }

    pub fn start(mut cmd: Command) -> io::Result<Tool> {
        let job = Job::new()?;
        let mut child = cmd.spawn()?;
        // SAFETY: both handles are open.
        let joined = check(unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) });
        if let Err(e) = joined.and_then(|()| resume(child.id())) {
            child.kill()?;
            child.wait()?;
            return Err(e);
        }
        Ok(Tool { child, job })
    }

    /// Lets the first thread of a new process run. Rust does not keep its handle.
    fn resume(process: u32) -> io::Result<()> {
        // SAFETY: takes no pointers.
        let threads = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        // SAFETY: the snapshot is open, and the entry states its size.
        let mut found = unsafe { Thread32First(threads.as_raw_handle(), &mut entry) };
        while found != 0 {
            if entry.th32OwnerProcessID == process {
                // SAFETY: takes no pointers.
                let thread = owned(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) })?;
                // SAFETY: the thread is open.
                if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            // SAFETY: as above.
            found = unsafe { Thread32Next(threads.as_raw_handle(), &mut entry) };
        }
        Err(io::ErrorKind::NotFound.into())
    }

    pub fn stop(tool: &mut Tool) -> io::Result<()> {
        tool.job.end()
    }
}

#[cfg(test)]
mod tests;
