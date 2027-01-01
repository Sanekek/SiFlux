//! Passive macOS USB serial inventory via IOKit and exclusive `/dev/cu.*` monitor transport.
//! Discovery never opens a serial device. Opening uses `flock`, `TIOCEXCL` and `IOSSIOSPEED`.
use super::{
    ENTRY_LIMIT, Inventory, OWN_SERIAL, PORT_LIMIT, Port, display_str,
    monitor::{OLD_INPUT, ReadStatus, WriteError, is_supported_baud},
    port_path,
};
use crate::{Result, platform};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::Path,
    ptr::null,
    thread,
    time::{Duration, Instant},
};

// `libc` does not expose these Darwin termios ioctls.
pub(super) const TIOCEXCL: libc::c_ulong = 0x2000_740d;
pub(super) const TIOCNXCL: libc::c_ulong = 0x2000_740e;
pub(super) const IOSSIOSPEED: libc::c_ulong = 0x8000_0000
    | ((std::mem::size_of::<libc::speed_t>() as libc::c_ulong) << 16)
    | ((b'T' as libc::c_ulong) << 8)
    | 2;

const K_IO_MAIN_PORT_DEFAULT: u32 = 0;
const KERN_SUCCESS: i32 = 0;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT64_TYPE: isize = 4;

type IoObject = u32;
type IoIterator = IoObject;
type IoRegistryEntry = IoObject;
type KernReturn = i32;
type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFMutableDictionaryRef = *mut c_void;
type CFTypeID = usize;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(
        main_port: u32,
        matching: CFMutableDictionaryRef,
        existing: *mut IoIterator,
    ) -> KernReturn;
    fn IOIteratorNext(iterator: IoIterator) -> IoObject;
    fn IOObjectRelease(object: IoObject) -> KernReturn;
    fn IOObjectGetClass(object: IoObject, class_name: *mut c_char) -> KernReturn;
    fn IORegistryEntryCreateCFProperty(
        entry: IoRegistryEntry,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
    fn IORegistryEntryGetParentEntry(
        entry: IoRegistryEntry,
        plane: *const c_char,
        parent: *mut IoRegistryEntry,
    ) -> KernReturn;
    fn IORegistryEntryGetRegistryEntryID(entry: IoRegistryEntry, entry_id: *mut u64) -> KernReturn;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external_representation: u8,
    ) -> CFStringRef;
    fn CFStringGetCString(the_string: CFStringRef, buffer: *mut c_char, buffer_size: isize, encoding: u32) -> u8;
    fn CFNumberGetTypeID() -> CFTypeID;
    fn CFNumberGetValue(number: CFTypeRef, the_type: isize, value_ptr: *mut c_void) -> u8;
}

struct OwnedIo(IoObject);
impl Drop for OwnedIo {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: `self.0` is an owned IOKit object reference.
            unsafe {
                IOObjectRelease(self.0);
            }
        }
    }
}

struct OwnedCf(CFTypeRef);
impl Drop for OwnedCf {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an owned CoreFoundation object reference.
            unsafe {
                CFRelease(self.0);
            }
        }
    }
}

/// Exclusive per-USB-device lock backed by a private lock file under the user's temporary folder.
/// Coordinates across both threads and separate SiFlux instances; dropping releases the lock.
pub(super) struct UsbLock(#[allow(dead_code, reason = "held for its drop")] File);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) port: Port,
    pub(super) location: String,
    pub(super) place: String,
    pub(super) usb_entry_id: u64,
    pub(super) tty_entry_id: u64,
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) entries: Vec<Entry>,
    pub(super) skipped: usize,
    pub(super) truncated: bool,
}

#[derive(Clone, Debug)]
pub(super) struct RawRecord {
    pub(super) callout: String,
    pub(super) vendor: i64,
    pub(super) product: i64,
    pub(super) driver: Option<String>,
    pub(super) serial: Option<String>,
    pub(super) location_id: Option<u32>,
    pub(super) usb_entry_id: u64,
    pub(super) tty_entry_id: u64,
}

pub(super) struct Device {
    pub(super) port: Port,
    pub(super) location: String,
    place: String,
    usb_entry_id: u64,
    tty_entry_id: u64,
}

impl Device {
    pub(super) fn identify(selected: &Port) -> Result<Self> {
        identify_in(&snapshot()?, selected)
    }

    pub(super) fn check(&self) -> Result<()> {
        let current = Self::identify(&self.port)?;
        if current.usb_entry_id != self.usb_entry_id
            || current.tty_entry_id != self.tty_entry_id
            || current.location != self.location
            || current.place != self.place
        {
            return Err("USB connection replaced. Review the board again.".into());
        }
        Ok(())
    }

    pub(super) fn is_unplugged(&self) -> bool {
        let Ok(snap) = snapshot() else { return true };
        !snap.entries.iter().any(|entry| {
            entry.port == self.port
                && entry.usb_entry_id == self.usb_entry_id
                && entry.tty_entry_id == self.tty_entry_id
                && entry.place == self.place
        })
    }

    pub(super) fn lock_usb(&self) -> Result<UsbLock> {
        acquire_lock(self.usb_entry_id)
    }

    pub(super) fn same_lock(&self, other: &Self) -> bool {
        self.usb_entry_id == other.usb_entry_id
    }

    /// The device that replaced this one on the same USB location, or `None` until complete.
    pub(super) fn successor(&self, expected: impl Fn(&Port) -> bool) -> Result<Option<Self>> {
        successor_in(&snapshot()?, self, expected)
    }
}

fn acquire_lock(usb_entry_id: u64) -> Result<UsbLock> {
    // Canonicalize temp_dir first because `/var` is a symlink to `/private/var` on macOS.
    let base =
        std::env::temp_dir().canonicalize().map_err(|_| "USB device busy or exclusive locking unavailable")?;
    let dir_path = base.join("siflux-usb-locks");
    if let Err(err) = platform::create_dir(&dir_path)
        && err.kind() != io::ErrorKind::AlreadyExists
    {
        return Err("USB device busy or exclusive locking unavailable".into());
    }
    let dir =
        platform::Dir::open_unlinked(&dir_path).map_err(|_| "USB device busy or exclusive locking unavailable")?;
    if !dir.is_private().unwrap_or(false) {
        return Err("USB lock directory is not private. Check your temporary folder permissions.".into());
    }
    let path = dir.join(format!("usb-{usb_entry_id:016x}.lock"));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "USB device busy or exclusive locking unavailable")?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("USB device busy or exclusive locking unavailable".into());
    }
    // SAFETY: `file` is a live file descriptor owned by this function.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("USB device busy or exclusive locking unavailable".into());
    }
    Ok(UsbLock(file))
}

pub(super) fn successor_in(
    snap: &Snapshot,
    device: &Device,
    expected: impl Fn(&Port) -> bool,
) -> Result<Option<Device>> {
    if snap.truncated || snap.skipped != 0 || device.location == "usb" {
        return Ok(None);
    }
    for entry in &snap.entries {
        if entry.location != device.location || entry.usb_entry_id == device.usb_entry_id {
            continue;
        }
        if !expected(&entry.port) {
            return Err(format!(
                "The board did not come back as expected: USB device {:04x}:{:04x} appeared on its port. Check the board and choose its port again.",
                entry.port.vendor, entry.port.product
            )
            .into());
        }
        return identify_in(snap, &entry.port).map(Some);
    }
    Ok(None)
}

pub(super) struct Stream {
    // Field order ensures the tty closes (after clearing TIOCEXCL) before releasing the USB lock.
    file: File,
    _lock: UsbLock,
    allow_tx: bool,
}

impl Drop for Stream {
    fn drop(&mut self) {
        // Clear TIOCEXCL before close so any pre-existing holder isn't left locked out.
        // SAFETY: `TIOCNXCL` takes no pointer argument and `self.file` is still open.
        let _ = unsafe { libc::ioctl(self.file.as_raw_fd(), TIOCNXCL) };
    }
}

impl Stream {
    pub(super) fn set_baud(&mut self, baud: u32, prev: u32) -> io::Result<()> {
        if let Err(err) = raw_at(&self.file, baud) {
            // `raw_at` may have switched termios to B9600 before IOSSIOSPEED failed; restore `prev`.
            let _ = raw_at(&self.file, prev);
            return Err(err);
        }
        Ok(())
    }

    pub(super) fn read(&mut self, buf: &mut [u8]) -> ReadStatus {
        match self.file.read(buf) {
            Ok(0) => ReadStatus::Closed("Serial connection closed".into()),
            Ok(n) => ReadStatus::Bytes(n),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => ReadStatus::Empty,
            Err(e) => ReadStatus::Closed(e.to_string()),
        }
    }

    pub(super) fn write(&mut self, bytes: &[u8], deadline: Instant) -> std::result::Result<usize, WriteError> {
        if !self.allow_tx {
            return Err(WriteError::Rejected("Sending is disabled for this read-only session.".into()));
        }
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

    pub(super) fn check_comm(&self) -> Result<()> {
        Ok(())
    }
}

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

pub(super) fn is_posix_baud(baud: u32) -> bool {
    matches!(
        baud,
        50 | 75
            | 110
            | 134
            | 150
            | 200
            | 300
            | 600
            | 1200
            | 1800
            | 2400
            | 4800
            | 9600
            | 19200
            | 38400
            | 57600
            | 115200
            | 230400
    )
}

pub(super) fn raw_at(file: &File, baud: u32) -> io::Result<()> {
    if !is_supported_baud(baud) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("Unknown baud rate {baud}")));
    }
    let fd = file.as_raw_fd();
    // SAFETY: `tcgetattr` initializes `t` before reading or mutating any field.
    unsafe {
        let mut settings = std::mem::MaybeUninit::<libc::termios>::uninit();
        check(libc::tcgetattr(fd, settings.as_mut_ptr()))?;
        let mut t = settings.assume_init();
        t.c_iflag &= !(libc::IGNBRK
            | libc::BRKINT
            | libc::PARMRK
            | libc::ISTRIP
            | libc::INLCR
            | libc::IGNCR
            | libc::ICRNL
            | libc::IXON);
        t.c_oflag &= !libc::OPOST;
        t.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ICANON | libc::ISIG | libc::IEXTEN);
        t.c_cflag &= !(libc::CSIZE | libc::PARENB | libc::CRTSCTS | libc::CSTOPB);
        t.c_cflag |= libc::CS8 | libc::CLOCAL | libc::CREAD;
        t.c_cc[libc::VMIN] = 1;
        t.c_cc[libc::VTIME] = 0;
        let posix_speed = if is_posix_baud(baud) { baud as libc::speed_t } else { libc::B9600 };
        check(libc::cfsetspeed(&mut t, posix_speed))?;
        // Always apply termios before IOSSIOSPEED so the driver keeps the custom rate.
        check(libc::tcsetattr(fd, libc::TCSANOW, &t))?;
        let speed = baud as libc::speed_t;
        if libc::ioctl(fd, IOSSIOSPEED, &speed) < 0 {
            let err = io::Error::last_os_error();
            // Only tolerate ENOTTY (e.g. PTYs in tests) when `tcsetattr` already applied `baud`.
            if !(err.raw_os_error() == Some(libc::ENOTTY) && is_posix_baud(baud)) {
                return Err(err);
            }
        }
        Ok(())
    }
}

pub(super) fn exclusive(file: &File) -> Result<()> {
    file.try_lock().map_err(|_| "Serial port in use. Close other monitors.")?;
    // SAFETY: `TIOCEXCL` takes no pointer argument and `file` is open.
    check(unsafe { libc::ioctl(file.as_raw_fd(), TIOCEXCL) })?;
    Ok(())
}

pub(super) fn drop_old_input(port: &Port, file: &File) -> io::Result<()> {
    let is_cdc = port.driver.as_deref().is_some_and(|driver| {
        driver == "AppleUSBACMData" || driver == "cdc_acm" || driver.starts_with("IOUSBHostCDC")
    });
    if !is_cdc {
        thread::sleep(OLD_INPUT);
        // SAFETY: `file` is an open terminal descriptor.
        check(unsafe { libc::tcflush(file.as_raw_fd(), libc::TCIFLUSH) })?;
    }
    Ok(())
}

pub(super) fn open_tty(device: &Device, baud: u32, authorize: &dyn Fn() -> Result<()>) -> Result<File> {
    open_inner(device, true, baud, authorize)
}

fn open_inner(device: &Device, write: bool, baud: u32, authorize: &dyn Fn() -> Result<()>) -> Result<File> {
    if !is_supported_baud(baud) {
        return Err(format!("Unsupported baud rate {baud}. Choose a standard rate such as 9600 or 115200.").into());
    }
    authorize()?;
    let path = Path::new("/dev").join(&device.port.tty);
    let meta = path.symlink_metadata()?;
    if !meta.file_type().is_char_device() {
        return Err("Serial node is not a character device".into());
    }
    let file = match File::options()
        .read(true)
        .write(write)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW)
        .open(&path)
    {
        Ok(file) => file,
        Err(err) if err.raw_os_error() == Some(libc::EBUSY) => {
            return Err("Serial port in use. Close other monitors.".into());
        }
        Err(err) => return Err(err.into()),
    };
    let current = file.metadata()?;
    if !current.file_type().is_char_device()
        || (meta.dev(), meta.ino(), meta.rdev()) != (current.dev(), current.ino(), current.rdev())
    {
        return Err("Serial node changed during open".into());
    }
    exclusive(&file)?;
    if let Err(err) = authorize() {
        // SAFETY: `TIOCNXCL` takes no pointer argument and `file` is live.
        let _ = unsafe { libc::ioctl(file.as_raw_fd(), TIOCNXCL) };
        return Err(err);
    }
    if let Err(err) = raw_at(&file, baud) {
        let _ = unsafe { libc::ioctl(file.as_raw_fd(), TIOCNXCL) };
        return Err(err.into());
    }
    Ok(file)
}

pub(super) fn open(
    device: &Device,
    write: bool,
    baud: u32,
    lock: UsbLock,
    authorize: &dyn Fn() -> Result<()>,
) -> Result<Stream> {
    let file = open_inner(device, write, baud, authorize)?;
    if let Err(err) = drop_old_input(&device.port, &file) {
        let _ = unsafe { libc::ioctl(file.as_raw_fd(), TIOCNXCL) };
        return Err(err.into());
    }
    Ok(Stream { file, _lock: lock, allow_tx: write })
}

pub(super) fn discover() -> Result<Inventory> {
    let snap = snapshot()?;
    Ok(Inventory {
        ports: snap.entries.into_iter().map(|entry| entry.port).collect(),
        skipped: snap.skipped,
        truncated: snap.truncated,
    })
}

pub(super) fn attachment(port: &Port) -> Option<String> {
    let snap = snapshot().ok()?;
    snap.entries.into_iter().find(|entry| entry.port == *port).map(|entry| entry.place)
}

pub(super) fn identify_in(snap: &Snapshot, selected: &Port) -> Result<Device> {
    if snap.truncated || snap.skipped != 0 || selected.driver.is_none() {
        return Err("The list of USB ports is incomplete. Refresh it and choose the port again.".into());
    }
    let Some(entry) = snap.entries.iter().find(|entry| entry.port == *selected) else {
        let label = port_path(&selected.tty);
        return Err(if snap.entries.iter().any(|entry| entry.port.tty == selected.tty) {
            format!("A board was connected to {label} after you chose it. Check which one it is and choose its port again.")
        } else {
            format!("No board is on {label} any more. Connect it and choose its port again.")
        }
        .into());
    };
    if snap.entries.iter().any(|other| {
        other.port.tty != selected.tty
            && other.port.vendor == selected.vendor
            && other.port.product == selected.product
            && (other.port.serial.is_none() || selected.serial.is_none() || other.port.serial == selected.serial)
    }) {
        return Err("Indistinguishable USB bridges. Disconnect other matching devices and refresh.".into());
    }
    Ok(Device {
        port: entry.port.clone(),
        location: entry.location.clone(),
        place: entry.place.clone(),
        usb_entry_id: entry.usb_entry_id,
        tty_entry_id: entry.tty_entry_id,
    })
}

pub(super) fn parse_callout_tty(callout: &str) -> Option<String> {
    let name = callout.strip_prefix("/dev/")?;
    if !name.starts_with("cu.") || name.len() <= 3 || name.contains('/') {
        return None;
    }
    display_str(name)
}

pub(super) fn build_snapshot(records: Vec<RawRecord>, truncated_scan: bool) -> Snapshot {
    let mut snap = Snapshot { truncated: truncated_scan, ..Default::default() };
    let mut entries = Vec::new();
    for record in records {
        let Some(tty) = parse_callout_tty(&record.callout) else {
            snap.skipped += 1;
            continue;
        };
        let (Ok(vendor), Ok(product)) = (u16::try_from(record.vendor), u16::try_from(record.product)) else {
            snap.skipped += 1;
            continue;
        };
        let driver = record.driver.as_deref().and_then(display_str);
        let serial = record.serial.as_deref().and_then(display_str);
        let location = record.location_id.map_or_else(|| "usb".to_owned(), |id| format!("{id:08x}"));
        let place = format!("{location}:{:x}", record.usb_entry_id);
        let connection =
            if serial.as_ref().is_some_and(|s| s.len() >= OWN_SERIAL) { None } else { Some(place.clone()) };
        entries.push(Entry {
            port: Port { tty, vendor, product, driver, serial, connection },
            location,
            place,
            usb_entry_id: record.usb_entry_id,
            tty_entry_id: record.tty_entry_id,
        });
    }
    entries.sort_by(|a, b| a.port.tty.cmp(&b.port.tty));
    if entries.len() > PORT_LIMIT {
        snap.truncated = true;
        entries.truncate(PORT_LIMIT);
    }
    snap.entries = entries;
    snap
}

fn snapshot() -> Result<Snapshot> {
    let service_name = CString::new("IOSerialBSDClient")?;
    // SAFETY: `IOServiceMatching` returns a dictionary consumed by `IOServiceGetMatchingServices`.
    let matching = unsafe { IOServiceMatching(service_name.as_ptr()) };
    if matching.is_null() {
        return Err("Could not query macOS serial devices".into());
    }
    let mut iterator: IoIterator = 0;
    let rc = unsafe { IOServiceGetMatchingServices(K_IO_MAIN_PORT_DEFAULT, matching, &mut iterator) };
    if rc != KERN_SUCCESS {
        return Err(format!("IOKit serial query failed (0x{rc:x})").into());
    }
    let _iter_guard = OwnedIo(iterator);
    let mut records = Vec::new();
    let mut skipped = 0usize;
    let mut truncated = false;
    for index in 0..=ENTRY_LIMIT {
        // SAFETY: `iterator` is a live IOKit iterator.
        let service = unsafe { IOIteratorNext(iterator) };
        if service == 0 {
            break;
        }
        if index == ENTRY_LIMIT {
            unsafe {
                IOObjectRelease(service);
            }
            truncated = true;
            break;
        }
        let service = OwnedIo(service);
        let Some((usb_entry, driver)) = find_usb_ancestor(service.0) else { continue };
        let Some(callout) = read_cf_string(service.0, "IOCalloutDevice") else {
            skipped += 1;
            continue;
        };
        let (Some(vendor), Some(product), Some(usb_entry_id), Some(tty_entry_id)) = (
            read_cf_i64(usb_entry.0, "idVendor"),
            read_cf_i64(usb_entry.0, "idProduct"),
            entry_id(usb_entry.0),
            entry_id(service.0),
        ) else {
            skipped += 1;
            continue;
        };
        let serial = read_cf_string(usb_entry.0, "USB Serial Number");
        let location_id = read_cf_i64(usb_entry.0, "locationID")
            .and_then(|v| u32::try_from(v).ok().or_else(|| i32::try_from(v).ok().map(|n| n as u32)));
        records.push(RawRecord {
            callout,
            vendor,
            product,
            driver,
            serial,
            location_id,
            usb_entry_id,
            tty_entry_id,
        });
    }
    let mut snap = build_snapshot(records, truncated);
    snap.skipped += skipped;
    Ok(snap)
}

fn find_usb_ancestor(start: IoRegistryEntry) -> Option<(OwnedIo, Option<String>)> {
    let plane = c"IOService".as_ptr();
    let mut chain: Vec<OwnedIo> = Vec::with_capacity(16);
    let mut driver = None;
    let mut fallback = None;
    for hop in 0..16 {
        let current = chain.last().map_or(start, |owned| owned.0);
        let mut parent: IoRegistryEntry = 0;
        // SAFETY: `current` is a live registry entry and `plane` is static NUL-terminated ASCII.
        if unsafe { IORegistryEntryGetParentEntry(current, plane, &mut parent) } != KERN_SUCCESS || parent == 0 {
            break;
        }
        let parent = OwnedIo(parent);
        let class = read_io_class(parent.0);
        if hop == 0 {
            driver.clone_from(&class);
        }
        let has_ids = read_cf_i64(parent.0, "idVendor").is_some() && read_cf_i64(parent.0, "idProduct").is_some();
        if has_ids {
            // IOUSBHostInterface carries idVendor/idProduct too; keep walking up to the device node for serial.
            if matches!(class.as_deref(), Some("IOUSBHostDevice" | "IOUSBDevice")) {
                return Some((parent, driver));
            }
            if fallback.is_none() {
                fallback = Some(chain.len());
            }
        }
        chain.push(parent);
    }
    fallback.map(|index| (chain.swap_remove(index), driver))
}

fn read_io_class(obj: IoObject) -> Option<String> {
    let mut buf = [0 as c_char; 128];
    // SAFETY: `buf` is zero-initialized and 128 bytes long (`io_name_t`).
    if unsafe { IOObjectGetClass(obj, buf.as_mut_ptr()) } != KERN_SUCCESS {
        return None;
    }
    // SAFETY: `IOObjectGetClass` writes a NUL-terminated string within `buf`.
    let text = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().ok()?;
    display_str(text)
}

fn entry_id(entry: IoRegistryEntry) -> Option<u64> {
    let mut id = 0u64;
    // SAFETY: `entry` is a live registry entry.
    (unsafe { IORegistryEntryGetRegistryEntryID(entry, &mut id) } == KERN_SUCCESS).then_some(id)
}

fn make_cf_string(text: &str) -> Option<OwnedCf> {
    // SAFETY: `text` bytes are valid UTF-8 and copied by CoreFoundation.
    let s = unsafe {
        CFStringCreateWithBytes(null(), text.as_ptr(), text.len() as isize, K_CF_STRING_ENCODING_UTF8, 0)
    };
    (!s.is_null()).then_some(OwnedCf(s))
}

fn read_cf_string(entry: IoRegistryEntry, key: &str) -> Option<String> {
    let key = make_cf_string(key)?;
    // SAFETY: `entry` and `key.0` are valid; caller owns the returned CF object.
    let value = unsafe { IORegistryEntryCreateCFProperty(entry, key.0, null(), 0) };
    if value.is_null() {
        return None;
    }
    let value = OwnedCf(value);
    // SAFETY: verify the returned object really is a CFString before calling CFStringGetCString.
    if unsafe { CFGetTypeID(value.0) != CFStringGetTypeID() } {
        return None;
    }
    let mut buf = [0 as c_char; 256];
    let ok =
        unsafe { CFStringGetCString(value.0, buf.as_mut_ptr(), buf.len() as isize, K_CF_STRING_ENCODING_UTF8) };
    if ok == 0 {
        return None;
    }
    // SAFETY: `CFStringGetCString` writes a NUL-terminated UTF-8 string into `buf`.
    let text = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().ok()?;
    display_str(text)
}

fn read_cf_i64(entry: IoRegistryEntry, key: &str) -> Option<i64> {
    let key = make_cf_string(key)?;
    // SAFETY: `entry` and `key.0` are valid; caller owns the returned CF object.
    let value = unsafe { IORegistryEntryCreateCFProperty(entry, key.0, null(), 0) };
    if value.is_null() {
        return None;
    }
    let value = OwnedCf(value);
    // SAFETY: verify the returned object really is a CFNumber before reading its value.
    if unsafe { CFGetTypeID(value.0) != CFNumberGetTypeID() } {
        return None;
    }
    let mut out = 0i64;
    let ok = unsafe { CFNumberGetValue(value.0, K_CF_NUMBER_SINT64_TYPE, (&mut out as *mut i64).cast()) };
    (ok != 0).then_some(out)
}

#[cfg(test)]
mod tests;
