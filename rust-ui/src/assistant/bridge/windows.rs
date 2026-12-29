//! The private Windows named pipe between `siflux mcp` and the window:
//! `\\.\pipe\siflux-mcp-<hash>`. Only processes of the same user (and Administrators/SYSTEM)
//! can connect, remote SMB clients are rejected by the kernel, and overlapped I/O allows
//! full-duplex reading, writing, timeouts and immediate shutdown.
use crate::Result;
use embedded_lab::platform::Dir;
use ring::digest;
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    net::Shutdown,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BROKEN_PIPE, ERROR_IO_PENDING,
        ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ,
        GENERIC_WRITE, GetLastError, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        },
        GetTokenInformation, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
        },
        Threading::{
            CreateEventW, CreateMutexW, GetCurrentProcess, INFINITE, OpenProcessToken, SetEvent,
            WaitForMultipleObjects,
        },
    },
};

const PIPE_BUFFER: u32 = 64 * 1024;
const MAX_INSTANCES: u32 = PIPE_UNLIMITED_INSTANCES;

fn check_bool(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn manual_event() -> io::Result<OwnedHandle> {
    // SAFETY: unnamed manual-reset initially non-signaled event.
    let raw = unsafe { CreateEventW(null(), 1, 0, null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a newly created valid event handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

struct LocalMem(*mut core::ffi::c_void);
impl Drop for LocalMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: allocated by Win32 LocalAlloc-family functions.
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

/// Current user's SID string (e.g. `S-1-5-21-...`).
fn current_user_sid() -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: writes one process token handle, closed below.
    check_bool(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
    let mut buf = vec![0u64; 32];
    let mut len = 0u32;
    // SAFETY: `token` is live and `buf` is aligned for `TOKEN_USER`.
    let info_res = check_bool(unsafe {
        GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut len)
    });
    // SAFETY: `token` is open and not used again.
    unsafe {
        CloseHandle(token);
    }
    info_res?;
    // SAFETY: `GetTokenInformation` succeeded and initialized `TOKEN_USER`.
    let sid: PSID = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text = null_mut();
    // SAFETY: `sid` points into `buf` and `text` is released by `LocalMem`.
    check_bool(unsafe { ConvertSidToStringSidW(sid, &mut text) })?;
    let _guard = LocalMem(text.cast());
    // SAFETY: `text` is a NUL-terminated UTF-16 string from `ConvertSidToStringSidW`.
    let wide_len = unsafe { (0..).take_while(|&i| *text.add(i) != 0).count() };
    let slice = unsafe { std::slice::from_raw_parts(text, wide_len) };
    Ok(String::from_utf16_lossy(slice))
}

fn private_security_descriptor(sid: &str) -> io::Result<LocalMem> {
    let sddl = wide(&format!("O:{sid}D:P(A;;GA;;;{sid})(A;;GA;;;SY)(A;;GA;;;BA)"));
    let mut sd = null_mut();
    // SAFETY: `sddl` is NUL-terminated UTF-16; `sd` is freed by `LocalMem`.
    check_bool(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut())
    })?;
    Ok(LocalMem(sd))
}

fn pipe_name(runtime: Option<&OsStr>) -> Result<(String, String, String)> {
    let sid = current_user_sid()?;
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(sid.as_bytes());
    if let Some(dir) = runtime {
        let path = Path::new(dir);
        if !path.is_absolute() {
            return Err("Runtime directory must be an absolute path.".into());
        }
        let held = Dir::open_unlinked(path)
            .map_err(|_| "The SiFlux runtime directory must be a private directory owned by you.")?;
        if !held.is_private().unwrap_or(false) {
            return Err("The SiFlux runtime directory must be private to you.".into());
        }
        ctx.update(b"\0");
        for unit in held.path().as_os_str().encode_wide() {
            ctx.update(&unit.to_le_bytes());
        }
    }
    let hash = ctx.finish();
    let tag: String = hash.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect();
    Ok((format!(r"\\.\pipe\siflux-mcp-{tag}"), format!(r"Local\siflux-mcp-{tag}"), sid))
}

fn acquire_single_window(mutex_name: &str, sid: &str) -> Result<OwnedHandle> {
    let sd = private_security_descriptor(sid)?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let name = wide(mutex_name);
    // SAFETY: `name` is NUL-terminated UTF-16 and `sa` points to `sd` which outlives the call.
    let raw = unsafe { CreateMutexW(&sa, 0, name.as_ptr()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: `raw` is a valid mutex handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if already {
        return Err("Another SiFlux window already accepts MCP clients.".into());
    }
    Ok(handle)
}

fn create_pipe_instance(name: &[u16], sid: &str, first: bool) -> Result<OwnedHandle> {
    let sd = private_security_descriptor(sid)?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: `name` is NUL-terminated UTF-16 and `sa` points to `sd` which outlives the call.
    let raw = unsafe {
        CreateNamedPipeW(name.as_ptr(), open_mode, pipe_mode, MAX_INSTANCES, PIPE_BUFFER, PIPE_BUFFER, 0, &sa)
    };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        let err = io::Error::last_os_error();
        if first && err.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            return Err("Another SiFlux window already accepts MCP clients.".into());
        }
        return Err(err.into());
    }
    // SAFETY: `raw` is a newly created valid pipe handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn timeout_ms(timeout: &Mutex<Option<Duration>>) -> u32 {
    match timeout.lock().ok().and_then(|g| *g) {
        Some(d) => d.as_millis().min(u128::from(INFINITE - 1)) as u32,
        None => INFINITE,
    }
}

struct PipeInner {
    handle: OwnedHandle,
    stop: OwnedHandle,
    closed: AtomicBool,
    read_timeout: Mutex<Option<Duration>>,
    write_timeout: Mutex<Option<Duration>>,
}

#[derive(Clone)]
pub struct Stream(Arc<PipeInner>);

impl Stream {
    fn new(handle: OwnedHandle) -> io::Result<Self> {
        Ok(Self(Arc::new(PipeInner {
            handle,
            stop: manual_event()?,
            closed: AtomicBool::new(false),
            read_timeout: Mutex::new(None),
            write_timeout: Mutex::new(None),
        })))
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self(self.0.clone()))
    }

    pub fn shutdown(&self, _: Shutdown) -> io::Result<()> {
        self.0.closed.store(true, Ordering::Release);
        // SAFETY: `stop` and `handle` stay valid for the lifetime of `Arc<PipeInner>`.
        unsafe {
            let _ = SetEvent(self.0.stop.as_raw_handle());
            let _ = CancelIoEx(self.0.handle.as_raw_handle(), null());
        }
        Ok(())
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        if let Ok(mut slot) = self.0.read_timeout.lock() {
            *slot = timeout;
        }
        Ok(())
    }

    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        if let Ok(mut slot) = self.0.write_timeout.lock() {
            *slot = timeout;
        }
        Ok(())
    }

    fn wait_overlapped(
        &self,
        ov: &mut OVERLAPPED,
        event: &OwnedHandle,
        wait: u32,
        is_read: bool,
    ) -> io::Result<usize> {
        let handles = [event.as_raw_handle(), self.0.stop.as_raw_handle()];
        // SAFETY: both handles stay live for the duration of `WaitForMultipleObjects`.
        let status = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, wait) };
        if status == WAIT_OBJECT_0 {
            let mut transferred = 0u32;
            // SAFETY: `ov` is still live and its operation completed.
            if unsafe { GetOverlappedResult(self.0.handle.as_raw_handle(), ov, &mut transferred, 0) } != 0 {
                return Ok(transferred as usize);
            }
            let err = io::Error::last_os_error();
            return map_pipe_error(err, is_read);
        }
        // Shutdown or timeout: cancel the in-flight I/O and wait for the kernel to release `ov`.
        // SAFETY: `ov` remains pinned on this stack frame until `GetOverlappedResult(..., TRUE)` returns.
        unsafe {
            let _ = CancelIoEx(self.0.handle.as_raw_handle(), ov);
            let mut transferred = 0u32;
            let _ = GetOverlappedResult(self.0.handle.as_raw_handle(), ov, &mut transferred, 1);
        }
        if status == WAIT_TIMEOUT {
            Err(io::ErrorKind::TimedOut.into())
        } else if is_read {
            Ok(0)
        } else {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
}

fn map_pipe_error(err: io::Error, is_read: bool) -> io::Result<usize> {
    match err.raw_os_error().map(|c| c as u32) {
        Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED) if is_read => Ok(0),
        Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED) => {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        _ => Err(err),
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.0.closed.load(Ordering::Acquire) {
            return Ok(0);
        }
        let event = manual_event()?;
        let mut ov = OVERLAPPED { hEvent: event.as_raw_handle(), ..Default::default() };
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` and `ov` stay live until synchronous completion or `wait_overlapped` completes.
        let ok = unsafe { ReadFile(self.0.handle.as_raw_handle(), buf.as_mut_ptr(), len, null_mut(), &mut ov) };
        if ok != 0 {
            let mut read = 0u32;
            // SAFETY: `ov` completed synchronously and stays live.
            check_bool(unsafe { GetOverlappedResult(self.0.handle.as_raw_handle(), &ov, &mut read, 0) })?;
            return Ok(read as usize);
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_IO_PENDING as i32) {
            self.wait_overlapped(&mut ov, &event, timeout_ms(&self.0.read_timeout), true)
        } else {
            map_pipe_error(err, true)
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.0.closed.load(Ordering::Acquire) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let event = manual_event()?;
        let mut ov = OVERLAPPED { hEvent: event.as_raw_handle(), ..Default::default() };
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` and `ov` stay live until synchronous completion or `wait_overlapped` completes.
        let ok = unsafe { WriteFile(self.0.handle.as_raw_handle(), buf.as_ptr(), len, null_mut(), &mut ov) };
        if ok != 0 {
            let mut written = 0u32;
            // SAFETY: `ov` completed synchronously and stays live.
            check_bool(unsafe { GetOverlappedResult(self.0.handle.as_raw_handle(), &ov, &mut written, 0) })?;
            return Ok(written as usize);
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_IO_PENDING as i32) {
            self.wait_overlapped(&mut ov, &event, timeout_ms(&self.0.write_timeout), false)
        } else {
            map_pipe_error(err, false)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The window's end.
pub struct Socket {
    path: PathBuf,
    pipe_name: Vec<u16>,
    sid: String,
    _guard: OwnedHandle,
    first: Mutex<Option<OwnedHandle>>,
    stop: OwnedHandle,
    closed: AtomicBool,
}

impl Socket {
    pub fn listen(runtime: Option<&OsStr>) -> Result<Self> {
        let (name, mutex_name, sid) = pipe_name(runtime)?;
        let _guard = acquire_single_window(&mutex_name, &sid)?;
        let pipe_name = wide(&name);
        let first = create_pipe_instance(&pipe_name, &sid, true)?;
        let stop = manual_event()?;
        Ok(Self {
            path: PathBuf::from(name),
            pipe_name,
            sid,
            _guard,
            first: Mutex::new(Some(first)),
            stop,
            closed: AtomicBool::new(false),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Waits for the next client. Fails after [`Socket::close`].
    pub fn accept(&self) -> io::Result<Stream> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let handle = match self.first.lock().ok().and_then(|mut g| g.take()) {
            Some(handle) => handle,
            None => create_pipe_instance(&self.pipe_name, &self.sid, false)
                .map_err(|e| io::Error::other(e.to_string()))?,
        };
        let event = manual_event()?;
        let mut ov = OVERLAPPED { hEvent: event.as_raw_handle(), ..Default::default() };
        // SAFETY: `handle` and `ov` stay live until synchronous completion or `GetOverlappedResult` below.
        let ok = unsafe { ConnectNamedPipe(handle.as_raw_handle(), &mut ov) };
        if ok != 0 {
            return Stream::new(handle);
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error().map(|c| c as u32) {
            Some(ERROR_PIPE_CONNECTED) => return Stream::new(handle),
            Some(ERROR_IO_PENDING) => {}
            _ => return Err(err),
        }
        let handles = [event.as_raw_handle(), self.stop.as_raw_handle()];
        // SAFETY: both handles stay live for the duration of `WaitForMultipleObjects`.
        let status = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        if status == WAIT_OBJECT_0 {
            let mut transferred = 0u32;
            // SAFETY: `ov` is live and `ConnectNamedPipe` completed.
            if unsafe { GetOverlappedResult(handle.as_raw_handle(), &ov, &mut transferred, 0) } != 0 {
                return Stream::new(handle);
            }
            return Err(io::Error::last_os_error());
        }
        // SAFETY: cancel `ConnectNamedPipe` and wait for kernel release before dropping `ov`.
        unsafe {
            let _ = CancelIoEx(handle.as_raw_handle(), &ov);
            let mut transferred = 0u32;
            let _ = GetOverlappedResult(handle.as_raw_handle(), &ov, &mut transferred, 1);
        }
        Err(io::ErrorKind::Interrupted.into())
    }

    /// Makes a waiting [`Socket::accept`] return.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        // SAFETY: `stop` stays valid while `Socket` is alive.
        unsafe {
            let _ = SetEvent(self.stop.as_raw_handle());
        }
    }
}

/// The client's end.
pub fn connect(runtime: Option<&OsStr>) -> std::result::Result<Stream, String> {
    let (name, _, _) =
        pipe_name(runtime).map_err(|e| format!("{e} Turn on External apps in SiFlux's AI menu, then retry."))?;
    let wide_name = wide(&name);
    let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
    let offline =
        || "SiFlux is not running or does not let external apps connect. Open SiFlux, then retry.".to_owned();
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        // SAFETY: `wide_name` is NUL-terminated UTF-16.
        let raw = unsafe {
            CreateFileW(
                wide_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                flags,
                null_mut(),
            )
        };
        if raw != INVALID_HANDLE_VALUE && !raw.is_null() {
            // SAFETY: `raw` is a newly opened valid pipe handle.
            let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
            return Stream::new(handle).map_err(|e| e.to_string());
        }
        let code = unsafe { GetLastError() };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if code == ERROR_PIPE_BUSY && !remaining.is_zero() {
            let wait_ms = remaining.as_millis().clamp(1, 500) as u32;
            // SAFETY: `wide_name` is NUL-terminated UTF-16.
            unsafe {
                let _ = WaitNamedPipeW(wide_name.as_ptr(), wait_ms);
            }
            continue;
        }
        return Err(offline());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_lab::platform::create_dir;
    use std::thread;

    fn runtime() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("siflux-pipe-{}-{:?}", std::process::id(), thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn named_pipe_enforces_single_window_and_full_duplex_io() {
        assert!(pipe_name(Some(OsStr::new("relative"))).is_err());
        let dir = runtime();
        assert!(connect(Some(dir.as_os_str())).is_err());
        let server = Arc::new(Socket::listen(Some(dir.as_os_str())).unwrap());
        assert!(server.path().to_string_lossy().starts_with(r"\\.\pipe\siflux-mcp-"));
        assert!(
            Socket::listen(Some(dir.as_os_str())).err().unwrap().to_string().contains("Another SiFlux window")
        );

        let s = server.clone();
        let accepted = thread::spawn(move || {
            let mut stream = s.accept().unwrap();
            let mut buf = [0u8; 16];
            let n = stream.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"ping\n");
            stream.write_all(b"pong\n").unwrap();
            // Verify `close()` wakes a blocked `accept()`.
            assert!(s.accept().is_err());
        });

        let mut client = connect(Some(dir.as_os_str())).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = client.try_clone().unwrap();
        client.write_all(b"ping\n").unwrap();
        let mut reply = [0u8; 16];
        let n = reader.read(&mut reply).unwrap();
        assert_eq!(&reply[..n], b"pong\n");

        server.close();
        accepted.join().unwrap();
        client.shutdown(Shutdown::Both).unwrap();
        assert_eq!(reader.read(&mut reply).unwrap(), 0);
        drop(server);
        let _ = std::fs::remove_dir_all(dir);
    }
}
