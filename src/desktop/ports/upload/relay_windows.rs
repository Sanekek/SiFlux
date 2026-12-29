//! Windows upload relay. SiFlux owns the COM port exclusively and gives AVRDUDE a single-use
//! loopback TCP socket (`net:127.0.0.1:<port>`) verified against the child process PID.
use super::super::sys::{Device, open_upload_handle};
use crate::Result;
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Devices::Communication::{
        CLRDTR, CLRRTS, EscapeCommFunction, PURGE_RXCLEAR, PURGE_TXABORT, PURGE_TXCLEAR, PurgeComm, SETDTR, SETRTS,
    },
    Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError},
    Media::{timeBeginPeriod, timeEndPeriod},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
    },
    Storage::FileSystem::{QueryDosDeviceW, ReadFile, WriteFile},
};

const AF_INET: u32 = 2;
const MAX_TCP_TABLE_BYTES: usize = 4 * 1024 * 1024;
/// Bound per-tick writes from TCP to COM so Cancel stays responsive at low baud rates (e.g. 19200).
const MAX_TX_CHUNK: usize = 512;
/// Bound consecutive nonblocking pump iterations per tick so Cancel stays responsive.
const MAX_PUMP_TURNS: usize = 16;

fn check_bool(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn escape(handle: &OwnedHandle, func: u32) -> io::Result<()> {
    // SAFETY: `handle` is a live COM handle.
    check_bool(unsafe { EscapeCommFunction(handle.as_raw_handle(), func) })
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
    fn bind() -> io::Result<(TcpListener, u16, String)> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        Ok((listener, port, format!("net:127.0.0.1:{port}")))
    }

    pub fn open(device: &Device, baud: u32, uno: bool, authorize: impl Fn() -> Result<()>) -> Result<Self> {
        let (listener, local_port, _name) = Self::bind()?;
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
        let (listener, local_port, _name) = Self::bind()?;
        let handle = open_upload_handle(device, baud, true, &authorize)?;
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

    pub fn name(&self) -> String {
        format!("net:127.0.0.1:{}", self.local_port)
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
                    if peer.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST)
                        || child_pid == 0
                        || tcp_client_pid(peer.port(), self.local_port)? != Some(child_pid)
                    {
                        self.listener = None;
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "Unexpected process connected to the upload relay",
                        ));
                    }
                    // Single-accept: stop listening as soon as AVRDUDE connects.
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
        let (listener, local_port, _) = Relay::bind()?;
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
}
