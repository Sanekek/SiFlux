//! Tools that SiFlux starts: compilers and simulators. A tool ends together with everything it
//! started when it is done, when SiFlux stops it, and when SiFlux itself dies.
#[cfg(unix)]
use std::process::{Child, Stdio};
use std::{
    io,
    path::Path,
    process::{Command, ExitStatus},
};

/// Which standard streams to pipe between SiFlux and the tool.
#[derive(Clone, Copy, Default)]
pub struct Pipes {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
}

pub struct Tool {
    #[cfg(unix)]
    child: Child,
    #[cfg(windows)]
    process: windows::Process,
    pub stdin: Option<io::PipeWriter>,
    pub stdout: Option<io::PipeReader>,
    pub stderr: Option<io::PipeReader>,
    #[cfg(windows)]
    job: windows::Job,
    #[cfg(windows)]
    _write_guard: Option<windows::WriteGuard>,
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
    /// `prepare` adds arguments and environment variables. Streams not requested in `pipes` are
    /// connected to null. It sees no settings of the user, and `home` is its home and temporary folder.
    pub fn start(
        program: &Path,
        home: &Path,
        reach: Reach,
        pipes: Pipes,
        prepare: impl FnOnce(&mut Command),
    ) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            let mut cmd = system::command(program);
            cmd.current_dir(home).env_clear();
            system::environment(&mut cmd, home)?;
            if let Reach::Only { read, write } = reach {
                system::limit(&mut cmd, home, read, write)?;
            }
            prepare(&mut cmd);
            system::start(cmd, pipes)
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = match reach {
                Reach::Only { read, write } if macos::limits_files() => {
                    let profile = macos::build_profile(program, home, read, write)?;
                    macos::confined_command(&profile, program)
                }
                _ => guard::command(program),
            };
            cmd.current_dir(home).env_clear();
            unix_environment(&mut cmd, home)?;
            prepare(&mut cmd);
            guard::start(cmd, pipes)
        }
        #[cfg(windows)]
        {
            let mut cmd = system::command(program);
            cmd.current_dir(home).env_clear();
            system::environment(&mut cmd, home)?;
            let _ = reach;
            prepare(&mut cmd);
            windows::start(cmd, pipes, None)
        }
    }

    pub fn id(&self) -> u32 {
        #[cfg(unix)]
        {
            self.child.id()
        }
        #[cfg(windows)]
        {
            self.process.id()
        }
    }

    /// The result, once the tool and everything it started have ended.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        #[cfg(unix)]
        {
            self.child.try_wait()
        }
        #[cfg(windows)]
        {
            let status = self.process.try_wait()?;
            if status.is_some() {
                self.job.end()?;
            }
            Ok(status)
        }
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        #[cfg(unix)]
        {
            self.child.wait()
        }
        #[cfg(windows)]
        {
            let status = self.process.wait()?;
            self.job.end()?;
            Ok(status)
        }
    }

    /// End the tool and everything it started.
    pub fn stop(&mut self) -> io::Result<()> {
        system::stop(self)?;
        self.wait().map(|_| ())
    }
}

#[cfg(unix)]
fn attach_pipes(
    cmd: &mut Command,
    pipes: Pipes,
) -> io::Result<(Option<io::PipeWriter>, Option<io::PipeReader>, Option<io::PipeReader>)> {
    let stdin = if pipes.stdin {
        let (r, w) = io::pipe()?;
        cmd.stdin(Stdio::from(r));
        Some(w)
    } else {
        cmd.stdin(Stdio::null());
        None
    };
    let stdout = if pipes.stdout {
        let (r, w) = io::pipe()?;
        cmd.stdout(Stdio::from(w));
        Some(r)
    } else {
        cmd.stdout(Stdio::null());
        None
    };
    let stderr = if pipes.stderr {
        let (r, w) = io::pipe()?;
        cmd.stderr(Stdio::from(w));
        Some(r)
    } else {
        cmd.stderr(Stdio::null());
        None
    };
    Ok((stdin, stdout, stderr))
}

#[cfg(unix)]
pub(super) fn unix_environment(cmd: &mut Command, home: &Path) -> io::Result<()> {
    let mut path = String::from("/usr/bin:/bin:/usr/local/bin");
    if Path::new("/run/current-system/sw/bin").is_dir() {
        path.push_str(":/run/current-system/sw/bin");
    }
    cmd.env("PATH", path).env("HOME", home).env("TMPDIR", home);
    Ok(())
}

#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos;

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
        let mut cmd = if let Some(unshare) = crate::platform::unshare_path() {
            let mut cmd = Command::new(unshare);
            cmd.args(["--user", "--map-root-user", "--net", "--pid", "--fork", "--kill-child=KILL"]).arg(program);
            cmd
        } else {
            Command::new(program)
        };
        cmd.stdin(Stdio::null());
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
        for distro in ["/nix/store", "/run/current-system/sw"] {
            let path = Path::new(distro);
            if path.exists() {
                files.allow(path, limit::RUN)?;
            }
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

    pub fn start(mut cmd: Command, pipes: Pipes) -> io::Result<Tool> {
        let (stdin, stdout, stderr) = attach_pipes(&mut cmd, pipes)?;
        Ok(Tool {
            child: cmd.spawn()?,
            stdin,
            stdout,
            stderr,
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
    pub use super::{
        guard::stop,
        macos::{limits_files, limits_sockets},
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

    pub fn start(mut cmd: Command, pipes: Pipes) -> io::Result<Tool> {
        let (stdin, stdout, stderr) = attach_pipes(&mut cmd, pipes)?;
        let (end, guard) = io::pipe()?;
        let end_fd = end.as_raw_fd();
        // SAFETY: `fork_tool` makes only async-signal-safe system calls and allocates nothing.
        unsafe { cmd.pre_exec(move || fork_tool(end_fd)) };
        Ok(Tool { child: cmd.spawn()?, stdin, stdout, stderr, guard: Some(guard) })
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

#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
use windows as system;

#[cfg(test)]
mod tests;
