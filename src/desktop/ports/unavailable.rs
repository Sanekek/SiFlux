//! Stands in for `ports` where USB boards are not supported yet. It opens nothing. Approvals,
//! sessions and images are empty types, so the compiler proves none can exist here.
use crate::{Result, platform::linux_only};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub tty: String,
    pub vendor: u16,
    pub product: u16,
    pub driver: Option<String>,
    pub serial: Option<String>,
    pub connection: Option<String>,
}

#[derive(Default)]
pub struct Inventory {
    pub ports: Vec<Port>,
    pub skipped: usize,
    pub truncated: bool,
}

pub fn discover() -> Result<Inventory> {
    unavailable()
}

pub fn attachment(_: &Port) -> Option<String> {
    None
}

fn unavailable<T>() -> Result<T> {
    linux_only("Using a USB board")?;
    Err("USB boards are unavailable".into())
}

impl crate::desktop::Operation {
    pub fn take_firmware(&self) -> Option<upload::Firmware> {
        None
    }
}

pub mod monitor {
    use super::{Port, unavailable};
    use crate::Result;

    pub const BAUD_RATES: &[u32] = &[];

    pub fn is_supported_baud(_: u32) -> bool {
        false
    }

    pub fn review(_: &Port, _: u32) -> Result<Review> {
        unavailable()
    }

    #[derive(PartialEq, Eq, Clone, Copy, Debug)]
    pub enum Decision {
        Deny,
        ConfirmBoardResetAndMonitor,
        ConfirmBoardResetMonitorAndSend,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum ReadStatus {
        Bytes(usize),
        Empty,
        Closed(String),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum WriteError {
        Rejected(String),
        Uncertain(String),
        Disconnected(String),
    }

    pub enum Review {}

    impl Review {
        pub fn target(&self) -> (&Port, &str, u32) {
            match *self {}
        }
        pub fn decide(self, _: Decision) -> Result<Grant> {
            match self {}
        }
    }

    pub enum Grant {}

    impl Grant {
        pub fn open(self) -> Result<Session> {
            match self {}
        }
    }

    pub enum Session {}

    // Dropping a real session closes the port.
    impl Drop for Session {
        fn drop(&mut self) {}
    }

    impl Session {
        pub fn set_baud(&mut self, _: u32) -> Result<()> {
            match *self {}
        }
        pub fn read(&mut self, _: &mut [u8]) -> ReadStatus {
            match *self {}
        }
        pub fn write(&mut self, _: &[u8]) -> std::result::Result<usize, WriteError> {
            match *self {}
        }
        pub fn is_unplugged(&self) -> bool {
            match *self {}
        }
        pub fn check_connected(&self) -> Result<()> {
            match *self {}
        }
    }
}

pub mod upload {
    use super::Port;
    use crate::{Result, boards::Board};
    use serde_json::Value;
    use std::path::Path;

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
}
