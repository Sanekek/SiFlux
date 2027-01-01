//! Passive Windows USB serial inventory via SetupAPI and exclusive COM monitor transport.
//! Discovery never opens a COM port. Opening uses `dwShareMode = 0` and a per-USB-device lock file.
use super::{
    ENTRY_LIMIT, Inventory, OWN_SERIAL, PORT_LIMIT, Port, display_str,
    monitor::{OLD_INPUT, ReadStatus, WRITE_TIMEOUT, WriteError, is_supported_baud},
    port_path,
};
use crate::{Result, platform};
use ring::digest::{SHA256, digest};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
    thread,
    time::Instant,
};
use windows_sys::Win32::{
    Devices::{
        Communication::{
            COMMTIMEOUTS, COMSTAT, ClearCommError, DCB, GetCommState, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR,
            PurgeComm, SetCommState, SetCommTimeouts, SetupComm,
        },
        DeviceAndDriverInstallation::{
            CM_Get_DevNode_PropertyW, CM_Get_Device_IDW, CM_Get_Parent, CR_SUCCESS, DICS_FLAG_GLOBAL,
            DIGCF_PRESENT, DIREG_DEV, GUID_DEVCLASS_PORTS, HDEVINFO, MAX_DEVICE_ID_LEN, SP_DEVINFO_DATA,
            SPDRP_LOCATION_INFORMATION, SPDRP_SERVICE, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
            SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW,
            SetupDiGetDeviceRegistryPropertyW, SetupDiOpenDevRegKey,
        },
        Properties::{
            DEVPKEY_Device_LastArrivalDate, DEVPKEY_Device_LocationInfo, DEVPKEY_Device_LocationPaths,
            DEVPROP_TYPE_FILETIME, DEVPROP_TYPE_STRING, DEVPROP_TYPE_STRING_LIST, DEVPROPTYPE,
        },
    },
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, ERROR_SHARING_VIOLATION,
        GENERIC_READ, GENERIC_WRITE, GetLastError, INVALID_HANDLE_VALUE,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_DELETE_ON_CLOSE, OPEN_EXISTING, ReadFile, WriteFile,
    },
    System::Registry::{HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegQueryValueExW},
};

/// `fBinary = 1` (bit 0), `fDtrControl = DTR_CONTROL_ENABLE` (bit 4), `fRtsControl = RTS_CONTROL_ENABLE` (bit 12).
/// Keeps Uno/Nano/Mega resetting normally, satisfies `while (!Serial)` on native USB boards, and keeps
/// ESP32 CP2102/CH340 auto-reset transistors in run state (`EN=1, IO0=1`).
pub(super) const DCB_RAW_BITS: u32 = (1 << 0) | (1 << 4) | (1 << 12);
/// `fBinary = 1` only, leaving DTR and RTS disabled for callers that drive the reset pulse explicitly.
pub(super) const DCB_BINARY_ONLY: u32 = 1 << 0;

struct DevInfoSet(HDEVINFO);
impl Drop for DevInfoSet {
    fn drop(&mut self) {
        // SAFETY: `self.0` was returned by a successful `SetupDiGetClassDevsW`.
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

struct RegKey(HKEY);
impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid key returned by `SetupDiOpenDevRegKey`.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

/// Exclusive cross-process, `Send + Sync` per-USB-device lock file.
/// Windows closes the handle, releases sharing, and deletes the file even on `TerminateProcess`.
pub(super) struct UsbLock(#[allow(dead_code, reason = "held for its drop")] File);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) port: Port,
    pub(super) usb_id: String,
    pub(super) location: String,
    pub(super) physical: Option<String>,
    pub(super) place: String,
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) entries: Vec<Entry>,
    pub(super) skipped: usize,
    pub(super) truncated: bool,
}

#[derive(Clone, Debug)]
pub(super) struct RawRecord {
    pub(super) port_name: String,
    pub(super) usb_instance_id: String,
    pub(super) driver: Option<String>,
    pub(super) location: Option<String>,
    pub(super) path: Option<String>,
    pub(super) arrival: Option<String>,
    pub(super) devinst: u32,
}

pub(super) struct Device {
    pub(super) port: Port,
    pub(super) location: String,
    usb_id: String,
    physical: Option<String>,
    place: String,
}

impl Device {
    pub(super) fn identify(selected: &Port) -> Result<Self> {
        identify_in(&snapshot()?, selected)
    }

    pub(super) fn check(&self) -> Result<()> {
        let current = Self::identify(&self.port)?;
        if current.usb_id != self.usb_id || current.location != self.location || current.place != self.place {
            return Err("USB connection replaced. Review the board again.".into());
        }
        Ok(())
    }

    pub(super) fn is_unplugged(&self) -> bool {
        let Ok(snap) = snapshot() else { return true };
        !snap.entries.iter().any(|entry| {
            entry.port == self.port
                && entry.usb_id == self.usb_id
                && entry.location == self.location
                && entry.place == self.place
        })
    }

    pub(super) fn lock_usb(&self) -> Result<UsbLock> {
        acquire_lock(&self.usb_id)
    }

    pub(super) fn same_lock(&self, other: &Self) -> bool {
        self.usb_id == other.usb_id
    }

    /// The device that replaced this one on the same physical USB port, or `None` until complete.
    pub(super) fn successor(&self, expected: impl Fn(&Port) -> bool) -> Result<Option<Self>> {
        successor_in(&snapshot()?, self, expected)
    }
}

pub(super) fn lock_file_name(usb_id: &str) -> String {
    let hash = digest(&SHA256, usb_id.to_ascii_lowercase().as_bytes());
    let mut name = String::from("usb-");
    for byte in hash.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(".lock");
    name
}

fn acquire_lock(usb_id: &str) -> Result<UsbLock> {
    let dir_path = std::env::temp_dir().join("siflux-usb-locks");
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
    let path = dir.join(lock_file_name(usb_id));
    match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
    {
        Ok(file) => Ok(UsbLock(file)),
        Err(err)
            if matches!(
                err.raw_os_error().map(|code| code as u32),
                Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED)
            ) =>
        {
            Err("USB device busy or exclusive locking unavailable".into())
        }
        Err(_) => Err("USB device busy or exclusive locking unavailable".into()),
    }
}

pub(super) struct Stream {
    // Field order ensures the COM handle closes before releasing the USB mutex.
    handle: OwnedHandle,
    _lock: UsbLock,
    allow_tx: bool,
}

impl Stream {
    pub(super) fn set_baud(&mut self, baud: u32, _prev: u32) -> io::Result<()> {
        if !is_supported_baud(baud) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("Unknown baud rate {baud}")));
        }
        let mut dcb = DCB { DCBlength: std::mem::size_of::<DCB>() as u32, ..Default::default() };
        // SAFETY: `self.handle` is a live COM handle and `dcb.DCBlength` is initialized.
        check_bool(unsafe { GetCommState(self.handle.as_raw_handle(), &mut dcb) })?;
        dcb.BaudRate = baud;
        // Preserve DTR/RTS control bits so changing baud never resets the board.
        // SAFETY: `dcb` came from `GetCommState` and only `BaudRate` changed.
        check_bool(unsafe { SetCommState(self.handle.as_raw_handle(), &dcb) })
    }

    pub(super) fn read(&mut self, buf: &mut [u8]) -> ReadStatus {
        let len = buf.len().min(u32::MAX as usize) as u32;
        let mut read = 0u32;
        // SAFETY: `self.handle` is open and `buf` is valid for `len` bytes.
        let ok = unsafe { ReadFile(self.handle.as_raw_handle(), buf.as_mut_ptr(), len, &mut read, null_mut()) };
        if ok == 0 {
            return ReadStatus::Closed(io::Error::last_os_error().to_string());
        }
        // With ReadIntervalTimeout = MAXDWORD and zero total timeouts, 0 bytes means empty, not EOF.
        if read == 0 { ReadStatus::Empty } else { ReadStatus::Bytes(read as usize) }
    }

    pub(super) fn write(&mut self, bytes: &[u8], _deadline: Instant) -> std::result::Result<usize, WriteError> {
        if !self.allow_tx {
            return Err(WriteError::Rejected("Sending is disabled for this read-only session.".into()));
        }
        let mut written = 0u32;
        let len = bytes.len().min(u32::MAX as usize) as u32;
        // SAFETY: `self.handle` is open and `bytes` is valid for `len` bytes.
        let ok = unsafe { WriteFile(self.handle.as_raw_handle(), bytes.as_ptr(), len, &mut written, null_mut()) };
        if ok == 0 {
            let err = io::Error::last_os_error();
            return Err(WriteError::Uncertain(format!(
                "Sent {written} of {} bytes before error: {err}. Check the board; no automatic retry.",
                bytes.len()
            )));
        }
        if written as usize != bytes.len() {
            return Err(WriteError::Uncertain(format!(
                "Sent {written} of {} bytes before timeout. Check the board; no automatic retry.",
                bytes.len()
            )));
        }
        Ok(written as usize)
    }

    pub(super) fn check_comm(&self) -> Result<()> {
        let mut errors = 0u32;
        let mut stat = COMSTAT::default();
        // SAFETY: `self.handle` is a live COM handle and output pointers are valid.
        let ok = unsafe { ClearCommError(self.handle.as_raw_handle(), &mut errors, &mut stat) };
        if ok == 0 {
            return Err(format!("Serial connection lost: {}", io::Error::last_os_error()).into());
        }
        Ok(())
    }
}

pub(super) fn open_upload_handle(
    device: &Device,
    baud: u32,
    dtr_rts: bool,
    authorize: &dyn Fn() -> Result<()>,
) -> Result<OwnedHandle> {
    open_handle(device, baud, dtr_rts, authorize)
}

fn open_handle(
    device: &Device,
    baud: u32,
    dtr_rts: bool,
    authorize: &dyn Fn() -> Result<()>,
) -> Result<OwnedHandle> {
    if !is_supported_baud(baud) {
        return Err(format!("Unsupported baud rate {baud}. Choose a standard rate such as 9600 or 115200.").into());
    }
    authorize()?;
    let path = wide_str(&format!(r"\\.\{}", device.port.tty));
    // Windows USB-UART drivers (CH341SER, silabser, FTSER2K) can reject SetCommState/PurgeComm
    // on read-only handles. TX remains strictly gated by `allow_tx` in `monitor.rs` and `Stream::write`.
    let access = GENERIC_READ | GENERIC_WRITE;
    // `dwShareMode = 0` enforces exclusive access in the Windows kernel.
    // SAFETY: `path` is NUL-terminated UTF-16; no template or security descriptor is passed.
    let raw =
        unsafe { CreateFileW(path.as_ptr(), access, 0, null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, null_mut()) };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        let code = unsafe { GetLastError() };
        if code == ERROR_ACCESS_DENIED || code == ERROR_SHARING_VIOLATION {
            return Err("Serial port in use. Close other monitors.".into());
        }
        return Err(io::Error::from_raw_os_error(code as i32).into());
    }
    // SAFETY: `raw` is a newly created valid handle exclusively owned here.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    authorize()?;
    // Best effort: some virtual USB serial drivers reject larger buffer hints.
    unsafe {
        SetupComm(handle.as_raw_handle(), 65_536, 65_536);
    }
    let mut dcb = DCB { DCBlength: std::mem::size_of::<DCB>() as u32, ..Default::default() };
    check_bool(unsafe { GetCommState(handle.as_raw_handle(), &mut dcb) })?;
    apply_raw_dcb_bits(&mut dcb, baud, if dtr_rts { DCB_RAW_BITS } else { DCB_BINARY_ONLY });
    check_bool(unsafe { SetCommState(handle.as_raw_handle(), &dcb) })?;
    let timeouts = raw_timeouts();
    check_bool(unsafe { SetCommTimeouts(handle.as_raw_handle(), &timeouts) })?;
    Ok(handle)
}

pub(super) fn open(
    device: &Device,
    write: bool,
    baud: u32,
    lock: UsbLock,
    authorize: &dyn Fn() -> Result<()>,
) -> Result<Stream> {
    let handle = open_handle(device, baud, true, authorize)?;
    if !is_cdc_driver(device.port.driver.as_deref()) {
        thread::sleep(OLD_INPUT);
        // SAFETY: `handle` is a live COM handle.
        unsafe {
            PurgeComm(handle.as_raw_handle(), PURGE_RXCLEAR);
        }
    }
    Ok(Stream { handle, _lock: lock, allow_tx: write })
}

#[cfg(test)]
pub(super) fn apply_raw_dcb(dcb: &mut DCB, baud: u32) {
    apply_raw_dcb_bits(dcb, baud, DCB_RAW_BITS);
}

fn apply_raw_dcb_bits(dcb: &mut DCB, baud: u32, bits: u32) {
    dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
    dcb.BaudRate = baud;
    dcb.ByteSize = 8;
    dcb.Parity = NOPARITY;
    dcb.StopBits = ONESTOPBIT;
    dcb._bitfield = bits;
}

pub(super) fn raw_timeouts() -> COMMTIMEOUTS {
    COMMTIMEOUTS {
        ReadIntervalTimeout: u32::MAX,
        ReadTotalTimeoutMultiplier: 0,
        ReadTotalTimeoutConstant: 0,
        WriteTotalTimeoutMultiplier: 0,
        WriteTotalTimeoutConstant: WRITE_TIMEOUT.as_millis() as u32,
    }
}

fn is_cdc_driver(driver: Option<&str>) -> bool {
    driver.is_some_and(|name| name.eq_ignore_ascii_case("usbser"))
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
        usb_id: entry.usb_id.clone(),
        physical: entry.physical.clone(),
        place: entry.place.clone(),
    })
}

pub(super) fn successor_in(
    snap: &Snapshot,
    device: &Device,
    expected: impl Fn(&Port) -> bool,
) -> Result<Option<Device>> {
    if snap.truncated || snap.skipped != 0 {
        return Ok(None);
    }
    let Some(physical) = &device.physical else {
        return Ok(None);
    };
    for entry in &snap.entries {
        if entry.physical.as_deref() != Some(physical.as_str()) || entry.place == device.place {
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

pub(super) fn parse_com_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('\0');
    let digits = trimmed.strip_prefix("COM").or_else(|| trimmed.strip_prefix("com"))?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u32 = digits.parse().ok()?;
    (number >= 1).then(|| format!("COM{number}"))
}

fn com_sort_key(tty: &str) -> u32 {
    tty.strip_prefix("COM").and_then(|d| d.parse().ok()).unwrap_or(u32::MAX)
}

fn parse_hex4(text: &str) -> Option<u16> {
    (text.len() == 4 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u16::from_str_radix(text, 16).ok())
        .flatten()
}

pub(super) enum ParsedUsb {
    Usb { vendor: u16, product: u16, serial: Option<String> },
    Invalid,
    NonUsb,
}

/// Parses `USB\VID_xxxx&PID_xxxx\...` or `FTDIBUS\VID_xxxx+PID_xxxx+...`.
pub(super) fn parse_usb_identity(instance_id: &str) -> ParsedUsb {
    let upper = instance_id.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("USB\\") {
        let Some(rest_upper) = rest.split('\\').next() else { return ParsedUsb::Invalid };
        let Some((vendor, product)) = parse_vid_pid(rest_upper, '&') else {
            return ParsedUsb::Invalid;
        };
        let mut parts = instance_id[4..].split('\\');
        let _ = parts.next();
        // Windows synthesizes instance segments containing '&' when a device lacks a unique serial.
        let serial = parts.next().filter(|seg| !seg.contains('&')).and_then(display_str);
        return ParsedUsb::Usb { vendor, product, serial };
    }
    if let Some(rest) = upper.strip_prefix("FTDIBUS\\") {
        let Some(seg) = instance_id[8..].split('\\').next() else { return ParsedUsb::Invalid };
        let Some(seg_upper) = rest.split('\\').next() else { return ParsedUsb::Invalid };
        let Some((vendor, product)) = parse_vid_pid(seg_upper, '+') else {
            return ParsedUsb::Invalid;
        };
        let mut fields = seg.split('+');
        let _vid = fields.next();
        let _pid = fields.next();
        // Keep the full segment so multi-channel FTDI devices (FT2232/FT4232) stay distinct.
        let serial = fields.next().filter(|s| !s.is_empty() && !s.contains('&')).and_then(display_str);
        return ParsedUsb::Usb { vendor, product, serial };
    }
    ParsedUsb::NonUsb
}

fn parse_vid_pid(segment: &str, sep: char) -> Option<(u16, u16)> {
    let mut vendor = None;
    let mut product = None;
    for part in segment.split(sep) {
        if let Some(val) = part.strip_prefix("VID_") {
            vendor = parse_hex4(val);
        } else if let Some(val) = part.strip_prefix("PID_") {
            product = parse_hex4(val);
        }
    }
    Some((vendor?, product?))
}

pub(super) fn build_snapshot(records: Vec<RawRecord>, truncated_scan: bool) -> Snapshot {
    let mut snap = Snapshot { truncated: truncated_scan, ..Default::default() };
    let mut entries = Vec::new();
    for record in records {
        let Some(tty) = parse_com_name(&record.port_name) else { continue };
        let (vendor, product, serial) = match parse_usb_identity(&record.usb_instance_id) {
            ParsedUsb::Usb { vendor, product, serial } => (vendor, product, serial),
            ParsedUsb::Invalid => {
                snap.skipped += 1;
                continue;
            }
            ParsedUsb::NonUsb => continue,
        };
        let driver = record.driver.as_deref().and_then(display_str);
        let location = record
            .location
            .as_deref()
            .and_then(display_str)
            .or_else(|| record.path.as_deref().and_then(display_str))
            .or_else(|| display_str(&record.usb_instance_id))
            .unwrap_or_else(|| tty.clone());
        let physical = record
            .path
            .as_deref()
            .and_then(display_str)
            .or_else(|| record.location.as_deref().and_then(display_str))
            .map(|s| s.replace(':', "_"));
        let token = record.arrival.unwrap_or_else(|| format!("inst{}", record.devinst));
        let place = format!("{}:{token}", physical.as_deref().unwrap_or("usb"));
        let connection =
            if serial.as_ref().is_some_and(|s| s.len() >= OWN_SERIAL) { None } else { Some(place.clone()) };
        entries.push(Entry {
            port: Port { tty, vendor, product, driver, serial, connection },
            usb_id: record.usb_instance_id.to_ascii_lowercase(),
            location,
            physical,
            place,
        });
    }
    entries.sort_by_key(|entry| (com_sort_key(&entry.port.tty), entry.port.tty.clone()));
    if entries.len() > PORT_LIMIT {
        snap.truncated = true;
        entries.truncate(PORT_LIMIT);
    }
    snap.entries = entries;
    snap
}

fn snapshot() -> Result<Snapshot> {
    // SAFETY: `GUID_DEVCLASS_PORTS` is a constant GUID; `DIGCF_PRESENT` lists currently attached devices.
    let raw_set = unsafe { SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, null(), null_mut(), DIGCF_PRESENT) };
    if raw_set == INVALID_HANDLE_VALUE as isize || raw_set == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let set = DevInfoSet(raw_set);
    let mut records = Vec::new();
    let mut skipped = 0usize;
    let mut truncated = false;
    for index in 0..=ENTRY_LIMIT {
        if index == ENTRY_LIMIT {
            truncated = true;
            break;
        }
        let mut info =
            SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        // SAFETY: `set.0` is live and `info.cbSize` is initialized.
        let ok = unsafe { SetupDiEnumDeviceInfo(set.0, index as u32, &mut info) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_NO_MORE_ITEMS {
                break;
            }
            return Err(io::Error::from_raw_os_error(err as i32).into());
        }
        let Some(port_instance_id) = read_instance_id(set.0, &info) else {
            // Ignore non-USB ports (virtual COM, Bluetooth, LPT) that have no USB ancestor.
            if resolve_usb_ancestor(info.DevInst, "").0.is_some() {
                skipped += 1;
            }
            continue;
        };
        let (usb_devinst, usb_instance_id) = resolve_usb_ancestor(info.DevInst, &port_instance_id);
        let Some(port_name) = read_port_name(set.0, &info) else {
            let upper = usb_instance_id.to_ascii_uppercase();
            if upper.starts_with("USB\\") || upper.starts_with("FTDIBUS\\") {
                skipped += 1;
            }
            continue;
        };
        let driver = read_registry_property(set.0, &info, SPDRP_SERVICE);
        let location = usb_devinst
            .and_then(|dn| read_devnode_string(dn, &DEVPKEY_Device_LocationInfo))
            .or_else(|| read_registry_property(set.0, &info, SPDRP_LOCATION_INFORMATION))
            .or_else(|| {
                usb_devinst.and_then(|dn| read_devnode_string_list_first(dn, &DEVPKEY_Device_LocationPaths))
            });
        let path = usb_devinst
            .and_then(|dn| read_devnode_string_list_first(dn, &DEVPKEY_Device_LocationPaths))
            .or_else(|| read_device_string_list_first(set.0, &info, &DEVPKEY_Device_LocationPaths));
        let usb_arrival = usb_devinst.and_then(|dn| read_devnode_filetime(dn, &DEVPKEY_Device_LastArrivalDate));
        let port_arrival = read_device_filetime(set.0, &info, &DEVPKEY_Device_LastArrivalDate);
        let arrival = match (usb_arrival, port_arrival) {
            (Some(a), Some(b)) => Some(format!("{a}:{b}")),
            (Some(a), None) | (None, Some(a)) => Some(a.to_string()),
            (None, None) => None,
        };
        records.push(RawRecord {
            port_name,
            usb_instance_id,
            driver,
            location,
            path,
            arrival,
            devinst: info.DevInst,
        });
    }
    let mut snap = build_snapshot(records, truncated);
    snap.skipped += skipped;
    Ok(snap)
}

fn resolve_usb_ancestor(start_devinst: u32, start_id: &str) -> (Option<u32>, String) {
    let is_usb_root = |id: &str| {
        let upper = id.to_ascii_uppercase();
        upper.starts_with("USB\\VID_") && !upper.contains("&MI_")
    };
    if is_usb_root(start_id) {
        return (Some(start_devinst), start_id.to_owned());
    }
    let mut current = start_devinst;
    let mut candidate = None;
    for _ in 0..4 {
        let mut parent = 0u32;
        // SAFETY: `current` is a devinst from SetupAPI/CfgMgr32.
        if unsafe { CM_Get_Parent(&mut parent, current, 0) } != CR_SUCCESS {
            break;
        }
        let Some(parent_id) = read_devnode_id(parent) else { break };
        if is_usb_root(&parent_id) {
            return (Some(parent), parent_id);
        }
        if candidate.is_none() && parent_id.to_ascii_uppercase().starts_with("USB\\VID_") {
            candidate = Some((parent, parent_id));
        }
        current = parent;
    }
    match candidate {
        Some((dn, id)) => (Some(dn), id),
        None if start_id.to_ascii_uppercase().starts_with("FTDIBUS\\") => {
            (Some(start_devinst), start_id.to_owned())
        }
        None => (None, start_id.to_owned()),
    }
}

fn read_port_name(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> Option<String> {
    // SAFETY: `set` and `info` are valid for reading the device hardware key.
    let key = unsafe { SetupDiOpenDevRegKey(set, info, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ) };
    if key == INVALID_HANDLE_VALUE || key.is_null() {
        return None;
    }
    let _guard = RegKey(key);
    let value_name = wide_str("PortName");
    let mut kind = 0u32;
    let mut buf = [0u16; 64];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: `key` is open; `buf` holds `bytes` writable bytes.
    let status = unsafe {
        RegQueryValueExW(key, value_name.as_ptr(), null(), &mut kind, buf.as_mut_ptr().cast(), &mut bytes)
    };
    if status != 0 || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
        return None;
    }
    utf16_to_string(&buf[..(bytes as usize / 2)])
}

fn read_instance_id(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> Option<String> {
    let mut buf = [0u16; (MAX_DEVICE_ID_LEN as usize) + 1];
    let mut needed = 0u32;
    // SAFETY: `set`, `info`, and `buf` are valid.
    let ok = unsafe { SetupDiGetDeviceInstanceIdW(set, info, buf.as_mut_ptr(), buf.len() as u32, &mut needed) };
    (ok != 0).then(|| utf16_to_string(&buf)).flatten()
}

fn read_devnode_id(devinst: u32) -> Option<String> {
    let mut buf = [0u16; (MAX_DEVICE_ID_LEN as usize) + 1];
    // SAFETY: `buf` length matches the count passed to `CM_Get_Device_IDW`.
    (unsafe { CM_Get_Device_IDW(devinst, buf.as_mut_ptr(), buf.len() as u32, 0) } == CR_SUCCESS)
        .then(|| utf16_to_string(&buf))
        .flatten()
}

fn read_registry_property(set: HDEVINFO, info: &SP_DEVINFO_DATA, prop: u32) -> Option<String> {
    let mut buf = vec![0u16; 256];
    let mut needed = 0u32;
    let mut kind = 0u32;
    // SAFETY: `buf` has `buf.len() * 2` writable bytes.
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            set,
            info,
            prop,
            &mut kind,
            buf.as_mut_ptr().cast(),
            (buf.len() * 2) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER || needed == 0 || needed > 8192 {
            return None;
        }
        buf.resize((needed as usize).div_ceil(2), 0);
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                info,
                prop,
                &mut kind,
                buf.as_mut_ptr().cast(),
                (buf.len() * 2) as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            return None;
        }
    }
    let len = if needed > 0 { (needed as usize / 2).min(buf.len()) } else { buf.len() };
    (kind == REG_SZ || kind == REG_EXPAND_SZ).then(|| utf16_to_string(&buf[..len])).flatten()
}

fn read_devnode_property(
    devinst: u32,
    key: &windows_sys::Win32::Foundation::DEVPROPKEY,
    want_type: DEVPROPTYPE,
) -> Option<Vec<u8>> {
    let mut prop_type = 0u32;
    let mut size = 0u32;
    // SAFETY: null buffer with size 0 queries the required byte count.
    let _ = unsafe { CM_Get_DevNode_PropertyW(devinst, key, &mut prop_type, null_mut(), &mut size, 0) };
    if size == 0 || size > 8192 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let rc = unsafe { CM_Get_DevNode_PropertyW(devinst, key, &mut prop_type, buf.as_mut_ptr(), &mut size, 0) };
    if rc == CR_SUCCESS && prop_type == want_type {
        buf.truncate(size as usize);
        Some(buf)
    } else {
        None
    }
}

fn read_device_property(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    key: &windows_sys::Win32::Foundation::DEVPROPKEY,
    want_type: DEVPROPTYPE,
) -> Option<Vec<u8>> {
    let mut prop_type = 0u32;
    let mut size = 0u32;
    // SAFETY: null buffer with size 0 queries the required byte count.
    let _ = unsafe { SetupDiGetDevicePropertyW(set, info, key, &mut prop_type, null_mut(), 0, &mut size, 0) };
    if size == 0 || size > 8192 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let ok =
        unsafe { SetupDiGetDevicePropertyW(set, info, key, &mut prop_type, buf.as_mut_ptr(), size, &mut size, 0) };
    if ok != 0 && prop_type == want_type {
        buf.truncate(size as usize);
        Some(buf)
    } else {
        None
    }
}

fn read_devnode_string(devinst: u32, key: &windows_sys::Win32::Foundation::DEVPROPKEY) -> Option<String> {
    let bytes = read_devnode_property(devinst, key, DEVPROP_TYPE_STRING)?;
    bytes_to_utf16_string(&bytes)
}

fn read_devnode_string_list_first(
    devinst: u32,
    key: &windows_sys::Win32::Foundation::DEVPROPKEY,
) -> Option<String> {
    let bytes = read_devnode_property(devinst, key, DEVPROP_TYPE_STRING_LIST)?;
    bytes_to_utf16_string(&bytes)
}

fn read_device_string_list_first(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    key: &windows_sys::Win32::Foundation::DEVPROPKEY,
) -> Option<String> {
    let bytes = read_device_property(set, info, key, DEVPROP_TYPE_STRING_LIST)?;
    bytes_to_utf16_string(&bytes)
}

fn read_devnode_filetime(devinst: u32, key: &windows_sys::Win32::Foundation::DEVPROPKEY) -> Option<u64> {
    let bytes = read_devnode_property(devinst, key, DEVPROP_TYPE_FILETIME)?;
    let raw: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
    Some(u64::from_le_bytes(raw))
}

fn read_device_filetime(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    key: &windows_sys::Win32::Foundation::DEVPROPKEY,
) -> Option<u64> {
    let bytes = read_device_property(set, info, key, DEVPROP_TYPE_FILETIME)?;
    let raw: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
    Some(u64::from_le_bytes(raw))
}

fn bytes_to_utf16_string(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
    utf16_to_string(&units)
}

fn utf16_to_string(units: &[u16]) -> Option<String> {
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    (end > 0).then(|| String::from_utf16_lossy(&units[..end]))
}

fn wide_str(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text).encode_wide().chain([0]).collect()
}

fn check_bool(result: i32) -> io::Result<()> {
    if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(test)]
mod tests;
