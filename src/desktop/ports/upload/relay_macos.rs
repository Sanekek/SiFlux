//! macOS upload relay. SiFlux owns `/dev/cu.*` exclusively and gives the uploader a fresh PTY.
use super::super::sys::{Device, open_tty, raw_at};
use crate::Result;
use std::{
    cell::Cell,
    ffi::CStr,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::OpenOptionsExt,
    },
    time::{Duration, Instant},
};

// `libc` does not expose these Darwin modem-control ioctls.
pub(super) const TIOCM_DTR: libc::c_int = 0x2;
pub(super) const TIOCM_RTS: libc::c_int = 0x4;
pub(super) const TIOCMGET: libc::c_ulong = 0x4004_746a;
pub(super) const TIOCMBIC: libc::c_ulong = 0x8004_746b;
pub(super) const TIOCMBIS: libc::c_ulong = 0x8004_746c;
pub(super) const TIOCMSET: libc::c_ulong = 0x8004_746d;
const TIOCNXCL: libc::c_ulong = 0x2000_740e;
// Darwin thread-safe `_IOR('t', 83, [u8; 128])` alternative to `ptsname`.
const TIOCPTYGNAME: libc::c_ulong = 0x4080_7453;
/// The speed in which the ROM of an ESP8266 talks.
const ESP8266_BOOT: u32 = 74_880;

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

pub(super) fn pseudo() -> io::Result<(File, File, String)> {
    // SAFETY: `posix_openpt` returns one owned descriptor; `ptsname` is read immediately under this descriptor.
    unsafe {
        let fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        check(fd)?;
        let master = File::from_raw_fd(fd);
        check(libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC))?;
        check(libc::fcntl(master.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK))?;
        check(libc::grantpt(master.as_raw_fd()))?;
        check(libc::unlockpt(master.as_raw_fd()))?;
        let mut name_buf = [0u8; 128];
        check(libc::ioctl(master.as_raw_fd(), TIOCPTYGNAME, name_buf.as_mut_ptr()))?;
        let name = CStr::from_bytes_until_nul(&name_buf)
            .map_err(io::Error::other)?
            .to_str()
            .map_err(io::Error::other)?
            .to_owned();
        let slave = File::options()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW)
            .open(&name)?;
        raw_at(&slave, 115_200)?;
        Ok((master, slave, name))
    }
}

#[derive(Default)]
struct Pending(Vec<u8>);

impl Pending {
    fn transfer(&mut self, mut from: impl Read, mut to: impl Write) -> io::Result<()> {
        if self.0.is_empty() {
            let mut buffer = [0; 4096];
            match from.read(&mut buffer) {
                Ok(0) => return Err(io::Error::other("Serial connection closed")),
                Ok(n) => self.0.extend_from_slice(&buffer[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        match to.write(&self.0) {
            Ok(0) => Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                self.0.drain(..n);
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(()),
            Err(e) => Err(e),
        }
    }
}

fn set_line(file: &File, line: libc::c_int, asserted: bool) -> io::Result<()> {
    let request = if asserted { TIOCMBIS } else { TIOCMBIC };
    // SAFETY: both requests read one int from the pointer.
    check(unsafe { libc::ioctl(file.as_raw_fd(), request, &line) })
}

/// Asserts one line and releases another at the same moment so an ESP8266 reset circuit does not
/// start the chip before GPIO0 is held low.
fn swap_lines(file: &File, assert: libc::c_int, release: libc::c_int) -> io::Result<()> {
    let mut lines: libc::c_int = 0;
    // SAFETY: both requests use one int behind the pointer.
    unsafe {
        check(libc::ioctl(file.as_raw_fd(), TIOCMGET, &mut lines))?;
        lines = (lines | assert) & !release;
        check(libc::ioctl(file.as_raw_fd(), TIOCMSET, &lines))
    }
}

fn drop_input(file: &File) -> io::Result<()> {
    // SAFETY: `file` is a live terminal descriptor.
    check(unsafe { libc::tcflush(file.as_raw_fd(), libc::TCIFLUSH) })
}

/// Ask a running Leonardo or Micro sketch to restart into its bootloader by closing at 1200 baud.
pub(super) fn touch(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<()> {
    let physical = open_tty(device, 1200, &authorize)?;
    let _ = set_line(&physical, TIOCM_DTR, false);
    let _ = unsafe { libc::ioctl(physical.as_raw_fd(), TIOCNXCL) };
    Ok(())
}

/// macOS can publish `/dev/cu.*` slightly before the user can open it after reconnect.
pub(super) fn wait_until_open_is_allowed(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<()> {
    let node = std::ffi::CString::new(format!("/dev/{}", device.port.tty))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    // SAFETY: `access` only reads the NUL-terminated path.
    while unsafe { libc::access(node.as_ptr(), libc::R_OK | libc::W_OK) } != 0 && Instant::now() < deadline {
        authorize()?;
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// A line, its new state and the milliseconds to wait.
type Step = (libc::c_int, bool, u64);

/// Restarts the built-in USB of an ESP32 chip in upload mode. The hardware acts on the order in which the
/// lines change: DTR alone selects the mode, RTS alone resets.
const UPLOAD_MODE: [Step; 6] = [
    (TIOCM_RTS, false, 0),
    (TIOCM_DTR, false, 100),
    (TIOCM_DTR, true, 100),
    (TIOCM_RTS, true, 0),
    (TIOCM_DTR, false, 100),
    (TIOCM_RTS, false, 0),
];
/// The step that resets the chip.
const RESET: usize = 4;

/// Restarts an ESP32 chip into its program, through a USB-UART chip or built-in USB.
const PROGRAM: [Step; 3] = [(TIOCM_DTR, false, 0), (TIOCM_RTS, true, 100), (TIOCM_RTS, false, 0)];

pub(super) struct Relay {
    master: File,
    _slave: File,
    pub name: String,
    physical: File,
    tx: Pending,
    rx: Pending,
}

impl Relay {
    fn new((master, slave, name): (File, File, String), physical: File) -> Self {
        Self { master, _slave: slave, name, physical, tx: Pending::default(), rx: Pending::default() }
    }

    pub fn open(device: &Device, baud: u32, uno: bool, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let pty = pseudo()?;
        let physical = open_tty(device, baud, &authorize)?;
        // Wrap immediately so any error below runs `Drop` and clears `TIOCEXCL`.
        let relay = Self::new(pty, physical);
        let fd = relay.physical.as_raw_fd();
        let lines = TIOCM_DTR | TIOCM_RTS;
        // SAFETY: both modem-control ioctls read one int from the pointer.
        let toggle = |request| check(unsafe { libc::ioctl(fd, request, &lines) });
        toggle(TIOCMBIC)?;
        std::thread::sleep(Duration::from_millis(if uno { 250 } else { 50 }));
        authorize()?;
        toggle(TIOCMBIS)?;
        std::thread::sleep(Duration::from_micros(100));
        toggle(TIOCMBIC)?;
        std::thread::sleep(Duration::from_millis(100));
        drop_input(&relay.physical)?;
        Ok(relay)
    }

    pub fn open_waiting(device: &Device, baud: u32, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let pty = pseudo()?;
        let physical = open_tty(device, baud, &authorize)?;
        let relay = Self::new(pty, physical);
        drop_input(&relay.physical)?;
        Ok(relay)
    }

    /// Open the built-in USB of an ESP32 chip and restart it in upload mode. Sets `restarted` before
    /// the chip can notice.
    pub fn open_usb_jtag(
        device: &Device,
        restarted: &Cell<bool>,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        let relay = Self::open_waiting(device, 115_200, &authorize)?;
        for (at, (line, asserted, pause)) in UPLOAD_MODE.into_iter().enumerate() {
            authorize()?;
            if at == RESET {
                restarted.set(true);
            }
            set_line(&relay.physical, line, asserted)?;
            std::thread::sleep(Duration::from_millis(pause));
        }
        drop_input(&relay.physical)?;
        Ok(relay)
    }

    /// Open a physical tty exclusively and run the classic EN/IO0 download-mode
    /// reset sequence of ESP chips (IO0 low while EN pulses low -> high).
    pub fn open_esp(device: &Device, esp8266: bool, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let pty = pseudo()?;
        let physical = open_tty(device, 115_200, &authorize)?;
        // Wrap immediately so any error below runs `Drop` and clears `TIOCEXCL`.
        let relay = Self::new(pty, physical);
        set_line(&relay.physical, TIOCM_DTR, false)?;
        set_line(&relay.physical, TIOCM_RTS, true)?;
        std::thread::sleep(Duration::from_millis(100));
        authorize()?;
        if esp8266 {
            swap_lines(&relay.physical, TIOCM_DTR, TIOCM_RTS)?;
        } else {
            set_line(&relay.physical, TIOCM_DTR, true)?;
            set_line(&relay.physical, TIOCM_RTS, false)?;
        }
        std::thread::sleep(Duration::from_millis(50));
        set_line(&relay.physical, TIOCM_DTR, false)?;
        drop_input(&relay.physical)?;
        Ok(relay)
    }

    pub fn physical(&self) -> &File {
        &self.physical
    }

    /// Pulse EN (RTS) to reboot the ESP chip into the newly written application,
    /// then drain the ROM bootloader burst before the relay closes the tty.
    pub fn hard_reset(&self, esp8266: bool) -> io::Result<Vec<u8>> {
        if esp8266 {
            raw_at(&self.physical, ESP8266_BOOT)?;
        }
        for (line, asserted, pause) in PROGRAM {
            set_line(&self.physical, line, asserted)?;
            std::thread::sleep(Duration::from_millis(pause));
            if asserted {
                drop_input(&self.physical)?;
            }
        }
        Ok(self.drain_reset_burst(Duration::from_millis(600), Duration::from_millis(150)))
    }

    fn drain_reset_burst(&self, limit: Duration, quiet: Duration) -> Vec<u8> {
        const MAX_BYTES: usize = 64 * 1024;
        let mut input = &self.physical;
        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + limit;
        let mut last_rx = None;
        let mut seen = Vec::new();
        while Instant::now() < deadline && seen.len() < MAX_BYTES {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&buf[..n]);
                    last_rx = Some(Instant::now());
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if last_rx.is_some_and(|t| t.elapsed() >= quiet) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
        seen
    }

    pub fn mega_marker(&self, mut check: impl FnMut() -> Result<()>) -> Result<bool> {
        let mut input = &self.physical;
        let mut data = [0u8; 512];
        let mut size = 0;
        let end = Instant::now() + Duration::from_secs(3);
        while size < data.len() && Instant::now() < end {
            check()?;
            match input.read(&mut data[size..]) {
                Ok(0) => return Err("Board disconnected during marker check".into()),
                Ok(n) => {
                    size += n;
                    if data[..size]
                        .split_inclusive(|&b| b == b'\n')
                        .any(|line| line == b"SiFlux Mega 2560 D13 v1\r\n")
                    {
                        return Ok(true);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(false)
    }

    pub fn pump(&mut self, _child_pid: u32) -> io::Result<()> {
        self.tx.transfer(&self.master, &self.physical)?;
        self.rx.transfer(&self.physical, &self.master)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // SAFETY: `self.physical` is a live terminal descriptor owned by this relay.
        unsafe {
            let _ = libc::tcflush(self.physical.as_raw_fd(), libc::TCOFLUSH);
            let _ = libc::ioctl(self.physical.as_raw_fd(), TIOCNXCL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darwin_modem_constants_and_pty_relay() -> Result<()> {
        assert_eq!(TIOCM_DTR, 0x2);
        assert_eq!(TIOCM_RTS, 0x4);
        assert_eq!(TIOCMGET, 0x4004_746a);
        assert_eq!(TIOCMBIC, 0x8004_746b);
        assert_eq!(TIOCMBIS, 0x8004_746c);
        assert_eq!(TIOCMSET, 0x8004_746d);
        let (mut board, physical, _) = pseudo()?;
        let (master, slave, name) = pseudo()?;
        assert!(name.starts_with("/dev/"));
        let mut tool = File::options().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(&name)?;
        let mut relay = Relay::new((master, slave, name), physical);
        tool.write_all(b"sync!")?;
        relay.pump(0)?;
        let mut buf = [0u8; 16];
        let n = board.read(&mut buf)?;
        assert_eq!(&buf[..n], b"sync!");
        board.write_all(b"ok!")?;
        relay.pump(0)?;
        let n = tool.read(&mut buf)?;
        assert_eq!(&buf[..n], b"ok!");
        Ok(())
    }
}
