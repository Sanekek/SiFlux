//! Physical serial monitor with optional operator-approved TX.
//! Enforces USB identification, single-use consent, TTL, per-USB-device locking
//! and exclusive port open without pulsing DTR/RTS to trigger a manual reset.
use super::Port;
#[cfg(not(target_os = "linux"))]
use super::sys::{self, Device};
#[cfg(target_os = "linux")]
use super::upload::{
    Device, SYS,
    serial::{drop_input, open_device_tty},
};
use crate::{Result, desktop::UART_MESSAGE_LIMIT};
use std::time::{Duration, Instant, SystemTime};
#[cfg(target_os = "linux")]
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    thread,
};

pub(super) const TTL: Duration = Duration::from_secs(30);
pub(super) const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const OLD_INPUT: Duration = Duration::from_millis(30);

pub const BAUD_RATES: &[u32] = &[
    50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 19200, 38400, 57600, 74880, 115200,
    230400, 250000, 460800, 500000, 576000, 921600, 1000000, 1500000, 2000000, 3000000, 4000000,
];

fn supported(baud: u32) -> Result<()> {
    if is_supported_baud(baud) {
        return Ok(());
    }
    Err(format!("Unsupported baud rate {baud}. Choose a standard rate such as 9600 or 115200.").into())
}

pub fn is_supported_baud(baud: u32) -> bool {
    BAUD_RATES.contains(&baud)
}

pub fn review(port: &Port, baud: u32) -> Result<Review> {
    #[cfg(target_os = "linux")]
    {
        Review::prepare(Path::new(SYS), port, baud)
    }
    #[cfg(not(target_os = "linux"))]
    {
        supported(baud)?;
        let device = Device::identify(port)?;
        device.check()?;
        Ok(Review { device, baud })
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Decision {
    Deny,
    ConfirmBoardResetAndMonitor,
    ConfirmBoardResetMonitorAndSend,
}

/// Present all of these details to the local operator before confirmation.
pub struct Review {
    device: Device,
    baud: u32,
}

impl Review {
    #[cfg(target_os = "linux")]
    fn prepare(sys: &Path, port: &Port, baud: u32) -> Result<Self> {
        supported(baud)?;
        let device = Device::identify(sys, port)?;
        device.check(sys)?;
        Ok(Self { device, baud })
    }

    pub fn target(&self) -> (&Port, &str, u32) {
        (&self.device.port, &self.device.location, self.baud)
    }

    /// Call only for explicit local confirmation of the physical board at
    /// this location, possible reset on open, and read-only or read/write monitoring.
    pub fn decide(self, decision: Decision) -> Result<Grant> {
        let allow_tx = match decision {
            Decision::Deny => return Err("Serial monitor cancelled".into()),
            Decision::ConfirmBoardResetAndMonitor => false,
            Decision::ConfirmBoardResetMonitorAndSend => true,
        };
        Ok(Grant { review: self, allow_tx, issued: Instant::now(), wall: SystemTime::now() })
    }
}

/// Non-cloneable. Even failed open attempts consume the grant.
///
/// ```compile_fail
/// use embedded_lab::desktop::ports::monitor::Grant;
/// fn replay(grant: Grant) {
///     let _ = grant.open();
///     let _ = grant.open();
/// }
/// ```
pub struct Grant {
    review: Review,
    allow_tx: bool,
    issued: Instant,
    wall: SystemTime,
}

impl Grant {
    fn check_ttl(&self) -> Result<()> {
        if self.issued.elapsed() >= TTL || !matches!(self.wall.elapsed(), Ok(elapsed) if elapsed < TTL) {
            return Err("Serial monitor approval expired. Review the port again.".into());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub fn open(self) -> Result<Session> {
        let write = self.allow_tx;
        self.open_at(Path::new(SYS), |device, baud, authorize| {
            let file = open_device_tty(Path::new(SYS), device, write, baud, authorize)?;
            drop_old_input(&device.port, &file)?;
            Ok(file)
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn open(self) -> Result<Session> {
        let write = self.allow_tx;
        self.check_ttl()?;
        self.review.device.check()?;
        let lock = self.review.device.lock_usb()?;
        let authorize = || {
            self.check_ttl()?;
            self.review.device.check()
        };
        let stream = sys::open(&self.review.device, write, self.review.baud, lock, &authorize)?;
        Ok(Session { device: self.review.device, stream, baud: self.review.baud, allow_tx: self.allow_tx })
    }

    #[cfg(target_os = "linux")]
    fn open_at(
        self,
        sys: &Path,
        opener: impl FnOnce(&Device, u32, &dyn Fn() -> Result<()>) -> Result<File>,
    ) -> Result<Session> {
        self.check_ttl()?;
        self.review.device.check(sys)?;
        self.review.device.lock_usb()?;
        let authorize = || {
            self.check_ttl()?;
            self.review.device.check(sys)
        };
        let file = opener(&self.review.device, self.review.baud, &authorize)?;
        Ok(Session { device: self.review.device, file, baud: self.review.baud, allow_tx: self.allow_tx })
    }
}

/// A USB-UART chip hands over what it received before the port was open, often at another speed. It takes
/// a few milliseconds, during which a board that restarts says nothing yet. Built-in USB has no such chip.
#[cfg(target_os = "linux")]
fn drop_old_input(port: &Port, file: &File) -> io::Result<()> {
    if port.driver.as_deref() != Some("cdc_acm") {
        thread::sleep(OLD_INPUT);
        drop_input(file)?;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadStatus {
    Bytes(usize),
    Empty,
    Closed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteError {
    /// Refused before any byte was written. No automatic retry is performed.
    Rejected(String),
    /// Device identity changed or an error/timeout happened during write.
    /// Stop monitoring and reidentify before trying again.
    Uncertain(String),
    /// USB connection changed before write; close session and reidentify.
    Disconnected(String),
}

/// Holds the exclusive serial descriptor/handle and the per-USB-device lock.
/// Dropping the session releases both so uploads or other tools can open it.
#[must_use]
pub struct Session {
    device: Device,
    #[cfg(target_os = "linux")]
    file: File,
    #[cfg(not(target_os = "linux"))]
    stream: sys::Stream,
    baud: u32,
    allow_tx: bool,
}

impl Session {
    pub fn port(&self) -> &Port {
        &self.device.port
    }

    pub fn location(&self) -> &str {
        &self.device.location
    }

    pub fn baud(&self) -> u32 {
        self.baud
    }

    pub fn allow_tx(&self) -> bool {
        self.allow_tx
    }

    pub fn set_baud(&mut self, baud: u32) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.set_baud_at(Path::new(SYS), baud)
        }
        #[cfg(not(target_os = "linux"))]
        {
            supported(baud)?;
            self.device.check()?;
            self.stream.set_baud(baud, self.baud)?;
            self.baud = baud;
            Ok(())
        }
    }

    #[cfg(target_os = "linux")]
    fn set_baud_at(&mut self, sys: &Path, baud: u32) -> Result<()> {
        supported(baud)?;
        self.device.check(sys)?;
        super::upload::serial::raw_at(&self.file, baud)?;
        self.baud = baud;
        Ok(())
    }

    pub fn read(&mut self, buf: &mut [u8]) -> ReadStatus {
        #[cfg(target_os = "linux")]
        {
            match self.file.read(buf) {
                Ok(0) => ReadStatus::Closed("Serial connection closed".into()),
                Ok(n) => ReadStatus::Bytes(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => ReadStatus::Empty,
                Err(e) => ReadStatus::Closed(e.to_string()),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.stream.read(buf)
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> std::result::Result<usize, WriteError> {
        #[cfg(target_os = "linux")]
        {
            self.write_at(Path::new(SYS), bytes)
        }
        #[cfg(not(target_os = "linux"))]
        {
            if !self.allow_tx {
                return Err(WriteError::Rejected("Sending is disabled for this read-only session.".into()));
            }
            if bytes.is_empty() || bytes.len() > UART_MESSAGE_LIMIT {
                return Err(WriteError::Rejected(format!(
                    "Send between 1 and {UART_MESSAGE_LIMIT} bytes per message."
                )));
            }
            if let Err(error) = self.device.check() {
                return Err(WriteError::Disconnected(error.to_string()));
            }
            self.stream.write(bytes, Instant::now() + WRITE_TIMEOUT)
        }
    }

    #[cfg(target_os = "linux")]
    fn write_at(&mut self, sys: &Path, bytes: &[u8]) -> std::result::Result<usize, WriteError> {
        if !self.allow_tx {
            return Err(WriteError::Rejected("Sending is disabled for this read-only session.".into()));
        }
        if bytes.is_empty() || bytes.len() > UART_MESSAGE_LIMIT {
            return Err(WriteError::Rejected(format!(
                "Send between 1 and {UART_MESSAGE_LIMIT} bytes per message."
            )));
        }
        if let Err(error) = self.device.check(sys) {
            return Err(WriteError::Disconnected(error.to_string()));
        }
        let deadline = Instant::now() + WRITE_TIMEOUT;
        let mut written = 0;
        while written < bytes.len() {
            match self.file.write(&bytes[written..]) {
                Ok(0) => {
                    return Err(WriteError::Uncertain(format!(
                        "Sent {written} of {} bytes before the connection stopped accepting data. No automatic retry.",
                        bytes.len()
                    )));
                }
                Ok(n) => written += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err(if written == 0 {
                            WriteError::Uncertain(
                                "Write timed out before confirming transmission. Check the board; no automatic retry."
                                    .into(),
                            )
                        } else {
                            WriteError::Uncertain(format!(
                                "Sent {written} of {} bytes before timeout. Check the board; no automatic retry.",
                                bytes.len()
                            ))
                        });
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => {
                    return Err(WriteError::Uncertain(format!(
                        "Sent {written} of {} bytes before error: {e}. Check the board; no automatic retry.",
                        bytes.len()
                    )));
                }
            }
        }
        Ok(written)
    }

    pub fn is_unplugged(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.device.is_unplugged(Path::new(SYS))
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.device.is_unplugged()
        }
    }

    pub fn check_connected(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.device.check(Path::new(SYS))
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.stream.check_comm()?;
            self.device.check()
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    fn check_at(&self, sys: &Path) -> Result<()> {
        self.device.check(sys)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
