//! The system's folder and file chooser.
#[cfg_attr(target_os = "linux", path = "folder/portal.rs")]
#[cfg_attr(not(target_os = "linux"), path = "folder/native.rs")]
mod dialog;

use eframe::egui::Context;
use std::{path::PathBuf, sync::mpsc::Receiver};

pub type Selection = Result<Option<PathBuf>, &'static str>;
pub type MultiSelection = Result<Vec<PathBuf>, &'static str>;

pub struct Request {
    // Closing the portal's pipe also cancels the request if SiFlux exits.
    #[cfg(target_os = "linux")]
    _cancel: std::process::ChildStdin,
    pub result: Receiver<Selection>,
}

pub struct MultiRequest {
    #[cfg(target_os = "linux")]
    _cancel: std::process::ChildStdin,
    pub result: Receiver<MultiSelection>,
}

/// Choose a folder.
pub fn choose(ctx: Context, title: &'static str) -> std::io::Result<Request> {
    dialog::open(ctx, title, false)
}

/// Choose one `.zip` file.
pub fn choose_zip(ctx: Context, title: &'static str) -> std::io::Result<Request> {
    dialog::open(ctx, title, true)
}

/// Choose one or more image files.
pub fn choose_images(ctx: Context, title: &'static str) -> std::io::Result<MultiRequest> {
    dialog::open_images(ctx, title)
}
