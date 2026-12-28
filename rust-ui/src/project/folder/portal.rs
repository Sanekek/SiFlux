//! The Linux desktop portal. Only the embedded helper runs, never a project command.
use super::{MultiRequest, Request};
use eframe::egui::Context;
use std::{
    env,
    ffi::OsString,
    io::Read,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
};

const UNAVAILABLE: &str = "File chooser unavailable. Check the desktop portal, PyGObject and libportal 0.10+.";

fn spawn_portal(title: &'static str, mode: &'static str) -> std::io::Result<std::process::Child> {
    let mut cmd = Command::new("/usr/bin/python3");
    cmd.env_clear()
        .current_dir("/")
        .env("PATH", "/usr/bin:/bin")
        .args(["-I", "-c", include_str!("portal.py"), title, mode])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in ["HOME", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS", "LANG"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.spawn()
}

pub fn open(ctx: Context, title: &'static str, zip: bool) -> std::io::Result<Request> {
    let mut child = spawn_portal(title, if zip { "zip" } else { "folder" })?;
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

pub fn open_images(ctx: Context, title: &'static str) -> std::io::Result<MultiRequest> {
    let mut child = spawn_portal(title, "images")?;
    let cancel = child.stdin.take().expect("piped stdin");
    let (send, result) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = child.stdout.take().expect("piped stdout").take(65_536).read_to_end(&mut bytes);
        let selection = match child.wait().ok().and_then(|s| s.code()) {
            Some(0) if read.is_ok() && bytes.len() < 65_536 => {
                let paths = bytes
                    .split(|&b| b == 0)
                    .filter(|part| part.starts_with(b"/") && part.len() < 4096)
                    .map(|part| PathBuf::from(OsString::from_vec(part.to_vec())))
                    .collect();
                Ok(paths)
            }
            Some(2) => Ok(Vec::new()),
            _ => Err(UNAVAILABLE),
        };
        if send.send(selection).is_ok() {
            ctx.request_repaint();
        }
    });
    Ok(MultiRequest { _cancel: cancel, result })
}
