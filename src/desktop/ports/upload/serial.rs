//! Linux application upload transport. Only SiFlux opens the physical tty.
//! AVRDUDE gets a fresh pseudoterminal and never sees a reusable USB path.
use super::{Device, SYS};
use crate::Result;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::Path,
    time::{Duration, Instant},
};

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

pub(in crate::desktop::ports) fn raw_at(file: &File, speed: libc::speed_t) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: tcgetattr initializes the termios before the subsequent calls.
    unsafe {
        let mut settings = std::mem::MaybeUninit::uninit();
        check(libc::tcgetattr(fd, settings.as_mut_ptr()))?;
        let mut t = settings.assume_init();
        libc::cfmakeraw(&mut t);
        t.c_cflag &= !(libc::CRTSCTS | libc::CSTOPB);
        t.c_cflag |= libc::CLOCAL | libc::CREAD;
        check(libc::cfsetspeed(&mut t, speed))?;
        check(libc::tcsetattr(fd, libc::TCSANOW, &t))
    }
}

fn raw(file: &File) -> io::Result<()> {
    raw_at(file, libc::B115200)
}

pub(in crate::desktop::ports) fn exclusive(file: &File) -> Result<()> {
    file.try_lock().map_err(|_| "Serial port in use. Close other monitors.")?;
    // SAFETY: TIOCEXCL has no pointer argument.
    check(unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCEXCL) })?;
    Ok(())
}

fn tty_mode(path: &Path, write: bool) -> io::Result<File> {
    File::options()
        .read(true)
        .write(write)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW)
        .open(path)
}

fn tty(path: &Path) -> io::Result<File> {
    tty_mode(path, true)
}

// TIOCEXCL blocks later unprivileged opens, but doesn't evict an existing
// reader. Check visible descriptors without reading their contents or names.
// Procfs may hide processes. This supplements the USB lease and tty locks.
fn check_holders(rdev: u64, own: Option<&File>) -> Result<()> {
    let own = own.map(|f| {
        Path::new("/proc").join(std::process::id().to_string()).join("fd").join(f.as_raw_fd().to_string())
    });
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut remaining = 131_072usize;
    let mut budget = || -> Result<()> {
        if remaining == 0 || Instant::now() >= deadline {
            return Err("Serial port ownership check exceeded its limit. Close other applications.".into());
        }
        remaining -= 1;
        Ok(())
    };
    let hidden_or_gone = |e: &io::Error| {
        matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound)
            || e.raw_os_error() == Some(libc::ESRCH)
    };
    for process in std::fs::read_dir("/proc")? {
        budget()?;
        let process = process?;
        if !process.file_name().as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let entries = match std::fs::read_dir(process.path().join("fd")) {
            Ok(entries) => entries,
            Err(e) if hidden_or_gone(&e) => continue,
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            budget()?;
            let path = entry?.path();
            if own.as_ref() == Some(&path) {
                continue;
            }
            match path.metadata() {
                Ok(m) if m.file_type().is_char_device() && m.rdev() == rdev => {
                    return Err("Serial port in use. Close other monitors.".into());
                }
                Ok(_) => (),
                Err(e) if hidden_or_gone(&e) => (),
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}

fn claim_tty(file: &File, rdev: u64, authorize: impl Fn() -> Result<()>) -> Result<()> {
    exclusive(file)?;
    if let Err(e) = check_holders(rdev, Some(file)).and_then(|()| authorize()) {
        // A racing opener may keep the tty alive after our close.
        // SAFETY: TIOCNXCL takes no argument and the descriptor is live.
        check(unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCNXCL) })?;
        return Err(e);
    }
    Ok(())
}

pub(in crate::desktop::ports) fn open_device_tty(
    sys: &Path,
    device: &Device,
    write: bool,
    speed: libc::speed_t,
    authorize: impl Fn() -> Result<()>,
) -> Result<File> {
    let node = Path::new("/dev").join(&device.port.tty);
    let meta = node.symlink_metadata()?;
    let expected = std::fs::read_to_string(sys.join("class/tty").join(&device.port.tty).join("dev"))?;
    if !meta.file_type().is_char_device()
        || expected.trim() != format!("{}:{}", libc::major(meta.rdev()), libc::minor(meta.rdev()))
    {
        return Err("Serial node does not match the selected USB connection".into());
    }
    check_holders(meta.rdev(), None)?;
    authorize()?;
    let physical = tty_mode(&node, write)?;
    let current = physical.metadata()?;
    if (meta.dev(), meta.ino(), meta.rdev()) != (current.dev(), current.ino(), current.rdev()) {
        return Err("Serial node changed on open".into());
    }
    claim_tty(&physical, meta.rdev(), || {
        device.check(sys)?;
        authorize()
    })?;
    raw_at(&physical, speed)?;
    Ok(physical)
}

pub(in crate::desktop::ports) fn pseudo() -> io::Result<(File, File, String)> {
    // SAFETY: success returns one owned descriptor. The master pins this pts number.
    let master = unsafe {
        let fd = libc::posix_openpt(libc::O_RDWR | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC);
        check(fd)?;
        File::from_raw_fd(fd)
    };
    let mut number = 0u32;
    // SAFETY: the descriptor is live and TIOCGPTN writes one unsigned integer.
    unsafe {
        check(libc::grantpt(master.as_raw_fd()))?;
        check(libc::unlockpt(master.as_raw_fd()))?;
        check(libc::ioctl(master.as_raw_fd(), libc::TIOCGPTN, &mut number))?;
    }
    let name = format!("/dev/pts/{number}");
    let slave = tty(Path::new(&name))?;
    raw(&slave)?;
    Ok((master, slave, name))
}

// Keep at most one chunk per direction. A short write must never replay
// the accepted prefix or let subsequent input overtake the pending suffix.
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

/// Ask a running Leonardo or Micro sketch to restart into its bootloader. The sketch starts a timer when
/// its port closes at 1200 baud.
pub(super) fn touch(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<()> {
    let physical = open_device_tty(Path::new(SYS), device, true, libc::B1200, authorize)?;
    set_line(&physical, libc::TIOCM_DTR, false)?;
    Ok(())
}

/// Linux creates the port of a new device before it lets its users open it.
pub(super) fn wait_until_open_is_allowed(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<()> {
    let node = std::ffi::CString::new(format!("/dev/{}", device.port.tty))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    // SAFETY: access only reads the path, which ends with a zero.
    while unsafe { libc::access(node.as_ptr(), libc::R_OK | libc::W_OK) } != 0 && Instant::now() < deadline {
        authorize()?;
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn set_line(file: &File, line: libc::c_int, asserted: bool) -> io::Result<()> {
    let request = if asserted { libc::TIOCMBIS } else { libc::TIOCMBIC };
    // SAFETY: both requests read one int from the pointer.
    check(unsafe { libc::ioctl(file.as_raw_fd(), request, &line) })
}

fn drop_input(file: &File) -> io::Result<()> {
    // SAFETY: tcflush acts only on the held descriptor's input.
    check(unsafe { libc::tcflush(file.as_raw_fd(), libc::TCIFLUSH) })
}

pub(super) struct Relay {
    master: File,
    _slave: File,
    pub name: String,
    physical: File,
    tx: Pending,
    rx: Pending,
}

impl Relay {
    pub fn open(device: &Device, uno: bool, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let (master, slave, name) = pseudo()?;
        let physical = open_device_tty(Path::new(SYS), device, true, libc::B115200, &authorize)?;
        // Match the pinned Arduino/Wiring negative-logic USB auto-reset pulse.
        let fd = physical.as_raw_fd();
        let lines = libc::TIOCM_DTR | libc::TIOCM_RTS;
        // SAFETY: both modem control operations read an int from the given pointer.
        let toggle = |request| check(unsafe { libc::ioctl(fd, request, &lines) });
        toggle(libc::TIOCMBIC)?;
        std::thread::sleep(Duration::from_millis(if uno { 250 } else { 50 }));
        authorize()?;
        toggle(libc::TIOCMBIS)?;
        std::thread::sleep(Duration::from_micros(100));
        toggle(libc::TIOCMBIC)?;
        std::thread::sleep(Duration::from_millis(100));
        drop_input(&physical)?;
        Ok(Self { master, _slave: slave, name, physical, tx: Pending::default(), rx: Pending::default() })
    }

    /// Open the port of a board that already waits for a program.
    pub fn open_waiting(
        device: &Device,
        speed: libc::speed_t,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        let (master, slave, name) = pseudo()?;
        let physical = open_device_tty(Path::new(SYS), device, true, speed, &authorize)?;
        drop_input(&physical)?;
        Ok(Self { master, _slave: slave, name, physical, tx: Pending::default(), rx: Pending::default() })
    }

    /// Open the built-in USB of an ESP32 chip and restart it in upload mode. The hardware acts on the
    /// order in which the lines change: DTR alone selects the mode, RTS alone resets.
    pub fn open_usb_jtag(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let relay = Self::open_waiting(device, libc::B115200, &authorize)?;
        let (dtr, rts) = (libc::TIOCM_DTR, libc::TIOCM_RTS);
        for (line, asserted, pause) in [
            (rts, false, 0),
            (dtr, false, 100),
            (dtr, true, 100),
            (rts, true, 0),
            (dtr, false, 100),
            (rts, false, 0),
        ] {
            authorize()?;
            set_line(&relay.physical, line, asserted)?;
            std::thread::sleep(Duration::from_millis(pause));
        }
        Ok(relay)
    }

    pub fn physical(&self) -> &File {
        &self.physical
    }

    /// Open a physical tty exclusively and run the classic ESP32 EN/IO0
    /// download-mode reset sequence (IO0 low while EN pulses low -> high).
    pub fn open_esp32(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let (master, slave, name) = pseudo()?;
        let physical = open_device_tty(Path::new(SYS), device, true, libc::B115200, &authorize)?;
        let set_line = |line, asserted| set_line(&physical, line, asserted);
        // Classic esptool default-reset: DTR controls IO0, RTS controls EN (active low).
        set_line(libc::TIOCM_DTR, false)?;
        set_line(libc::TIOCM_RTS, true)?;
        std::thread::sleep(Duration::from_millis(100));
        authorize()?;
        set_line(libc::TIOCM_DTR, true)?;
        set_line(libc::TIOCM_RTS, false)?;
        std::thread::sleep(Duration::from_millis(50));
        set_line(libc::TIOCM_DTR, false)?;
        drop_input(&physical)?;
        Ok(Self { master, _slave: slave, name, physical, tx: Pending::default(), rx: Pending::default() })
    }

    /// Pulse EN (RTS) to reboot the ESP32 into the newly written application,
    /// then drain the ROM bootloader burst before the relay closes the tty.
    /// Closing a CP2102 bridge mid-burst can leave its USB RX FIFO latched so
    /// the next serial monitor session replays the trailing packet endlessly.
    pub fn esp32_hard_reset(&self) -> io::Result<()> {
        set_line(&self.physical, libc::TIOCM_DTR, false)?;
        set_line(&self.physical, libc::TIOCM_RTS, true)?;
        std::thread::sleep(Duration::from_millis(100));
        set_line(&self.physical, libc::TIOCM_RTS, false)?;
        self.drain_reset_burst(Duration::from_millis(600), Duration::from_millis(150));
        Ok(())
    }

    fn drain_reset_burst(&self, limit: Duration, quiet: Duration) {
        const MAX_BYTES: usize = 64 * 1024;
        let mut input = &self.physical;
        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + limit;
        let mut last_rx = None;
        let mut seen = 0usize;
        while Instant::now() < deadline && seen < MAX_BYTES {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    seen = seen.saturating_add(n);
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
    }

    #[cfg(test)]
    pub fn simulated(physical: File) -> Result<Self> {
        let (master, slave, name) = pseudo()?;
        Ok(Self { master, _slave: slave, name, physical, tx: Pending::default(), rx: Pending::default() })
    }

    pub fn mega_marker(&self, mut check: impl FnMut() -> Result<()>) -> Result<bool> {
        let mut input = &self.physical;
        let mut data = [0u8; 512];
        let mut size = 0;
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while size < data.len() && std::time::Instant::now() < end {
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

    pub fn pump(&mut self) -> io::Result<()> {
        self.tx.transfer(&self.master, &self.physical)?;
        self.rx.transfer(&self.physical, &self.master)
    }
}

// Forks in parallel tests can briefly inherit USB locks and PTY descriptors until exec,
// masking hangups or appearing as competing readers. Give these tests a
// process with no other test threads.
#[cfg(test)]
pub(in crate::desktop::ports) fn isolated_test_parent() -> Result<bool> {
    let thread = std::thread::current();
    let name = thread.name().ok_or("Missing test name")?;
    if std::env::var("SIFLUX_PORT_TEST").as_deref() == Ok(name) {
        return Ok(false);
    }
    let child = std::process::Command::new(std::env::current_exe()?)
        .env("SIFLUX_PORT_TEST", name)
        .args(["--exact", name])
        .output()?;
    assert!(child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"), "{child:?}");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relay_preserves_partial_writes_and_propagates_disconnects() -> io::Result<()> {
        let mut pending = Pending::default();
        let mut first = [0; 2];
        pending.transfer(&b"abcd"[..], &mut first[..])?;
        assert_eq!(&first, b"ab");
        let mut next = &b"ef"[..];
        let (mut blocked, _peer) = std::os::unix::net::UnixStream::pair()?;
        blocked.set_nonblocking(true)?;
        let full = (0..4096).try_for_each(|_| blocked.write_all(&[0; 4096]));
        assert_eq!(full.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        pending.transfer(&mut next, &mut blocked)?;
        assert_eq!(next, b"ef");
        let mut out = Vec::new();
        pending.transfer(&mut next, &mut out)?;
        pending.transfer(&mut next, &mut out)?;
        assert_eq!(out, b"cdef");
        assert!(pending.transfer(&mut next, &mut out).is_err());
        assert_eq!(pending.transfer(&b"x"[..], &mut [][..]).unwrap_err().kind(), io::ErrorKind::WriteZero);
        Ok(())
    }

    #[test]
    fn unlocked_holder_and_racing_open_are_rejected() -> Result<()> {
        if isolated_test_parent()? {
            return Ok(());
        }
        let (_master, holder, node) = pseudo()?;
        let rdev = holder.metadata()?.rdev();
        assert!(check_holders(rdev, None).unwrap_err().to_string().contains("in use"));
        let racing = tty(Path::new(&node))?;
        let err = claim_tty(&racing, rdev, || panic!("holder missed")).unwrap_err();
        assert!(err.to_string().contains("in use"));
        drop(racing);
        // Refusal must not leave the original holder under TIOCEXCL.
        drop(tty(Path::new(&node))?);
        drop(holder);
        let fresh = tty(Path::new(&node))?;
        claim_tty(&fresh, rdev, || Ok(()))?;
        assert_eq!(tty(Path::new(&node)).unwrap_err().raw_os_error(), Some(libc::EBUSY));
        Ok(())
    }

    #[test]
    fn exclusive_and_bidirectional_without_reopening() -> Result<()> {
        if isolated_test_parent()? {
            return Ok(());
        }
        let (mut board, physical, node) = pseudo()?;
        exclusive(&physical)?;
        assert_eq!(tty(Path::new(&node)).unwrap_err().raw_os_error(), Some(libc::EBUSY));
        let (master, slave, name) = pseudo()?;
        let mut tool = tty(Path::new(&name))?;
        let mut relay =
            Relay { master, _slave: slave, name, physical, tx: Pending::default(), rx: Pending::default() };
        for byte in [0, 0x11, 0x13, 0xff, b'\n'] {
            tool.write_all(&[byte])?;
            relay.pump()?;
            let mut got = [0];
            board.read_exact(&mut got)?;
            assert_eq!(got, [byte]);
            board.write_all(&[byte])?;
            relay.pump()?;
            tool.read_exact(&mut got)?;
            assert_eq!(got, [byte]);
        }
        board.write_all(b"SiFlux Mega 2560 D13 v1\r\n")?;
        assert!(relay.mega_marker(|| Ok(()))?);
        drop(board);
        assert!(relay.pump().is_err());
        Ok(())
    }

    #[test]
    fn drain_reset_burst_consumes_boot_output_and_stops_when_quiet() -> Result<()> {
        let (mut board, physical, _) = pseudo()?;
        let relay = Relay::simulated(physical)?;
        board.write_all(b"entry 0x400805b4\r\nESP32 ready\r\n")?;
        let started = Instant::now();
        relay.drain_reset_burst(Duration::from_millis(500), Duration::from_millis(40));
        assert!(started.elapsed() < Duration::from_millis(400), "should exit once the burst settles");
        let mut leftover = [0u8; 64];
        assert_eq!((&relay.physical).read(&mut leftover).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        Ok(())
    }
}
