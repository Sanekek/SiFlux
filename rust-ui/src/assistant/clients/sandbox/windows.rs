//! Windows supervision, Job Object cleanup, cleared environment and Authenticode
//! signature verification (`WinVerifyTrust`) for separately installed command-line assistants.
use super::Finished;
use crate::Result;
use embedded_lab::platform::{check_unlinked, create_dir, open_file};
use std::{
    ffi::{OsStr, c_void},
    fs,
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    ptr::{null, null_mut},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    System::Threading::CREATE_NO_WINDOW,
};

const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: HANDLE, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> HANDLE;
    fn SetInformationJobObject(job: HANDLE, class: u32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: HANDLE, process: HANDLE) -> i32;
    fn TerminateJobObject(job: HANDLE, exit_code: u32) -> i32;
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

// WINTRUST_ACTION_GENERIC_VERIFY_V2 {00AAC56B-CD44-11d0-8CC2-00C04FC295EE}
const GENERIC_VERIFY_V2: Guid = Guid {
    data1: 0x00aa_c56b,
    data2: 0xcd44,
    data3: 0x11d0,
    data4: [0x8c, 0xc2, 0x00, 0xc0, 0x4f, 0xc2, 0x95, 0xee],
};

#[repr(C)]
struct WinTrustFileInfo {
    cb_struct: u32,
    pcwsz_file_path: *const u16,
    h_file: HANDLE,
    pg_known_subject: *const Guid,
}

#[repr(C)]
struct WinTrustData {
    cb_struct: u32,
    p_policy_callback_data: *mut c_void,
    p_sip_client_data: *mut c_void,
    dw_ui_choice: u32,
    fdw_revocation_checks: u32,
    dw_union_choice: u32,
    p_file: *mut WinTrustFileInfo,
    dw_state_action: u32,
    h_wvt_state_data: HANDLE,
    pwsz_url_reference: *const u16,
    dw_prov_flags: u32,
    dw_ui_context: u32,
    p_signature_settings: *mut c_void,
}

type WinVerifyTrustFn = unsafe extern "system" fn(HANDLE, *mut Guid, *mut c_void) -> i32;

fn win_verify_trust() -> Option<WinVerifyTrustFn> {
    static FN: OnceLock<Option<WinVerifyTrustFn>> = OnceLock::new();
    *FN.get_or_init(|| {
        let dll: Vec<u16> = OsStr::new("wintrust.dll").encode_wide().chain([0]).collect();
        // SAFETY: `dll` is a NUL-terminated UTF-16 string; searching only System32 prevents DLL planting.
        let module = unsafe { LoadLibraryExW(dll.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return None;
        }
        // SAFETY: symbol name is NUL-terminated ASCII.
        let ptr = unsafe { GetProcAddress(module, c"WinVerifyTrust".as_ptr().cast()) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: matches documented wintrust.dll WinVerifyTrust signature.
        Some(unsafe { std::mem::transmute::<*mut c_void, WinVerifyTrustFn>(ptr) })
    })
}

/// Verifies that `binary` is a regular unlinked file with a valid Windows Authenticode signature.
pub fn trusted(binary: impl AsRef<Path>) -> bool {
    let path = binary.as_ref();
    if !path.is_absolute() || check_unlinked(path).is_err() {
        return false;
    }
    let Ok(file) = open_file(path) else {
        return false;
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Some(verify) = win_verify_trust() else {
        return false;
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file_info = WinTrustFileInfo {
        cb_struct: size_of::<WinTrustFileInfo>() as u32,
        pcwsz_file_path: wide.as_ptr(),
        h_file: file.as_raw_handle(),
        pg_known_subject: null(),
    };
    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x0000_1000;
    let mut data = WinTrustData {
        cb_struct: size_of::<WinTrustData>() as u32,
        p_policy_callback_data: null_mut(),
        p_sip_client_data: null_mut(),
        dw_ui_choice: WTD_UI_NONE,
        fdw_revocation_checks: WTD_REVOKE_NONE,
        dw_union_choice: WTD_CHOICE_FILE,
        p_file: &raw mut file_info,
        dw_state_action: WTD_STATEACTION_VERIFY,
        h_wvt_state_data: null_mut(),
        pwsz_url_reference: null(),
        dw_prov_flags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        dw_ui_context: 0,
        p_signature_settings: null_mut(),
    };
    let mut action = GENERIC_VERIFY_V2;
    // SAFETY: `data` and `file_info` remain live and properly sized for the WinVerifyTrust call.
    let status = unsafe { verify(INVALID_HANDLE_VALUE, &raw mut action, (&raw mut data).cast()) };
    data.dw_state_action = WTD_STATEACTION_CLOSE;
    // SAFETY: releases any state allocated during WTD_STATEACTION_VERIFY.
    unsafe {
        let _ = verify(INVALID_HANDLE_VALUE, &raw mut action, (&raw mut data).cast());
    }
    status == 0
}

pub struct Confinement {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub connect: Vec<PathBuf>,
    pub tmp: PathBuf,
}

impl Confinement {
    pub fn new(work: &Path) -> Result<Self> {
        let tmp = work.join("tmp");
        match fs::create_dir(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        Ok(Self { read: Vec::new(), write: vec![work.to_path_buf()], connect: Vec::new(), tmp })
    }

    pub fn home(mut self, write: &[&str]) -> Result<Self> {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").ok_or("Missing USERPROFILE")?);
        self.write.extend(write.iter().map(|path| home.join(path)));
        Ok(self)
    }

    pub fn session_bus(self) -> Self {
        self
    }
}

pub fn confined(binary: impl AsRef<Path>, cwd: &Path, files: &Confinement) -> Result<Command> {
    let system = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
    let profile = std::env::var_os("USERPROFILE").ok_or("Missing USERPROFILE")?;
    let mut cmd = Command::new(binary.as_ref());
    cmd.current_dir(cwd)
        .env_clear()
        .env("SystemRoot", &system)
        .env("PATH", Path::new(&system).join("System32"))
        .env("USERPROFILE", &profile)
        .env("HOME", &profile)
        .env("TEMP", &files.tmp)
        .env("TMP", &files.tmp)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for var in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(value) = std::env::var_os(var) {
            cmd.env(var, value);
        }
    }
    Ok(cmd)
}

/// A fresh private directory, removed when dropped.
pub struct Workspace(PathBuf);

impl Workspace {
    pub fn new() -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "siflux-chat-{}-{}-{n}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
            ));
            match create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err("Cannot create temporary workspace directory".into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn workspace<T>(action: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let work = Workspace::new()?;
    let result = action(work.path());
    let _ = fs::remove_dir_all(work.path());
    result
}

#[repr(C)]
struct JobObjectBasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
struct IoCounters {
    read_op: u64,
    write_op: u64,
    other_op: u64,
    read_bytes: u64,
    write_bytes: u64,
    other_bytes: u64,
}

#[repr(C)]
struct JobObjectExtendedLimitInformation {
    basic: JobObjectBasicLimitInformation,
    io: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

struct Job(OwnedHandle);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: no name and default security attributes; handle is not inherited.
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: valid owned handle.
        let job = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut info: JobObjectExtendedLimitInformation = unsafe { std::mem::zeroed() };
        info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` matches `JobObjectExtendedLimitInformation` and its exact size.
        let ok = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(job))
    }

    fn assign(&self, process: HANDLE) -> io::Result<()> {
        // SAFETY: both handles are open.
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn end(&self) {
        // SAFETY: job handle is open.
        unsafe {
            let _ = TerminateJobObject(self.0.as_raw_handle(), 1);
        }
    }
}

pub fn supervise<R>(
    cmd: &mut Command,
    name: &str,
    input: Option<&str>,
    stop: &AtomicBool,
    timeout: Duration,
    read: R,
) -> Result<Finished>
where
    R: FnOnce(ChildStdout, Option<ChildStdin>) -> io::Result<Vec<u8>> + Send,
{
    if stop.load(Ordering::Relaxed) {
        return Err("Stopped".into());
    }
    let job = Job::new()?;
    let mut child = cmd.spawn().map_err(|e| format!("Cannot start {name}. Check the installation ({e})"))?;
    if let Err(e) = job.assign(child.as_raw_handle()) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Cannot confine {name}: {e}").into());
    }
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("piped output");
    let mut stderr = child.stderr.take().expect("piped diagnostics");
    let deadline = Instant::now() + timeout;
    thread::scope(|s| {
        let write = input.map(|text| {
            let mut pipe = stdin.take().expect("piped input");
            s.spawn(move || pipe.write_all(text.as_bytes()))
        });
        let out = s.spawn(move || read(stdout, stdin));
        let err = s.spawn(move || -> io::Result<Vec<u8>> {
            let mut prefix = Vec::new();
            stderr.by_ref().take(16384).read_to_end(&mut prefix)?;
            io::copy(&mut stderr, &mut io::sink())?;
            Ok(prefix)
        });
        let result = loop {
            if stop.load(Ordering::Relaxed) {
                break Err("Stopped".to_owned());
            }
            if Instant::now() >= deadline {
                break Err(format!("{name} timed out"));
            }
            if input.is_none() && out.is_finished() {
                break Ok(());
            }
            match child.try_wait() {
                Ok(Some(_)) => break Ok(()),
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(_) => break Err(format!("Cannot supervise {name}")),
            }
        };
        job.end();
        let status = child.wait()?;
        result?;
        let diagnostics = err.join().map_err(|_| format!("{name} diagnostics failed"))??;
        let output = out.join().map_err(|_| format!("{name} output failed"))?;
        let input = match write {
            Some(write) => write.join().map_err(|_| format!("{name} input failed"))?,
            None => Ok(()),
        };
        Ok(Finished { success: status.success(), output, diagnostics, input })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsigned_and_missing_binaries_are_not_trusted() {
        for path in [r"C:\nonexistent\codex.exe", r"relative\codex.exe", ""] {
            assert!(!trusted(path), "{path}");
        }
        workspace(|work| {
            let fake = work.join("claude.exe");
            fs::write(&fake, b"not a signed PE")?;
            assert!(!trusted(&fake));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn windows_workspace_and_confinement_isolate_temp() {
        workspace(|work| {
            let files = Confinement::new(work)?.home(&[".codex"])?;
            assert_eq!(files.tmp, work.join("tmp"));
            assert!(files.tmp.is_dir());
            let cmd = confined(r"C:\Windows\System32\cmd.exe", work, &files)?;
            assert_eq!(cmd.get_current_dir(), Some(work));
            Ok(())
        })
        .unwrap();
    }
}
