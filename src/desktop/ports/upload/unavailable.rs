//! Stands in for `upload` where flashing USB boards is not supported yet. Approvals, sessions and
//! images are empty types, so the compiler proves none can exist here.
use super::Port;
use crate::{Result, boards::Board, platform::linux_only};
use serde_json::Value;
use std::path::Path;

/// Fails with a clear message where physical board uploads are not supported yet.
pub fn check_available() -> Result<()> {
    linux_only("Uploading to a USB board")?;
    Err("Uploading to a USB board is unavailable".into())
}

impl crate::desktop::Operation {
    pub fn take_firmware(&self) -> Option<Firmware> {
        None
    }
}

pub enum Firmware {}

impl Firmware {
    pub fn review(&self, _: &Port) -> Result<Review> {
        match *self {}
    }
    pub fn begin(&self, _: Grant) -> Result<Lease> {
        match *self {}
    }
}

#[derive(PartialEq)]
pub enum Decision {
    Deny,
    ConfirmBoardResetAndUpload,
    ConfirmUploadAndMegaMarker,
}

pub enum Review {}

impl Review {
    pub fn target(&self) -> (&Port, &str, &Value) {
        match *self {}
    }
    pub fn board(&self) -> Board {
        match *self {}
    }
    pub fn may_reconnect(&self) -> bool {
        match *self {}
    }
    pub fn decide(self, _: Decision) -> Result<Grant> {
        match self {}
    }
}

pub enum Grant {}
pub enum Lease {}
pub enum Interrupted {}

impl Interrupted {
    pub fn acknowledge(&self) -> Result<()> {
        match *self {}
    }
}

pub fn after_upload(_: &Port, _: Board, _: bool) -> Option<Port> {
    None
}

pub fn settled(_: &Port, _: &str) -> Option<String> {
    None
}

/// Nothing can have been interrupted.
pub fn recover_upload(_: &Path) -> Result<Option<Interrupted>> {
    Ok(None)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Progress {
    Preparing,
    WritingAndVerifying,
    Flashing { percent: u8 },
    Verifying { percent: u8 },
    CheckingReport,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    NotStarted(String),
    ToolVerified { bytes: usize, mega_marker: Option<bool>, running: bool },
    Uncertain(String),
}

#[derive(Default)]
pub struct Upload {}

impl Upload {
    pub fn cancel(&self) {}
    pub fn run(&self, _: &Path, lease: Lease, _: impl FnMut(Progress)) -> Outcome {
        match lease {}
    }
}
