//! Linux physical serial monitor with optional operator-approved TX.
//! Reuses the upload boundary's USB identification, single-use consent, TTL,
//! advisory USB lock and exclusive tty open without pulsing DTR/RTS.
use super::{
    Port,
    upload::{
        Device, SYS, TTL,
        serial::{drop_input, open_device_tty},
    },
};
use crate::{Result, desktop::UART_MESSAGE_LIMIT};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime},
};

const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const OLD_INPUT: Duration = Duration::from_millis(30);

pub const BAUD_RATES: &[u32] = &[
    50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 19200, 38400, 57600, 74880, 115200,
    230400, 250000, 460800, 500000, 576000, 921600, 1000000, 1500000, 2000000, 3000000, 4000000,
];

fn supported(baud: u32) -> Result<()> {
    if is_supported_baud(baud) {
        return Ok(());
    }
    Err(format!("Unsupported Linux baud rate {baud}. Choose a standard rate such as 9600 or 115200.").into())
}

pub fn is_supported_baud(baud: u32) -> bool {
    BAUD_RATES.contains(&baud)
}

pub fn review(port: &Port, baud: u32) -> Result<Review> {
    Review::prepare(Path::new(SYS), port, baud)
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

    pub fn open(self) -> Result<Session> {
        let write = self.allow_tx;
        self.open_at(Path::new(SYS), |device, baud, authorize| {
            let file = open_device_tty(Path::new(SYS), device, write, baud, authorize)?;
            drop_old_input(&device.port, &file)?;
            Ok(file)
        })
    }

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

/// Holds the exclusive tty descriptor and the per-USB-device lock.
/// Dropping the session releases both so uploads or other tools can open it.
#[must_use]
pub struct Session {
    device: Device,
    file: File,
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
        self.set_baud_at(Path::new(SYS), baud)
    }

    fn set_baud_at(&mut self, sys: &Path, baud: u32) -> Result<()> {
        supported(baud)?;
        self.device.check(sys)?;
        super::upload::serial::raw_at(&self.file, baud)?;
        self.baud = baud;
        Ok(())
    }

    pub fn read(&mut self, buf: &mut [u8]) -> ReadStatus {
        match self.file.read(buf) {
            Ok(0) => ReadStatus::Closed("Serial connection closed".into()),
            Ok(n) => ReadStatus::Bytes(n),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => ReadStatus::Empty,
            Err(e) => ReadStatus::Closed(e.to_string()),
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> std::result::Result<usize, WriteError> {
        self.write_at(Path::new(SYS), bytes)
    }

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
        self.device.is_unplugged(Path::new(SYS))
    }

    pub fn check_connected(&self) -> Result<()> {
        self.device.check(Path::new(SYS))
    }

    #[cfg(test)]
    fn check_at(&self, sys: &Path) -> Result<()> {
        self.device.check(sys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::ports::{
        scan,
        upload::serial::{exclusive, isolated_test_parent, pseudo, raw_at},
    };
    use std::{fs, io::Write, os::unix::fs::symlink, path::PathBuf};

    struct Fake(PathBuf);
    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Fake {
        fn new() -> Result<Self> {
            let sys = Self(std::env::temp_dir().join(crate::live::new_id("mon µ")?));
            fs::create_dir_all(sys.0.join("class/tty"))?;
            sys.connect("3-2", "ttyUSB0")?;
            Ok(sys)
        }
        fn connect(&self, name: &str, tty: &str) -> Result<()> {
            let usb = self.0.join("devices/usb1").join(name);
            let interface = usb.join(format!("{name}:1.0"));
            let target = interface.join(tty).join("tty").join(tty);
            fs::create_dir_all(&target)?;
            symlink(target, self.0.join("class/tty").join(tty))?;
            symlink("../../drivers/ch341", interface.join("driver"))?;
            fs::write(usb.join("idVendor"), "1a86\n")?;
            fs::write(usb.join("idProduct"), "7523\n")?;
            fs::write(usb.join("devnum"), "7\n")?;
            Ok(())
        }
        fn review(&self, baud: u32) -> Result<Review> {
            Review::prepare(&self.0, &scan(&self.0)?.ports[0], baud)
        }
        fn approve(&self, baud: u32) -> Result<Grant> {
            self.review(baud)?.decide(Decision::ConfirmBoardResetAndMonitor)
        }
    }

    #[test]
    fn consent_expiry_and_baud_validation() -> Result<()> {
        let sys = Fake::new()?;
        assert!(sys.review(12345).is_err());
        assert!(sys.review(115200)?.decide(Decision::Deny).is_err());
        let mut expired = sys.approve(115200)?;
        expired.issued -= TTL;
        assert!(expired.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
        let mut suspended = sys.approve(115200)?;
        suspended.wall -= TTL;
        assert!(suspended.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
        assert!(is_supported_baud(9600));
        assert!(is_supported_baud(115200));
        assert!(is_supported_baud(250000), "exact on boards with 16 MHz");
        assert!(is_supported_baud(74880), "what an ESP8266 says when it starts");
        assert!(!is_supported_baud(31250));
        assert!(BAUD_RATES.iter().all(|&baud| is_supported_baud(baud)) && BAUD_RATES.is_sorted());
        Ok(())
    }

    #[test]
    fn killed_monitor_releases_usb_lease_for_fresh_session() -> Result<()> {
        use std::{os::unix::process::ExitStatusExt, process::Command};

        let open = |sys: &Path| -> Result<_> {
            let (board, physical, _) = pseudo()?;
            let grant = Review::prepare(sys, &scan(sys)?.ports[0], 115200)?
                .decide(Decision::ConfirmBoardResetAndMonitor)?;
            let session = grant.open_at(sys, |_, baud, authorize| {
                authorize()?;
                exclusive(&physical)?;
                raw_at(&physical, baud)?;
                Ok(physical)
            })?;
            Ok((board, session))
        };
        if std::env::var_os("SIFLUX_CRASH_MONITOR_CHILD").is_some() {
            let (_board, _session) = open(&std::env::current_dir()?)?;
            File::create_new("ready")?;
            thread::sleep(Duration::from_secs(10));
            return Err("Monitor child was never killed".into());
        }
        let sys = Fake::new()?;
        let mut child = Command::new(std::env::current_exe()?)
            .current_dir(&sys.0)
            .env("SIFLUX_CRASH_MONITOR_CHILD", "1")
            .args(["--exact", thread::current().name().unwrap()])
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !sys.0.join("ready").exists() {
            if let Some(status) = child.try_wait()? {
                return Err(format!("Monitor exited before readiness: {status}").into());
            }
            if Instant::now() >= deadline {
                child.kill()?;
                child.wait()?;
                return Err("Timed out waiting for monitor".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
        let conflict = open(&sys.0);
        child.kill()?;
        assert_eq!(child.wait()?.signal(), Some(libc::SIGKILL));
        assert!(conflict.err().unwrap().to_string().contains("USB device busy"));

        // Reuse the same USB identity. Each session owns both ends of its
        // own PTY because a surviving master would retain TIOCEXCL.
        let (mut board, mut session) = open(&sys.0)?;
        board.write_all(b"alive")?;
        let mut buf = [0; 5];
        assert_eq!(session.read(&mut buf), ReadStatus::Bytes(5));
        assert_eq!(&buf, b"alive");
        Ok(())
    }

    #[test]
    fn exclusive_read_only_stream_disconnect_and_lock_release() -> Result<()> {
        if isolated_test_parent()? {
            return Ok(());
        }
        let sys = Fake::new()?;
        let (mut board, physical, node) = pseudo()?;
        let grant = sys.approve(115200)?;
        let mut session = grant.open_at(&sys.0, |_, baud, authorize| {
            authorize()?;
            exclusive(&physical)?;
            raw_at(&physical, baud)?;
            Ok(physical)
        })?;
        assert_eq!(session.location(), "3-2");
        assert_eq!(session.baud(), 115200);
        // Second open against the same node fails with EBUSY while monitored.
        let second = File::options().read(true).open(&node);
        assert_eq!(second.unwrap_err().raw_os_error(), Some(libc::EBUSY));
        // Competing USB lock fails while monitored.
        assert!(sys.approve(115200)?.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
        let mut buf = [0u8; 128];
        assert_eq!(session.read(&mut buf), ReadStatus::Empty);
        board.write_all(b"SiFlux Mega 2560 D13 v1\r\n")?;
        assert_eq!(session.read(&mut buf), ReadStatus::Bytes(25));
        assert_eq!(&buf[..25], b"SiFlux Mega 2560 D13 v1\r\n");
        // Verify binary/UTF-8 bytes pass through intact.
        board.write_all(&[0, 0x11, 0x13, 0xff, b'\n'])?;
        assert_eq!(session.read(&mut buf), ReadStatus::Bytes(5));
        assert_eq!(&buf[..5], &[0, 0x11, 0x13, 0xff, b'\n']);
        // Detect idle unplug even without reading an EOF.
        fs::remove_file(sys.0.join("class/tty/ttyUSB0"))?;
        assert!(session.check_at(&sys.0).is_err());
        assert!(session.device.is_unplugged(&sys.0));
        // Closing the board side reports Closed.
        drop(board);
        assert!(matches!(session.read(&mut buf), ReadStatus::Closed(_)));
        // Dropping the session releases the USB lock for re-open or upload.
        drop(session);
        sys.connect("3-2", "ttyUSB0").ok();
        let sys2 = Fake::new()?;
        let (_b2, p2, _) = pseudo()?;
        let reopened = sys2.approve(9600)?.open_at(&sys2.0, |_, baud, authorize| {
            authorize()?;
            exclusive(&p2)?;
            raw_at(&p2, baud)?;
            Ok(p2)
        })?;
        assert_eq!(reopened.baud(), 9600);
        Ok(())
    }

    #[test]
    fn live_baud_change_updates_session_and_rejects_unsupported_rate() -> Result<()> {
        if isolated_test_parent()? {
            return Ok(());
        }
        let sys = Fake::new()?;
        let (_board, physical, _) = pseudo()?;
        let mut session = sys.approve(115200)?.open_at(&sys.0, |_, baud, authorize| {
            authorize()?;
            exclusive(&physical)?;
            raw_at(&physical, baud)?;
            Ok(physical)
        })?;
        assert_eq!(session.baud(), 115200);
        session.set_baud_at(&sys.0, 9600)?;
        assert_eq!(session.baud(), 9600);
        assert!(session.set_baud_at(&sys.0, 31250).is_err());
        assert_eq!(session.baud(), 9600);
        session.set_baud_at(&sys.0, 74880)?;
        assert_eq!(session.baud(), 74880);
        Ok(())
    }

    #[test]
    fn a_monitor_starts_without_what_the_usb_chip_kept() -> Result<()> {
        let sys = Fake::new()?;
        let mut port = scan(&sys.0)?.ports.remove(0);
        for (driver, kept) in [("ch341", &b"new"[..]), ("cp210x", b"new"), ("cdc_acm", b"oldnew")] {
            let (mut board, mut file, _) = pseudo()?;
            port.driver = Some(driver.into());
            thread::scope(|scope| {
                board.write_all(b"old").unwrap();
                scope.spawn(|| drop_old_input(&port, &file)).join().unwrap().unwrap();
            });
            board.write_all(b"new")?;
            let (mut seen, mut buf) = (Vec::new(), [0; 9]);
            let deadline = Instant::now() + Duration::from_secs(2);
            while !seen.ends_with(b"new") && Instant::now() < deadline {
                match file.read(&mut buf) {
                    Ok(n) => seen.extend(&buf[..n]),
                    Err(_) => thread::sleep(Duration::from_millis(2)),
                }
            }
            assert_eq!(seen, kept, "{driver}");
        }
        Ok(())
    }

    #[test]
    fn disconnect_and_ambiguous_bridges_block_open() -> Result<()> {
        let sys = Fake::new()?;
        let grant = sys.approve(115200)?;
        sys.connect("3-3", "ttyUSB1")?;
        assert!(!grant.review.device.is_unplugged(&sys.0), "a second board does not unplug the first");
        assert!(grant.open_at(&sys.0, |_, _, _| unreachable!()).is_err());
        Ok(())
    }

    #[test]
    fn tx_requires_explicit_grant_bounds_payload_and_marks_uncertain_writes() -> Result<()> {
        if isolated_test_parent()? {
            return Ok(());
        }
        let sys = Fake::new()?;
        let (_board, physical_ro, _) = pseudo()?;
        let mut ro = sys.approve(115200)?.open_at(&sys.0, |_, baud, authorize| {
            authorize()?;
            exclusive(&physical_ro)?;
            raw_at(&physical_ro, baud)?;
            Ok(physical_ro)
        })?;
        assert!(!ro.allow_tx());
        assert!(matches!(ro.write_at(&sys.0, b"hi\n"), Err(WriteError::Rejected(_))));
        drop(ro);

        let (mut board, physical_rw, _) = pseudo()?;
        let grant = sys.review(115200)?.decide(Decision::ConfirmBoardResetMonitorAndSend)?;
        let mut rw = grant.open_at(&sys.0, |_, baud, authorize| {
            authorize()?;
            exclusive(&physical_rw)?;
            raw_at(&physical_rw, baud)?;
            Ok(physical_rw)
        })?;
        assert!(rw.allow_tx());
        assert!(matches!(rw.write_at(&sys.0, b""), Err(WriteError::Rejected(_))));
        assert!(matches!(rw.write_at(&sys.0, &vec![b'x'; UART_MESSAGE_LIMIT + 1]), Err(WriteError::Rejected(_))));
        let payload = b"ping \xc2\xb5\r\n";
        assert_eq!(rw.write_at(&sys.0, payload), Ok(payload.len()));
        let mut got = [0u8; 32];
        let n = board.read(&mut got)?;
        assert_eq!(&got[..n], payload);

        // Closing the board side before writing reports Uncertain (never silently retried).
        drop(board);
        assert!(matches!(rw.write_at(&sys.0, b"after-close\n"), Err(WriteError::Uncertain(_))));

        // Unplugging the USB device before writing reports Disconnected.
        fs::remove_file(sys.0.join("class/tty/ttyUSB0"))?;
        assert!(matches!(rw.write_at(&sys.0, b"after-unplug\n"), Err(WriteError::Disconnected(_))));
        Ok(())
    }
}
