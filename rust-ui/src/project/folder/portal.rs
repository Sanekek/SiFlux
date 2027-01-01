//! The Linux file chooser: XDG Desktop Portal over D-Bus (Gio/GLib), with zenity and kdialog fallbacks.
use super::{MultiRequest, Request};
use eframe::egui::Context;
use embedded_lab::platform;
use std::{
    env,
    ffi::OsString,
    io::Read,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

const UNAVAILABLE: &str =
    "File chooser unavailable. Install xdg-desktop-portal with python3-gi, zenity, or kdialog.";

#[derive(Clone, Copy)]
enum Mode {
    Folder,
    Zip,
    Images,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Zip => "zip",
            Self::Images => "images",
        }
    }
    fn limit(self) -> u64 {
        match self {
            Self::Images => 65_536,
            Self::Folder | Self::Zip => 4096,
        }
    }
}

enum Active {
    Portal(ChildStdin),
    Pid(u32),
}

struct CancelState {
    cancelled: AtomicBool,
    active: Mutex<Option<Active>>,
}

impl CancelState {
    fn new() -> Arc<Self> {
        Arc::new(Self { cancelled: AtomicBool::new(false), active: Mutex::new(None) })
    }
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    fn set(&self, active: Option<Active>) {
        if let Ok(mut guard) = self.active.lock() {
            *guard = active;
        }
    }
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut guard) = self.active.lock()
            && let Some(active) = guard.take()
        {
            match active {
                // Closing stdin triggers IO_HUP in portal.py, which closes the portal request.
                Active::Portal(stdin) => drop(stdin),
                Active::Pid(pid) => {
                    // SAFETY: pid belongs to our spawned chooser child and is not yet reaped.
                    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
                }
            }
        }
    }
}

pub struct Cancel(Arc<CancelState>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

enum Outcome {
    Selected(Vec<PathBuf>),
    Cancelled,
    Unavailable,
}

fn clean_path_env() -> String {
    let mut path = String::from("/usr/bin:/bin:/usr/local/bin");
    if Path::new("/run/current-system/sw/bin").is_dir() {
        path.push_str(":/run/current-system/sw/bin");
    }
    path
}

fn pass_desktop_env(cmd: &mut Command) {
    cmd.env_clear().current_dir("/").env("PATH", clean_path_env());
    for key in [
        "HOME",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "LANG",
        "LC_ALL",
        "GTK_THEME",
        "QT_QPA_PLATFORM",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
}

fn parse_nul_paths(bytes: &[u8]) -> Vec<PathBuf> {
    bytes
        .split(|&b| b == 0)
        .filter(|part| part.starts_with(b"/") && part.len() < 4096)
        .map(|part| PathBuf::from(OsString::from_vec(part.to_vec())))
        .collect()
}

fn parse_line_paths(bytes: &[u8]) -> Vec<PathBuf> {
    bytes
        .split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|part| part.starts_with(b"/") && part.len() < 4096)
        .map(|part| PathBuf::from(OsString::from_vec(part.to_vec())))
        .collect()
}

fn run_portal(title: &'static str, mode: Mode, cancel: &CancelState) -> Outcome {
    let Some(python) = platform::find_program("python3") else {
        return Outcome::Unavailable;
    };
    let mut cmd = Command::new(python);
    pass_desktop_env(&mut cmd);
    cmd.args(["-I", "-c", include_str!("portal.py"), title, mode.as_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return Outcome::Unavailable;
    };
    let stdin = child.stdin.take().expect("piped stdin");
    cancel.set(Some(Active::Portal(stdin)));
    if cancel.is_cancelled() {
        cancel.cancel();
    }
    let mut bytes = Vec::new();
    let limit = mode.limit();
    let read = child.stdout.take().expect("piped stdout").take(limit).read_to_end(&mut bytes);
    let status = child.wait().ok().and_then(|s| s.code());
    cancel.set(None);
    match status {
        Some(0) if read.is_ok() && (bytes.len() as u64) < limit => {
            let paths = match mode {
                Mode::Images => parse_nul_paths(&bytes),
                Mode::Folder | Mode::Zip => {
                    if bytes.starts_with(b"/") {
                        vec![PathBuf::from(OsString::from_vec(bytes))]
                    } else {
                        vec![]
                    }
                }
            };
            if paths.is_empty() { Outcome::Unavailable } else { Outcome::Selected(paths) }
        }
        Some(2) => Outcome::Cancelled,
        _ => Outcome::Unavailable,
    }
}

fn run_cli_chooser(mut child: Child, mode: Mode, cancel: &CancelState, cancel_codes: &[i32]) -> Outcome {
    cancel.set(Some(Active::Pid(child.id())));
    if cancel.is_cancelled() {
        cancel.cancel();
    }
    let mut bytes = Vec::new();
    let limit = mode.limit();
    let read = child.stdout.take().expect("piped stdout").take(limit).read_to_end(&mut bytes);
    let status = child.wait().ok().and_then(|s| s.code());
    cancel.set(None);
    match status {
        Some(0) if read.is_ok() && (bytes.len() as u64) < limit => {
            let paths = parse_line_paths(&bytes);
            if paths.is_empty() { Outcome::Cancelled } else { Outcome::Selected(paths) }
        }
        Some(code) if cancel_codes.contains(&code) => Outcome::Cancelled,
        _ => Outcome::Unavailable,
    }
}

fn run_zenity(title: &'static str, mode: Mode, cancel: &CancelState) -> Outcome {
    let Some(zenity) = platform::find_program("zenity") else {
        return Outcome::Unavailable;
    };
    let mut cmd = Command::new(zenity);
    pass_desktop_env(&mut cmd);
    cmd.args(["--file-selection", "--title", title]);
    match mode {
        Mode::Folder => {
            cmd.arg("--directory");
        }
        Mode::Zip => {
            cmd.arg("--file-filter=Zip archives | *.zip *.ZIP");
        }
        Mode::Images => {
            cmd.args([
                "--multiple",
                "--separator=\n",
                "--file-filter=Images | *.png *.PNG *.jpg *.JPG *.jpeg *.JPEG *.bmp *.BMP",
            ]);
        }
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    match cmd.spawn() {
        Ok(child) => run_cli_chooser(child, mode, cancel, &[1, 5]),
        Err(_) => Outcome::Unavailable,
    }
}

fn run_kdialog(title: &'static str, mode: Mode, cancel: &CancelState) -> Outcome {
    let Some(kdialog) = platform::find_program("kdialog") else {
        return Outcome::Unavailable;
    };
    let start = env::var_os("HOME").unwrap_or_else(|| OsString::from("/"));
    let mut cmd = Command::new(kdialog);
    pass_desktop_env(&mut cmd);
    cmd.args(["--title", title]);
    match mode {
        Mode::Folder => {
            cmd.arg("--getexistingdirectory").arg(&start);
        }
        Mode::Zip => {
            cmd.arg("--getopenfilename").arg(&start).arg("*.zip *.ZIP|Zip archives");
        }
        Mode::Images => {
            cmd.args(["--multiple", "--separate-output", "--getopenfilename"])
                .arg(&start)
                .arg("*.png *.jpg *.jpeg *.bmp|Images");
        }
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    match cmd.spawn() {
        Ok(child) => run_cli_chooser(child, mode, cancel, &[1]),
        Err(_) => Outcome::Unavailable,
    }
}

fn choose_paths(title: &'static str, mode: Mode, cancel: &CancelState) -> Outcome {
    for runner in [run_portal, run_zenity, run_kdialog] {
        if cancel.is_cancelled() {
            return Outcome::Cancelled;
        }
        match runner(title, mode, cancel) {
            Outcome::Unavailable => continue,
            outcome => return outcome,
        }
    }
    Outcome::Unavailable
}

pub fn open(ctx: Context, title: &'static str, zip: bool) -> std::io::Result<Request> {
    let mode = if zip { Mode::Zip } else { Mode::Folder };
    let cancel = CancelState::new();
    let state = Arc::clone(&cancel);
    let (send, result) = mpsc::channel();
    thread::Builder::new().name("siflux-chooser".into()).spawn(move || {
        let selection = match choose_paths(title, mode, &state) {
            Outcome::Selected(mut paths) => Ok(paths.drain(..).next()),
            Outcome::Cancelled => Ok(None),
            Outcome::Unavailable => Err(UNAVAILABLE),
        };
        if send.send(selection).is_ok() {
            ctx.request_repaint();
        }
    })?;
    Ok(Request { _cancel: Cancel(cancel), result })
}

pub fn open_images(ctx: Context, title: &'static str) -> std::io::Result<MultiRequest> {
    let cancel = CancelState::new();
    let state = Arc::clone(&cancel);
    let (send, result) = mpsc::channel();
    thread::Builder::new().name("siflux-chooser".into()).spawn(move || {
        let selection = match choose_paths(title, Mode::Images, &state) {
            Outcome::Selected(paths) => Ok(paths),
            Outcome::Cancelled => Ok(Vec::new()),
            Outcome::Unavailable => Err(UNAVAILABLE),
        };
        if send.send(selection).is_ok() {
            ctx.request_repaint();
        }
    })?;
    Ok(MultiRequest { _cancel: Cancel(cancel), result })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nul_and_line_delimited_paths() {
        assert_eq!(
            parse_nul_paths(b"/tmp/a.png\0relative\0/home/u/b.jpg"),
            vec![PathBuf::from("/tmp/a.png"), PathBuf::from("/home/u/b.jpg")]
        );
        assert_eq!(
            parse_line_paths(b"/tmp/a.png\n/home/u/b.jpg\r\n\nrelative\n"),
            vec![PathBuf::from("/tmp/a.png"), PathBuf::from("/home/u/b.jpg")]
        );
    }
}
