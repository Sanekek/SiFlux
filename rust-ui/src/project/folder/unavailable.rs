//! No chooser on this system yet.
use super::Request;
use eframe::egui::Context;
use std::io;

pub fn open(_: Context, _: &'static str, _: &'static str) -> io::Result<Request> {
    embedded_lab::platform::linux_only("Choosing a folder or file").map_err(io::Error::other)?;
    Err(io::ErrorKind::Unsupported.into())
}
