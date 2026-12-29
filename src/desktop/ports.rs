//! Passive USB serial inventory. These fields are display hints only.
//! Never open a serial port, query a USB endpoint, or derive authority from a row.
use crate::Result;

pub(super) const ENTRY_LIMIT: usize = 4096;
pub(super) const PORT_LIMIT: usize = 128;
/// Shorter serial numbers, such as `0001`, are the same on many boards.
pub(super) const OWN_SERIAL: usize = 12;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as sys;
#[cfg(target_os = "linux")]
use linux::{attachment_at, connection, scan};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as sys;

pub mod monitor;
#[cfg_attr(not(target_os = "linux"), path = "ports/upload/unavailable.rs")]
pub mod upload;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub tty: String,
    pub vendor: u16,
    pub product: u16,
    pub driver: Option<String>,
    pub serial: Option<String>,
    /// USB place and attachment token, such as `3-1:14`. Connecting a board again changes it, so another
    /// board does not pass as this one. `None` if the serial number tells boards apart.
    pub connection: Option<String>,
}

#[derive(Default)]
pub struct Inventory {
    pub ports: Vec<Port>,
    pub skipped: usize,
    pub truncated: bool,
}

/// Platform display path for a serial port (`COM3` on Windows, `/dev/ttyUSB0` on Unix).
pub fn port_path(tty: &str) -> String {
    #[cfg(windows)]
    {
        tty.to_owned()
    }
    #[cfg(unix)]
    {
        format!("/dev/{tty}")
    }
}

pub fn discover() -> Result<Inventory> {
    static SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SCAN.try_lock().map_err(|_| "USB inventory busy. Refresh in a moment.")?;
    sys::discover()
}

/// Where a port is connected right now, also if its serial number is its own. Connecting the board again
/// changes it. `None` if the board is gone or another one took its place.
pub fn attachment(port: &Port) -> Option<String> {
    sys::attachment(port)
}

// Do not display control characters, bidi overrides or partial identifiers.
pub(super) fn display_text(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?.trim_end_matches(['\r', '\n']);
    (!text.is_empty() && text.len() <= 128 && text.bytes().all(|b| b.is_ascii_graphic() || b == b' '))
        .then(|| text.to_owned())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn display_str(raw: &str) -> Option<String> {
    display_text(raw.trim_end_matches('\0').as_bytes())
}
