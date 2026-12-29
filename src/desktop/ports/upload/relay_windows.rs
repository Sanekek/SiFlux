//! Windows upload relay. SiFlux owns the COM port exclusively and gives the uploader a single-use
//! loopback TCP socket (`net:127.0.0.1:<port>` for AVRDUDE, `socket://127.0.0.1:<port>` for esptool)
//! verified against the child process tree.
use super::super::sys::{Device, open_upload_handle};
use crate::Result;
use std::{
    cell::Cell,
    collections::HashMap,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Devices::Communication::{
        CLRDTR, CLRRTS, DCB, EscapeCommFunction, GetCommState, PURGE_RXCLEAR, PURGE_TXABORT, PURGE_TXCLEAR,
        PurgeComm, SETDTR, SETRTS, SetCommState,
    },
    Foundation::{ERROR_INSUFFICIENT_BUFFER, FILETIME, GetLastError, INVALID_HANDLE_VALUE},
    Media::{timeBeginPeriod, timeEndPeriod},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
    },
    Storage::FileSystem::{QueryDosDeviceW, ReadFile, WriteFile},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        },
        Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

const AF_INET: u32 = 2;
const MAX_TCP_TABLE_BYTES: usize = 4 * 1024 * 1024;
/// Bound per-tick writes from TCP to COM so Cancel stays responsive at low baud rates (e.g. 19200).
const MAX_TX_CHUNK: usize = 512;
/// Bound consecutive nonblocking pump iterations per tick so Cancel stays responsive.
const MAX_PUMP_TURNS: usize = 16;
/// The speed in which the ROM of an ESP8266 talks.
const ESP8266_BOOT: u32 = 74_880;

fn check_bool(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn escape(handle: &OwnedHandle, func: u32) -> io::Result<()> {
    // SAFETY: `handle` is a live COM handle.
    check_bool(unsafe { EscapeCommFunction(handle.as_raw_handle(), func) })
}

fn set_baud(handle: &OwnedHandle, baud: u32) -> io::Result<()> {
    let mut dcb = DCB { DCBlength: std::mem::size_of::<DCB>() as u32, ..Default::default() };
    // SAFETY: `handle` is a live COM handle and `dcb.DCBlength` is initialized.
    check_bool(unsafe { GetCommState(handle.as_raw_handle(), &mut dcb) })?;
    dcb.BaudRate = baud;
    // SAFETY: `handle` is a live COM handle and `dcb` came from `GetCommState`.
    check_bool(unsafe { SetCommState(handle.as_raw_handle(), &dcb) })
}

/// Sets DTR and RTS together in a single `SetCommState` call so an ESP8266 reset circuit
/// sees IO0 asserted at the same instant EN is released.
fn set_dtr_rts_dcb(handle: &OwnedHandle, dtr: bool, rts: bool) -> io::Result<()> {
    const DTR_MASK: u32 = 3 << 4;
    const RTS_MASK: u32 = 3 << 12;
    let mut dcb = DCB { DCBlength: std::mem::size_of::<DCB>() as u32, ..Default::default() };
    // SAFETY: `handle` is a live COM handle and `dcb.DCBlength` is initialized.
    check_bool(unsafe { GetCommState(handle.as_raw_handle(), &mut dcb) })?;
    dcb._bitfield = (dcb._bitfield & !(DTR_MASK | RTS_MASK)) | (u32::from(dtr) << 4) | (u32::from(rts) << 12);
    // SAFETY: `handle` is a live COM handle and `dcb` came from `GetCommState`.
    check_bool(unsafe { SetCommState(handle.as_raw_handle(), &dcb) })
}

fn purge(handle: &OwnedHandle, flags: u32) {
    // SAFETY: `handle` is a live COM handle.
    unsafe {
        PurgeComm(handle.as_raw_handle(), flags);
    }
}

fn is_peer_closed(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::NotConnected
    )
}

/// Request a 1 ms timer resolution while the relay runs so Urboot's 25 ms sync window is met.
struct TimerPeriod(bool);

impl TimerPeriod {
    fn acquire() -> Self {
        // SAFETY: `timeBeginPeriod(1)` takes no pointers and is paired in `Drop`.
        Self(unsafe { timeBeginPeriod(1) } == 0)
    }
}

impl Drop for TimerPeriod {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches a successful `timeBeginPeriod(1)` above.
            unsafe {
                timeEndPeriod(1);
            }
        }
    }
}

/// Ask a running Leonardo or Micro sketch to restart into its bootloader by dropping DTR at 1200 baud.
pub(super) fn touch(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<()> {
    let handle = open_upload_handle(device, 1200, true, &authorize)?;
    std::thread::sleep(Duration::from_millis(20));
    let _ = escape(&handle, CLRDTR);
    std::thread::sleep(Duration::from_millis(20));
    drop(handle);
    Ok(())
}

/// SetupAPI can announce a newly enumerated COM port slightly before `usbser.sys` creates `\DosDevices\COMx`.
pub(super) fn wait_until_open_is_allowed(device: &Device, authorize: impl Fn() -> Result<()>) -> Result<()> {
    let name: Vec<u16> = device.port.tty.encode_utf16().chain([0]).collect();
    let mut target = [0u16; 256];
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        authorize()?;
        // SAFETY: `name` is NUL-terminated UTF-16 and `target` holds `target.len()` writable UTF-16 units.
        let len = unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), target.len() as u32) };
        if len > 0 || unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER || Instant::now() >= deadline {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Looks up the owning PID of a loopback TCP connection `127.0.0.1:<peer_port> -> 127.0.0.1:<local_port>`.
fn tcp_client_pid(peer_port: u16, local_port: u16) -> io::Result<Option<u32>> {
    const {
        assert!(std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, dwNumEntries) == 0);
        assert!(std::mem::align_of::<MIB_TCPROW_OWNER_PID>() <= std::mem::align_of::<u32>());
    }
    let mut bytes = 16 * 1024u32;
    loop {
        if bytes as usize > MAX_TCP_TABLE_BYTES {
            return Err(io::Error::other("TCP connection table exceeded size limit"));
        }
        // Allocate as `Vec<u32>` so `dwNumEntries` and each `MIB_TCPROW_OWNER_PID` are properly aligned.
        let mut buf = vec![0u32; (bytes as usize).div_ceil(4)];
        let mut size = (buf.len() * 4) as u32;
        // SAFETY: `buf` is aligned for `u32` (matches `MIB_TCPTABLE_OWNER_PID`) and `size` is its exact byte length.
        let status = unsafe {
            GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0)
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            bytes = size.max(bytes.saturating_mul(2));
            continue;
        }
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let table_bytes = (size as usize).min(buf.len() * 4);
        let header_size = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        if table_bytes < header_size {
            return Ok(None);
        }
        let row_size = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
        let count = buf[0] as usize;
        let max_rows = (table_bytes - header_size) / row_size;
        // SAFETY: `table_bytes >= header_size` and we never form a reference to the `[T; 1]` trailing field.
        let rows_ptr = unsafe { buf.as_ptr().cast::<u8>().add(header_size).cast::<MIB_TCPROW_OWNER_PID>() };
        let loopback = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
        for index in 0..count.min(max_rows) {
            // SAFETY: `index < max_rows` guarantees the row lies within `table_bytes`, and `buf` satisfies alignment.
            let row = unsafe { rows_ptr.add(index).read() };
            if row.dwOwningPid == 0 {
                continue;
            }
            let src_port = u16::from_be(row.dwLocalPort as u16);
            let dst_port = u16::from_be(row.dwRemotePort as u16);
            if row.dwLocalAddr == loopback
                && row.dwRemoteAddr == loopback
                && src_port == peer_port
                && dst_port == local_port
            {
                return Ok(Some(row.dwOwningPid));
            }
        }
        return Ok(None);
    }
}

/// Nonblocking `Read` + `Write` adapter over an exclusively held Windows COM port handle.
pub(super) struct ComPort<'a>(&'a OwnedHandle);

impl Read for ComPort<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut read = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `self.0` is a live COM handle and `buf` is writable for `len` bytes.
        let ok = unsafe { ReadFile(self.0.as_raw_handle(), buf.as_mut_ptr(), len, &mut read, null_mut()) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // With ReadIntervalTimeout = MAXDWORD and zero total timeouts, 0 bytes means empty.
        if read == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(read as usize)
    }
}

impl Write for ComPort<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut written = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `self.0` is a live COM handle and `buf` is readable for `len` bytes.
        let ok = unsafe { WriteFile(self.0.as_raw_handle(), buf.as_ptr(), len, &mut written, null_mut()) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if written == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(written as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Checks whether `peer_pid` is `root_pid` or a descendant of it in a snapshot of `(pid -> parent_pid)`.
fn is_descendant_in(parents: &HashMap<u32, u32>, peer_pid: u32, root_pid: u32) -> bool {
    if peer_pid == 0 || root_pid == 0 {
        return false;
    }
    if peer_pid == root_pid {
        return true;
    }
    // Require the spawned root to still be live so a recycled PID cannot match an unrelated ancestor.
    if !parents.contains_key(&root_pid) {
        return false;
    }
    let mut current = peer_pid;
    for _ in 0..8 {
        let Some(&parent) = parents.get(&current) else {
            return false;
        };
        if parent == root_pid {
            return true;
        }
        if parent == 0 || parent == current {
            return false;
        }
        current = parent;
    }
    false
}

fn process_creation_time(pid: u32) -> io::Result<u64> {
    // SAFETY: takes no pointers; returns a process handle or null on error.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a newly created valid process handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let (mut created, mut exit, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: `handle` is live and all four FILETIME out-pointers are valid locals.
    check_bool(unsafe {
        GetProcessTimes(handle.as_raw_handle(), &mut created, &mut exit, &mut kernel, &mut user)
    })?;
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// PyInstaller `--onefile` tools like `esptool.exe` spawn a child Python process that opens the socket.
fn is_owned_by_child(peer_pid: u32, child_pid: u32) -> io::Result<bool> {
    if peer_pid == 0 || child_pid == 0 {
        return Ok(false);
    }
    if peer_pid == child_pid {
        return Ok(true);
    }
    // SAFETY: takes no pointers; returns a new snapshot handle or INVALID_HANDLE_VALUE.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a newly created valid snapshot handle.
    let snap = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry =
        PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut parents = HashMap::new();
    // SAFETY: `snap` is open and `entry.dwSize` is initialized.
    let mut more = unsafe { Process32FirstW(snap.as_raw_handle(), &mut entry) };
    while more != 0 {
        parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap.as_raw_handle(), &mut entry) };
    }
    if !is_descendant_in(&parents, peer_pid, child_pid) {
        return Ok(false);
    }
    // Guard against PID reuse: a real child cannot predate the spawned uploader.
    Ok(process_creation_time(peer_pid)? >= process_creation_time(child_pid)?)
}

/// Restarts the built-in USB of an ESP32 chip in upload mode. The hardware acts on the order in which the
/// lines change: DTR alone selects the mode, RTS alone resets.
const UPLOAD_MODE: [(u32, u64); 6] =
    [(CLRRTS, 0), (CLRDTR, 100), (SETDTR, 100), (SETRTS, 0), (CLRDTR, 100), (CLRRTS, 0)];
/// The step that resets the chip.
const RESET: usize = 4;

/// Restarts an ESP32 chip into its program, through a USB-UART chip or built-in USB.
const PROGRAM: [(u32, u64, bool); 3] = [(CLRDTR, 0, false), (SETRTS, 100, true), (CLRRTS, 0, false)];

pub(super) struct Relay {
    listener: Option<TcpListener>,
    local_port: u16,
    client: Option<TcpStream>,
    handle: OwnedHandle,
    tx: Vec<u8>,
    rx: Vec<u8>,
    _timer: TimerPeriod,
}

impl Relay {
    fn bind() -> io::Result<(TcpListener, u16)> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        Ok((listener, port))
    }

    pub fn open(device: &Device, baud: u32, uno: bool, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let (listener, local_port) = Self::bind()?;
        // Open directly at `baud` with DTR/RTS disabled so no SetCommState runs after the reset pulse.
        let handle = open_upload_handle(device, baud, false, &authorize)?;
        escape(&handle, CLRDTR)?;
        escape(&handle, CLRRTS)?;
        std::thread::sleep(Duration::from_millis(if uno { 250 } else { 50 }));
        authorize()?;
        escape(&handle, SETDTR)?;
        escape(&handle, SETRTS)?;
        std::thread::sleep(Duration::from_micros(100));
        escape(&handle, CLRDTR)?;
        escape(&handle, CLRRTS)?;
        std::thread::sleep(Duration::from_millis(100));
        purge(&handle, PURGE_RXCLEAR);
        Ok(Self {
            listener: Some(listener),
            local_port,
            client: None,
            handle,
            tx: Vec::new(),
            rx: Vec::new(),
            _timer: TimerPeriod::acquire(),
        })
    }

    pub fn open_waiting(device: &Device, baud: u32, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        Self::open_with_dtr_rts(device, baud, true, authorize)
    }

    /// Open the port of an ESP32 board that already waits for a program, keeping DTR/RTS inactive.
    pub fn open_esp_waiting(device: &Device, baud: u32, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        Self::open_with_dtr_rts(device, baud, false, authorize)
    }

    fn open_with_dtr_rts(
        device: &Device,
        baud: u32,
        dtr_rts: bool,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        let (listener, local_port) = Self::bind()?;
        let handle = open_upload_handle(device, baud, dtr_rts, &authorize)?;
        purge(&handle, PURGE_RXCLEAR);
        Ok(Self {
            listener: Some(listener),
            local_port,
            client: None,
            handle,
            tx: Vec::new(),
            rx: Vec::new(),
            _timer: TimerPeriod::acquire(),
        })
    }

    /// Open the built-in USB of an ESP32 chip and restart it in upload mode. Sets `restarted` before
    /// the chip can notice.
    pub fn open_usb_jtag(
        device: &Device,
        restarted: &Cell<bool>,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        let relay = Self::open_esp_waiting(device, 115_200, &authorize)?;
        for (at, (func, pause)) in UPLOAD_MODE.into_iter().enumerate() {
            authorize()?;
            if at == RESET {
                restarted.set(true);
            }
            escape(&relay.handle, func)?;
            std::thread::sleep(Duration::from_millis(pause));
        }
        purge(&relay.handle, PURGE_RXCLEAR);
        Ok(relay)
    }

    /// Open the COM port exclusively and run the classic EN/IO0 download-mode
    /// reset sequence of ESP chips (IO0 low while EN pulses low -> high).
    pub fn open_esp(device: &Device, esp8266: bool, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let relay = Self::open_esp_waiting(device, 115_200, &authorize)?;
        escape(&relay.handle, CLRDTR)?;
        escape(&relay.handle, SETRTS)?;
        std::thread::sleep(Duration::from_millis(100));
        authorize()?;
        if esp8266 {
            set_dtr_rts_dcb(&relay.handle, true, false)?;
            std::thread::sleep(Duration::from_millis(50));
            set_dtr_rts_dcb(&relay.handle, false, false)?;
        } else {
            escape(&relay.handle, SETDTR)?;
            escape(&relay.handle, CLRRTS)?;
            std::thread::sleep(Duration::from_millis(50));
            escape(&relay.handle, CLRDTR)?;
        }
        purge(&relay.handle, PURGE_RXCLEAR);
        Ok(relay)
    }

    pub fn physical(&self) -> ComPort<'_> {
        ComPort(&self.handle)
    }

    pub fn name(&self) -> String {
        format!("net:127.0.0.1:{}", self.local_port)
    }

    pub fn socket_url(&self) -> String {
        format!("socket://127.0.0.1:{}", self.local_port)
    }

    /// Pulse EN (RTS) to reboot the ESP chip into the newly written application,
    /// then drain the ROM bootloader burst before the relay closes the handle.
    pub fn hard_reset(&self, esp8266: bool) -> io::Result<Vec<u8>> {
        if esp8266 {
            set_baud(&self.handle, ESP8266_BOOT)?;
        }
        for (func, pause, clear) in PROGRAM {
            escape(&self.handle, func)?;
            std::thread::sleep(Duration::from_millis(pause));
            if clear {
                purge(&self.handle, PURGE_RXCLEAR);
            }
        }
        Ok(self.drain_reset_burst(Duration::from_millis(600), Duration::from_millis(150)))
    }

    fn drain_reset_burst(&self, limit: Duration, quiet: Duration) -> Vec<u8> {
        const MAX_BYTES: usize = 64 * 1024;
        let mut input = self.physical();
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

    fn close_client(&mut self) {
        self.client = None;
        self.tx.clear();
        self.rx.clear();
    }

    pub fn mega_marker(&self, mut check: impl FnMut() -> Result<()>) -> Result<bool> {
        let mut data = [0u8; 512];
        let mut size = 0;
        let end = Instant::now() + Duration::from_secs(3);
        while size < data.len() && Instant::now() < end {
            check()?;
            let mut read = 0u32;
            let len = (data.len() - size) as u32;
            // SAFETY: `self.handle` is live and `&mut data[size..]` is valid for `len` bytes.
            let ok = unsafe {
                ReadFile(self.handle.as_raw_handle(), data[size..].as_mut_ptr(), len, &mut read, null_mut())
            };
            if ok == 0 {
                return Err(io::Error::last_os_error().into());
            }
            if read == 0 {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            size += read as usize;
            if data[..size].split_inclusive(|&b| b == b'\n').any(|line| line == b"SiFlux Mega 2560 D13 v1\r\n") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn pump(&mut self, child_pid: u32) -> io::Result<()> {
        if self.client.is_none()
            && let Some(listener) = &self.listener
        {
            match listener.accept() {
                Ok((stream, peer)) => {
                    let allowed = peer.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST)
                        && child_pid != 0
                        && tcp_client_pid(peer.port(), self.local_port)?
                            .is_some_and(|pid| is_owned_by_child(pid, child_pid).unwrap_or(false));
                    if !allowed {
                        self.listener = None;
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "Unexpected process connected to the upload relay",
                        ));
                    }
                    // Single-accept: stop listening as soon as the uploader connects.
                    self.listener = None;
                    stream.set_nodelay(true)?;
                    stream.set_nonblocking(true)?;
                    self.client = Some(stream);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        let mut tx_budget = MAX_TX_CHUNK;
        for _ in 0..MAX_PUMP_TURNS {
            let Some(client) = &mut self.client else { return Ok(()) };
            let mut moved = false;

            // TCP -> COM
            if self.tx.is_empty() && tx_budget > 0 {
                let mut buf = [0u8; MAX_TX_CHUNK];
                match client.read(&mut buf[..tx_budget]) {
                    Ok(0) => {
                        self.close_client();
                        return Ok(());
                    }
                    Ok(n) => {
                        self.tx.extend_from_slice(&buf[..n]);
                        moved = true;
                    }
                    Err(e) if is_peer_closed(&e) => {
                        self.close_client();
                        return Ok(());
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e),
                }
            }
            if !self.tx.is_empty() && tx_budget > 0 {
                let mut written = 0u32;
                let len = self.tx.len().min(tx_budget) as u32;
                // SAFETY: `self.handle` is live and `self.tx` holds at least `len` bytes.
                let ok = unsafe {
                    WriteFile(self.handle.as_raw_handle(), self.tx.as_ptr(), len, &mut written, null_mut())
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                if written > 0 {
                    let count = written as usize;
                    self.tx.drain(..count);
                    tx_budget -= count;
                    moved = true;
                }
            }

            // COM -> TCP
            if self.rx.is_empty() {
                let mut buf = [0u8; 4096];
                let mut read = 0u32;
                // SAFETY: `self.handle` is live and `buf` is valid for 4096 bytes.
                let ok = unsafe {
                    ReadFile(self.handle.as_raw_handle(), buf.as_mut_ptr(), 4096, &mut read, null_mut())
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                // With ReadIntervalTimeout = MAXDWORD and zero total timeouts, 0 bytes means empty.
                if read > 0 {
                    self.rx.extend_from_slice(&buf[..read as usize]);
                    moved = true;
                }
            }
            if !self.rx.is_empty() {
                match client.write(&self.rx) {
                    Ok(0) => {
                        self.close_client();
                        return Ok(());
                    }
                    Ok(n) => {
                        self.rx.drain(..n);
                        moved = true;
                    }
                    Err(e) if is_peer_closed(&e) => {
                        self.close_client();
                        return Ok(());
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e),
                }
            }

            if !moved {
                break;
            }
        }
        Ok(())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        purge(&self.handle, PURGE_TXABORT | PURGE_TXCLEAR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_relay() -> io::Result<(Relay, u16)> {
        let (listener, local_port) = Relay::bind()?;
        let nul = std::fs::OpenOptions::new().read(true).write(true).open("NUL")?;
        let relay = Relay {
            listener: Some(listener),
            local_port,
            client: None,
            handle: nul.into(),
            tx: Vec::new(),
            rx: Vec::new(),
            _timer: TimerPeriod(false),
        };
        Ok((relay, local_port))
    }

    #[test]
    fn loopback_relay_checks_owning_pid_and_closes_listener() -> io::Result<()> {
        let (mut wrong, wrong_port) = test_relay()?;
        let bad_client = TcpStream::connect(("127.0.0.1", wrong_port))?;
        let err = wrong.pump(std::process::id().wrapping_add(1)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(wrong.listener.is_none());
        drop(bad_client);

        let (mut relay, port) = test_relay()?;
        let mut client = TcpStream::connect(("127.0.0.1", port))?;
        let pid = std::process::id();
        relay.pump(pid)?;
        assert!(relay.client.is_some() && relay.listener.is_none());
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        client.write_all(b"0 ")?;
        relay.pump(pid)?;
        assert!(relay.tx.is_empty());

        // Closing the peer cleanly or with unread data must not turn a bridge upload into Uncertain.
        drop(client);
        relay.rx.extend_from_slice(b"late");
        relay.pump(pid)?;
        assert!(relay.client.is_none() && relay.rx.is_empty() && relay.tx.is_empty());
        relay.pump(pid)?;
        Ok(())
    }

    #[test]
    fn descendant_pid_check_accepts_pyinstaller_child_and_rejects_others() {
        let parents = HashMap::from([(10, 1), (20, 10), (30, 20), (40, 1), (50, 50), (60, 61), (61, 60)]);
        assert!(is_descendant_in(&parents, 10, 10));
        assert!(is_descendant_in(&parents, 20, 10));
        assert!(is_descendant_in(&parents, 30, 10));
        assert!(!is_descendant_in(&parents, 40, 10));
        assert!(!is_descendant_in(&parents, 50, 10));
        assert!(!is_descendant_in(&parents, 60, 10));
        assert!(!is_descendant_in(&parents, 20, 999));
        assert!(!is_descendant_in(&parents, 0, 10));
        assert!(!is_descendant_in(&parents, 10, 0));
    }
}
