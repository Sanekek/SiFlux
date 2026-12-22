//! Linux desktop folder and file chooser. Only the embedded helper runs, never a project command.
use eframe::egui::Context;
use std::{
    env,
    ffi::OsString,
    io::Read,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::{ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

pub type Selection = Result<Option<PathBuf>, &'static str>;
const UNAVAILABLE: &str = "File chooser unavailable. Check the desktop portal, PyGObject and libportal 0.10+.";

pub struct Request {
    // Closing the pipe also cancels the portal request if SiFlux exits.
    _cancel: ChildStdin,
    pub result: Receiver<Selection>,
}

/// Choose a folder.
pub fn choose(ctx: Context, title: &'static str) -> std::io::Result<Request> {
    open(ctx, title, "folder")
}

/// Choose one `.zip` file.
pub fn choose_zip(ctx: Context, title: &'static str) -> std::io::Result<Request> {
    open(ctx, title, "zip")
}

fn open(ctx: Context, title: &'static str, kind: &'static str) -> std::io::Result<Request> {
    let mut cmd = Command::new("/usr/bin/python3");
    cmd.env_clear()
        .current_dir("/")
        .env("PATH", "/usr/bin:/bin")
        .args(["-I", "-c", include_str!("folder.py"), title, kind])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in ["HOME", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS", "LANG"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let mut child = cmd.spawn()?;
    let cancel = child.stdin.take().expect("piped stdin");
    let (send, result) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = child.stdout.take().expect("piped stdout").take(4096).read_to_end(&mut bytes);
        let selection = match child.wait().ok().and_then(|s| s.code()) {
            Some(0) if read.is_ok() && bytes.starts_with(b"/") && bytes.len() < 4096 => {
                Ok(Some(PathBuf::from(OsString::from_vec(bytes))))
            }
            Some(2) => Ok(None),
            _ => Err(UNAVAILABLE),
        };
        if send.send(selection).is_ok() {
            ctx.request_repaint();
        }
    });
    Ok(Request { _cancel: cancel, result })
}
