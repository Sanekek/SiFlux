//! Windows tool runner: every tool runs in a Job Object that dies with SiFlux.
//! AppContainer isolation is implemented and tested here, but not yet enabled for `arduino-cli`
//! builds because Go's `filepath.EvalSymlinks` opens `C:\Users`, which AppContainer denies for
//! default `%LOCALAPPDATA%\SiFlux\Uno` tool folders without modifying OS-protected ACLs.
#![cfg_attr(not(test), allow(dead_code))]
use super::{Pipes, Tool};
use std::{
    ffi::{OsStr, OsString, c_void},
    fs::OpenOptions,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, LocalFree, STILL_ACTIVE,
        SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, Authorization::*, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
        EqualSid, GetAce, INHERIT_ONLY_ACE, OBJECT_INHERIT_ACE, PSID,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::*,
        Threading::*,
    },
};
#[cfg(test)]
use windows_sys::Win32::{
    Security::SECURITY_CAPABILITIES,
    Storage::FileSystem::{DELETE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE},
};

const PROFILE_NAME: &str = "SiFlux.Sandbox.Build";
const PROFILE_DISPLAY: &str = "SiFlux Build Sandbox";
const PROFILE_DESC: &str = "Confined offline build and simulator";
const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
const PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES: usize = 0x0002_0009;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: HANDLE, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

type CreateAppContainerProfileFn =
    unsafe extern "system" fn(*const u16, *const u16, *const u16, *const c_void, u32, *mut PSID) -> i32;
type DeriveAppContainerSidFn = unsafe extern "system" fn(*const u16, *mut PSID) -> i32;

/// Process-lifetime AppContainer SID cached in a `OnceLock`.
struct AppContainerSid(PSID);

// SAFETY: A Windows SID allocated by userenv.dll is immutable for the process lifetime.
unsafe impl Send for AppContainerSid {}
// SAFETY: A Windows SID allocated by userenv.dll is immutable for the process lifetime.
unsafe impl Sync for AppContainerSid {}

fn wide(text: impl AsRef<OsStr>) -> io::Result<Vec<u16>> {
    let mut out = Vec::new();
    for unit in text.as_ref().encode_wide() {
        if unit == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Interior NUL in Windows path or argument"));
        }
        out.push(unit);
    }
    out.push(0);
    Ok(out)
}

fn app_container_sid() -> Option<PSID> {
    static SID: OnceLock<Option<AppContainerSid>> = OnceLock::new();
    SID.get_or_init(|| {
        let dll = wide("userenv.dll").ok()?;
        // SAFETY: `dll` is a NUL-terminated UTF-16 string; searching only System32 prevents DLL planting.
        let module = unsafe { LoadLibraryExW(dll.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return None;
        }
        // SAFETY: both symbol names are NUL-terminated ASCII strings.
        let create_ptr = unsafe { GetProcAddress(module, c"CreateAppContainerProfile".as_ptr().cast()) };
        let derive_ptr =
            unsafe { GetProcAddress(module, c"DeriveAppContainerSidFromAppContainerName".as_ptr().cast()) };
        if create_ptr.is_null() || derive_ptr.is_null() {
            return None;
        }
        // SAFETY: function pointers match the documented userenv.dll signatures.
        let create: CreateAppContainerProfileFn = unsafe { std::mem::transmute(create_ptr) };
        let derive: DeriveAppContainerSidFn = unsafe { std::mem::transmute(derive_ptr) };
        let name = wide(PROFILE_NAME).ok()?;
        let display = wide(PROFILE_DISPLAY).ok()?;
        let desc = wide(PROFILE_DESC).ok()?;
        let mut sid: PSID = null_mut();
        // SAFETY: all string pointers are valid NUL-terminated UTF-16 buffers.
        let hr = unsafe { create(name.as_ptr(), display.as_ptr(), desc.as_ptr(), null(), 0, &mut sid) };
        if hr == ((0x8007_0000u32 | ERROR_ALREADY_EXISTS) as i32) {
            // SAFETY: `name` is NUL-terminated UTF-16 and `sid` is a valid out-pointer.
            let hr2 = unsafe { derive(name.as_ptr(), &mut sid) };
            if hr2 < 0 || sid.is_null() {
                return None;
            }
            return Some(AppContainerSid(sid));
        }
        if hr < 0 || sid.is_null() {
            return None;
        }
        Some(AppContainerSid(sid))
    })
    .as_ref()
    .map(|s| s.0)
}

/// The AppContainer SID used by SiFlux builds, if AppContainer is available on this Windows host.
pub(crate) fn sandbox_sid() -> Option<PSID> {
    app_container_sid()
}

/// AppContainer is implemented and tested below, but not yet enabled for `arduino-cli` builds
/// because Go's `filepath.EvalSymlinks` calls `CreateFile` on `C:\Users`, which AppContainer denies
/// for default `%LOCALAPPDATA%\SiFlux\Uno` tool folders without modifying OS-protected ACLs.
pub fn limits_files() -> bool {
    false
}

pub fn limits_sockets() -> bool {
    false
}

#[cfg(test)]
pub(super) fn has_appcontainer() -> bool {
    app_container_sid().is_some()
}

pub struct Job(OwnedHandle);

/// Revokes temporary write grants for our AppContainer SID when the tool finishes or drops.
pub struct WriteGuard {
    sid: PSID,
    paths: Vec<PathBuf>,
}

// SAFETY: `sid` is the immutable process-lifetime AppContainer SID from `OnceLock`.
unsafe impl Send for WriteGuard {}

impl Drop for WriteGuard {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = revoke_access(path, self.sid);
        }
    }
}

pub(super) enum Process {
    Child(Child),
    Handle { handle: OwnedHandle, id: u32 },
}

impl Process {
    pub fn id(&self) -> u32 {
        match self {
            Self::Child(child) => child.id(),
            Self::Handle { id, .. } => *id,
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match self {
            Self::Child(child) => child.try_wait(),
            Self::Handle { handle, .. } => {
                // SAFETY: `handle` is an open process handle.
                match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
                    WAIT_OBJECT_0 => exit_status(handle).map(Some),
                    WAIT_TIMEOUT => Ok(None),
                    _ => Err(io::Error::last_os_error()),
                }
            }
        }
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        match self {
            Self::Child(child) => child.wait(),
            Self::Handle { handle, .. } => {
                // SAFETY: `handle` is an open process handle.
                if unsafe { WaitForSingleObject(handle.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0 {
                    return Err(io::Error::last_os_error());
                }
                exit_status(handle)
            }
        }
    }
}

fn exit_status(handle: &OwnedHandle) -> io::Result<ExitStatus> {
    let mut code = STILL_ACTIVE as u32;
    // SAFETY: `handle` is an open process handle and `code` is a valid out-pointer.
    check(unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut code) })?;
    Ok(ExitStatus::from_raw(code))
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid new handle that nothing else closes.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: no name and default access rules. The handle is not inherited.
        let job = owned(unsafe { CreateJobObjectW(null(), null()) })?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the structure matches the information class and its exact size.
        check(unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        })?;
        Ok(Self(job))
    }

    pub fn end(&self) -> io::Result<()> {
        // SAFETY: the job is open.
        check(unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) })
    }
}

struct LocalMem(*mut c_void);

impl Drop for LocalMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: pointer returned by GetNamedSecurityInfoW / SetEntriesInAclW.
            unsafe { LocalFree(self.0) };
        }
    }
}

fn update_dacl(path: &Path, sid: PSID, mode: ACCESS_MODE, access: u32) -> io::Result<()> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(());
    };
    let is_dir = meta.is_dir();
    let mut name = wide(path)?;
    let mut dacl: *mut ACL = null_mut();
    let mut sd = LocalMem(null_mut());
    // SAFETY: `name` is NUL-terminated UTF-16; `dacl` borrows from `sd`.
    let err = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd.0,
        )
    };
    if err != 0 {
        return Err(io::Error::from_raw_os_error(err as i32));
    }
    let inherit = if is_dir { (CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE) as u8 } else { 0 };
    // Skip SetNamedSecurityInfoW when this exact grant is already present with no preceding deny,
    // avoiding slow tree walks on large tool directories.
    if mode == GRANT_ACCESS && !dacl.is_null() {
        // SAFETY: `dacl` is a valid ACL owned by `sd`.
        unsafe {
            for i in 0..u32::from((*dacl).AceCount) {
                let mut raw = null_mut();
                if GetAce(dacl, i, &mut raw) == 0 {
                    continue;
                }
                let header = *raw.cast::<ACE_HEADER>();
                let ace = raw.cast::<ACCESS_ALLOWED_ACE>();
                let ace_sid = (&raw const (*ace).SidStart).cast::<c_void>().cast_mut();
                if header.AceType == 1 && EqualSid(ace_sid, sid) != 0 {
                    break;
                }
                if header.AceType == 0
                    && (header.AceFlags & INHERIT_ONLY_ACE as u8) == 0
                    && (header.AceFlags & inherit) == inherit
                    && ((*ace).Mask & access) == access
                    && EqualSid(ace_sid, sid) != 0
                {
                    return Ok(());
                }
            }
        }
    }
    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: access,
        grfAccessMode: mode,
        grfInheritance: if is_dir { CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE } else { 0 },
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: sid.cast(),
        },
    };
    let mut new_dacl: *mut ACL = null_mut();
    // SAFETY: `ea` points to a live SID and `dacl` is valid for the duration of this call.
    let err = unsafe { SetEntriesInAclW(1, &ea, dacl, &mut new_dacl) };
    if err != 0 {
        return Err(io::Error::from_raw_os_error(err as i32));
    }
    let _owned_dacl = LocalMem(new_dacl.cast());
    // SAFETY: `name` is NUL-terminated UTF-16 and `new_dacl` is a valid ACL.
    let err = unsafe {
        SetNamedSecurityInfoW(
            name.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            new_dacl,
            null_mut(),
        )
    };
    if err != 0 {
        return Err(io::Error::from_raw_os_error(err as i32));
    }
    Ok(())
}

fn grant_access(path: &Path, sid: PSID, access: u32) -> io::Result<()> {
    update_dacl(path, sid, GRANT_ACCESS, access)
}

fn revoke_access(path: &Path, sid: PSID) -> io::Result<()> {
    update_dacl(path, sid, REVOKE_ACCESS, 0)
}

pub fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    // The tool waits until it is in the job, so nothing it starts can be outside.
    cmd.stdin(Stdio::null()).creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
    cmd
}

pub fn environment(cmd: &mut Command, home: &Path) -> io::Result<()> {
    let system = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot is not set"))?;
    cmd.env("PATH", Path::new(&system).join("System32")).env("SystemRoot", system);
    for name in ["TEMP", "TMP", "HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA"] {
        cmd.env(name, home);
    }
    Ok(())
}

pub struct PreparedLimit {
    sid: PSID,
    write_guard: Option<WriteGuard>,
}

#[cfg(test)]
pub(super) fn prepare_limit(
    program: &Path,
    home: &Path,
    read: &[&Path],
    write: &[&Path],
) -> io::Result<Option<PreparedLimit>> {
    let Some(sid) = app_container_sid() else {
        return Ok(None);
    };
    let rx = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    let rwx = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE;
    for path in read {
        grant_access(path, sid, rx)?;
    }
    // Grant only the executable itself (not its parent folder) when it lives outside `read`/`write`/`home`,
    // so sibling folders in SIFLUX_TOOLS stay denied.
    if !read.iter().any(|r| program.starts_with(r)) && !write.iter().chain([&home]).any(|w| program.starts_with(w))
    {
        grant_access(program, sid, rx)?;
    }
    grant_access(home, sid, rwx)?;
    let mut guard = WriteGuard { sid, paths: Vec::with_capacity(write.len()) };
    for path in write {
        grant_access(path, sid, rwx)?;
        guard.paths.push((*path).to_path_buf());
    }
    let write_guard = (!guard.paths.is_empty()).then_some(guard);
    Ok(Some(PreparedLimit { sid, write_guard }))
}

fn quote_arg(out: &mut Vec<u16>, arg: &OsStr, force_quote: bool) -> io::Result<()> {
    let mut units = Vec::new();
    for unit in arg.encode_wide() {
        if unit == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Interior NUL in Windows argument"));
        }
        units.push(unit);
    }
    let needs_quote = force_quote
        || units.is_empty()
        || units.iter().any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16);
    if !needs_quote {
        out.extend_from_slice(&units);
        return Ok(());
    }
    out.push(b'"' as u16);
    let mut backslashes = 0usize;
    for c in units {
        if c == b'\\' as u16 {
            backslashes += 1;
        } else if c == b'"' as u16 {
            out.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2 + 1));
            out.push(b'"' as u16);
            backslashes = 0;
        } else {
            out.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
            out.push(c);
            backslashes = 0;
        }
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
    out.push(b'"' as u16);
    Ok(())
}

fn build_cmdline(program: &OsStr, args: impl Iterator<Item = impl AsRef<OsStr>>) -> io::Result<Vec<u16>> {
    let mut out = Vec::new();
    quote_arg(&mut out, program, true)?;
    for arg in args {
        out.push(b' ' as u16);
        quote_arg(&mut out, arg.as_ref(), false)?;
    }
    out.push(0);
    Ok(out)
}

fn build_env_block(cmd: &Command) -> io::Result<Vec<u16>> {
    let mut pairs: Vec<(OsString, OsString)> =
        cmd.get_envs().filter_map(|(k, v)| v.map(|v| (k.to_os_string(), v.to_os_string()))).collect();
    pairs.sort_by_key(|(a, _)| a.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (k, v) in pairs {
        for unit in k.encode_wide() {
            if unit == 0 || unit == b'=' as u16 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid environment key"));
            }
            block.push(unit);
        }
        block.push(b'=' as u16);
        for unit in v.encode_wide() {
            if unit == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "Interior NUL in environment value"));
            }
            block.push(unit);
        }
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn open_nul(write: bool) -> io::Result<OwnedHandle> {
    let file = OpenOptions::new().read(!write).write(write).open(r"\\.\NUL")?;
    Ok(file.into())
}

fn make_inheritable(handle: HANDLE) -> io::Result<()> {
    // SAFETY: `handle` is an open file/pipe handle owned by this process.
    check(unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })
}

/// Pointer-aligned storage for `PROC_THREAD_ATTRIBUTE_LIST`.
struct AttrList(Vec<usize>);

impl AttrList {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0usize;
        // SAFETY: querying required buffer size with null list pointer.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: `buf` is pointer-aligned and has at least `size` bytes.
        check(unsafe { InitializeProcThreadAttributeList(buf.as_mut_ptr().cast(), count, 0, &mut size) })?;
        Ok(Self(buf))
    }

    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// # Safety
    /// `value` must outlive the `CreateProcessW` call that uses this attribute list.
    unsafe fn set(&mut self, attr: usize, value: *const c_void, size: usize) -> io::Result<()> {
        // SAFETY: caller guarantees `value` stays valid through `CreateProcessW`.
        check(unsafe { UpdateProcThreadAttribute(self.ptr(), 0, attr, value, size, null_mut(), null_mut()) })
    }
}

impl Drop for AttrList {
    fn drop(&mut self) {
        // SAFETY: initialized by `InitializeProcThreadAttributeList`.
        unsafe { DeleteProcThreadAttributeList(self.ptr()) };
    }
}

pub fn start(mut cmd: Command, pipes: Pipes, limit: Option<PreparedLimit>) -> io::Result<Tool> {
    let (child_stdin, parent_stdin) = if pipes.stdin {
        let (r, w) = io::pipe()?;
        (Some(OwnedHandle::from(r)), Some(w))
    } else {
        (None, None)
    };
    let (parent_stdout, child_stdout) = if pipes.stdout {
        let (r, w) = io::pipe()?;
        (Some(r), Some(OwnedHandle::from(w)))
    } else {
        (None, None)
    };
    let (parent_stderr, child_stderr) = if pipes.stderr {
        let (r, w) = io::pipe()?;
        (Some(r), Some(OwnedHandle::from(w)))
    } else {
        (None, None)
    };

    #[cfg(test)]
    if let Some(limit) = limit {
        return start_appcontainer(
            &cmd,
            limit,
            child_stdin,
            child_stdout,
            child_stderr,
            parent_stdin,
            parent_stdout,
            parent_stderr,
        );
    }
    #[cfg(not(test))]
    let _ = limit;

    cmd.stdin(child_stdin.map_or_else(Stdio::null, Stdio::from));
    cmd.stdout(child_stdout.map_or_else(Stdio::null, Stdio::from));
    cmd.stderr(child_stderr.map_or_else(Stdio::null, Stdio::from));
    let job = Job::new()?;
    let mut child = cmd.spawn()?;
    // SAFETY: both handles are open.
    let joined = check(unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) });
    if let Err(e) = joined.and_then(|()| resume(child.id())) {
        child.kill()?;
        child.wait()?;
        return Err(e);
    }
    Ok(Tool {
        process: Process::Child(child),
        stdin: parent_stdin,
        stdout: parent_stdout,
        stderr: parent_stderr,
        job,
        _write_guard: None,
    })
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn start_appcontainer(
    cmd: &Command,
    limit: PreparedLimit,
    child_stdin: Option<OwnedHandle>,
    child_stdout: Option<OwnedHandle>,
    child_stderr: Option<OwnedHandle>,
    parent_stdin: Option<io::PipeWriter>,
    parent_stdout: Option<io::PipeReader>,
    parent_stderr: Option<io::PipeReader>,
) -> io::Result<Tool> {
    let h_in = match child_stdin {
        Some(h) => h,
        None => open_nul(false)?,
    };
    let h_out = match child_stdout {
        Some(h) => h,
        None => open_nul(true)?,
    };
    let h_err = match child_stderr {
        Some(h) => h,
        None => open_nul(true)?,
    };
    make_inheritable(h_in.as_raw_handle())?;
    make_inheritable(h_out.as_raw_handle())?;
    make_inheritable(h_err.as_raw_handle())?;

    let mut handles = [h_in.as_raw_handle(), h_out.as_raw_handle(), h_err.as_raw_handle()];
    let mut caps = SECURITY_CAPABILITIES {
        AppContainerSid: limit.sid,
        Capabilities: null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    };
    let mut attrs = AttrList::new(2)?;
    // SAFETY: `handles` and `caps` live until after `CreateProcessW` returns.
    unsafe {
        attrs.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles.as_mut_ptr().cast(), size_of_val(&handles))?;
        attrs.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, (&raw mut caps).cast(), size_of_val(&caps))?;
    }

    let program = wide(cmd.get_program())?;
    let mut cmdline = build_cmdline(cmd.get_program(), cmd.get_args())?;
    let env_block = build_env_block(cmd)?;
    let cwd = cmd.get_current_dir().map(wide).transpose()?;

    let mut si: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = handles[0];
    si.StartupInfo.hStdOutput = handles[1];
    si.StartupInfo.hStdError = handles[2];
    si.lpAttributeList = attrs.ptr();

    let job = Job::new()?;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED | CREATE_NO_WINDOW;
    // SAFETY: all pointers are valid NUL-terminated UTF-16 buffers and structs match their sizes.
    let created = check(unsafe {
        CreateProcessW(
            program.as_ptr(),
            cmdline.as_mut_ptr(),
            null(),
            null(),
            1,
            flags,
            env_block.as_ptr().cast(),
            cwd.as_ref().map_or(null(), |c| c.as_ptr()),
            &si.StartupInfo,
            &mut pi,
        )
    });
    // Close child ends in parent immediately after capturing the CreateProcessW result so GetLastError is preserved.
    drop(h_in);
    drop(h_out);
    drop(h_err);
    created?;

    let proc_handle = owned(pi.hProcess)?;
    let thread_handle = owned(pi.hThread)?;
    // SAFETY: both handles are open.
    let joined = check(unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), proc_handle.as_raw_handle()) });
    let resumed = joined.and_then(|()| {
        // SAFETY: `thread_handle` is the suspended initial thread of the new process.
        if unsafe { ResumeThread(thread_handle.as_raw_handle()) } == u32::MAX {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    });
    drop(thread_handle);
    if let Err(e) = resumed {
        // SAFETY: terminate the failed process before dropping its handle.
        unsafe { TerminateProcess(proc_handle.as_raw_handle(), 1) };
        let _ = unsafe { WaitForSingleObject(proc_handle.as_raw_handle(), INFINITE) };
        return Err(e);
    }
    Ok(Tool {
        process: Process::Handle { handle: proc_handle, id: pi.dwProcessId },
        stdin: parent_stdin,
        stdout: parent_stdout,
        stderr: parent_stderr,
        job,
        _write_guard: limit.write_guard,
    })
}

/// Lets the first thread of a new process run. Rust does not keep its handle.
fn resume(process: u32) -> io::Result<()> {
    // SAFETY: takes no pointers.
    let threads = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    // SAFETY: the snapshot is open, and the entry states its size.
    let mut found = unsafe { Thread32First(threads.as_raw_handle(), &mut entry) };
    while found != 0 {
        if entry.th32OwnerProcessID == process {
            // SAFETY: takes no pointers.
            let thread = owned(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) })?;
            // SAFETY: the thread is open.
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        // SAFETY: as above.
        found = unsafe { Thread32Next(threads.as_raw_handle(), &mut entry) };
    }
    Err(io::ErrorKind::NotFound.into())
}

pub fn stop(tool: &mut Tool) -> io::Result<()> {
    tool.job.end()
}
