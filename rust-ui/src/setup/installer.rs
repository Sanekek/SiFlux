//! Explicit, operator-only setup. Never resolve helpers relative to a sketch,
//! the launch directory or a checkout that may have changed since the build.
use super::*;
use std::{
    io::{ErrorKind, Read},
    os::unix::{net::UnixStream, process::CommandExt},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const BOOT: &str = r#"
import json, pathlib, runpy, sys, tempfile
with tempfile.TemporaryDirectory(prefix="siflux-setup-", dir="/tmp") as folder:
    for name, data in json.loads(sys.argv.pop(1)).items():
        (pathlib.Path(folder) / name).write_bytes(data.encode())
    runpy.run_path(folder + "/provision.py", run_name="__main__")
"#;

fn command(root: &Path, action: Action, offline: Option<&Path>) -> Command {
    macro_rules! bundle {
        ($($name:literal),+) => {
            serde_json::json!({ $($name: include_str!(concat!("../../../tools/", $name))),+ })
        }
    }
    let files = bundle!(
        "provision.py",
        "uno_setup.py",
        "archives.json",
        "observe.c",
        "observe_clock.c",
        "button.c",
        "interactive.c",
        "disabled.c",
        "guard.c"
    );
    let mut cmd = Command::new("/usr/bin/python3");
    cmd.env_clear()
        .current_dir("/")
        .env("PATH", "/usr/bin:/bin")
        .env("M1A_HOME", root)
        .args(["-I", "-S", "-c", BOOT])
        .arg(files.to_string())
        .arg(match action {
            Action::Install => "--desktop-install",
            Action::Update => "--desktop-update",
            Action::Observer => "--desktop-observer",
        })
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0);
    for name in ["HOME", "SIMAVR_ARCHIVE", "ARDUINO_ARCHIVES", "ARDUINO_CLI"] {
        if let Some(path) = env::var_os(name).filter(|p| Path::new(p).is_absolute()) {
            cmd.env(name, path);
        }
    }
    if let Some(folder) = offline {
        cmd.env("SIFLUX_OFFLINE_DIR", folder);
    }
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: Linux prctl and getppid only, before exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
    cmd
}

pub(super) struct Job {
    child: Child,
    stream: UnixStream,
    tail: Vec<u8>,
    deadline: Instant,
    stopped: bool,
    cancelling: bool,
}

impl Job {
    pub(super) fn start(root: &Path, action: Action, offline: Option<&Path>) -> Result<Self> {
        let (stream, writer) = UnixStream::pair()?;
        stream.set_nonblocking(true)?;
        let child = command(root, action, offline).stderr(std::os::fd::OwnedFd::from(writer)).spawn()?;
        Ok(Self {
            child,
            stream,
            tail: vec![],
            deadline: Instant::now() + Duration::from_secs(605),
            stopped: false,
            cancelling: false,
        })
    }

    pub(super) fn cancel(&mut self) {
        if !self.cancelling && !self.stopped {
            self.cancelling = true;
            self.deadline = Instant::now() + Duration::from_secs(2);
            // SAFETY: the group belongs to our unreaped child. Let Python
            // unwind private staging before Drop enforces the deadline.
            unsafe {
                libc::kill(-(self.child.id() as libc::pid_t), libc::SIGTERM);
            }
        }
    }

    pub(super) fn message(&self) -> String {
        String::from_utf8_lossy(&self.tail)
            .lines()
            .next_back()
            .unwrap_or("Starting setup…")
            .chars()
            .take(500)
            .collect()
    }

    pub(super) fn poll(&mut self) -> Result<bool> {
        let status = self.child.try_wait()?;
        self.stopped = status.is_some();
        let mut buf = [0; 8192];
        for _ in 0..8 {
            match self.stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    self.tail.extend_from_slice(&buf[..n]);
                    self.tail.drain(..self.tail.len().saturating_sub(8192));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e.into()),
            }
        }
        match status {
            Some(s) if s.success() => Ok(true),
            _ if self.cancelling && (status.is_some() || Instant::now() >= self.deadline) => {
                Err("Setup cancelled.".into())
            }
            Some(s) => Err(format!("Setup failed ({s}). {}", self.message()).into()),
            None if Instant::now() >= self.deadline => Err("Setup timed out.".into()),
            None => Ok(false),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.stopped {
            // SAFETY: the process group belongs to our unreaped child.
            unsafe {
                libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL);
            }
            let _ = self.child.wait();
        }
    }
}

#[test]
fn only_explicit_local_setup_passes_an_offline_directory() {
    let folder = Path::new("/media/USB µ");
    for source in [None, Some(folder)] {
        let cmd = command(Path::new("/private/Uno"), Action::Install, source);
        let local = cmd.get_envs().find(|(key, _)| *key == "SIFLUX_OFFLINE_DIR").and_then(|(_, value)| value);
        assert_eq!(local, source.map(Path::as_os_str));
    }
}

#[test]
#[ignore = "explicit Linux setup only, pinned archives, isolated network"]
fn provision_selected_folder() -> Result<()> {
    let root = PathBuf::from(env::var_os("M1A_HOME").ok_or("Specify a private M1A_HOME")?);
    let status = Status::inspect(Ok(root.clone()));
    let action = match env::var("SIFLUX_SETUP_TEST").as_deref() {
        Ok("install") => Action::Install,
        Ok("update") => Action::Update,
        _ => return Err("Choose install or update explicitly".into()),
    };
    assert!(status.action == Some(action), "{}", status.detail);
    let mut job = Job::start(&root, action, None)?;
    while !job.poll()? {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(inspect(&root)?, Simulator::Current);
    Ok(())
}
