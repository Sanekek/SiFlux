//! The system's folder and file chooser.
#[cfg_attr(not(target_os = "linux"), path = "folder/unavailable.rs")]
mod portal;

use eframe::egui::Context;
use std::{path::PathBuf, process::ChildStdin, sync::mpsc::Receiver};

pub type Selection = Result<Option<PathBuf>, &'static str>;

pub struct Request {
    // Closing the pipe also cancels the request if SiFlux exits.
    _cancel: Option<ChildStdin>,
    pub result: Receiver<Selection>,
}

/// Choose a folder.
pub fn choose(ctx: Context, title: &'static str) -> std::io::Result<Request> {
    portal::open(ctx, title, "folder")
}

/// Choose one `.zip` file.
pub fn choose_zip(ctx: Context, title: &'static str) -> std::io::Result<Request> {
    portal::open(ctx, title, "zip")
}
