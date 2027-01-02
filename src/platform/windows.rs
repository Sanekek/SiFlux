//! Windows. An open folder is not shared for deletion, so its path stays valid while it is open.
//! Access lists take the place of owner and mode checks.
use super::{Dir, linked};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileExt, MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_DIR_NOT_EMPTY, ERROR_SHARING_VIOLATION, GENERIC_ALL, GENERIC_READ,
        LocalFree,
    },
    Globalization::{CP_ACP, CP_UTF8, GetACP, WC_NO_BEST_FIT_CHARS, WideCharToMultiByte},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, Authorization::*, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
        GetTokenInformation, INHERIT_ONLY_ACE, IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSID,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid,
        WinCreatorOwnerRightsSid, WinCreatorOwnerSid, WinLocalSystemSid,
    },
    Storage::FileSystem::*,
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const DENY_ACE: u8 = 1;
const ALLOW_ACE: u8 = 0;
/// Read contents, or list a folder.
const READ: u32 = FILE_READ_DATA | GENERIC_READ | GENERIC_ALL;
/// Change contents or permissions, or remove the entry.
const WRITE: u32 = FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | FILE_DELETE_CHILD
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER
    | windows_sys::Win32::Foundation::GENERIC_WRITE
    | GENERIC_ALL;
/// Replace entries that someone else created in a folder.
const REPLACE: u32 = FILE_DELETE_CHILD | WRITE_DAC | WRITE_OWNER | GENERIC_ALL;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Opens the entry itself instead of a link's target, and keeps others from replacing it.
fn open(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    // Junctions count as links. Folders kept by OneDrive do not.
    if file.metadata()?.is_symlink() { Err(linked()) } else { Ok(file) }
}

pub fn open_dir(path: &Path) -> io::Result<File> {
    let dir = open(path)?;
    if dir.metadata()?.is_dir() { Ok(dir) } else { Err(io::ErrorKind::NotADirectory.into()) }
}

/// Opens a regular file that is not a link.
pub fn open_file(path: &Path) -> io::Result<File> {
    let file = open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(invalid("Not a regular file"));
    }
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        // A file kept by OneDrive. `file` still pins it while a plain open fetches its contents.
        return OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(path);
    }
    Ok(file)
}

/// Opens a regular file that only the user can change and that has no second name.
pub fn open_own_file(path: &Path) -> io::Result<File> {
    let file = open_file(path)?;
    // SAFETY: all-zero is a valid value for this plain structure.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open and `info` has the expected type.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    if info.nNumberOfLinks != 1 || !is_own(&file)? {
        let message = "Use owned local files without links or shared write access";
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, message));
    }
    Ok(file)
}

/// Opens a text editor and returns at once.
pub fn open_text(path: &Path) -> io::Result<()> {
    // Notepad does not know the long form of a path.
    let path = strip_verbatim(path);
    std::process::Command::new("notepad.exe").arg(path).spawn().map(drop)
}

/// Opens the folder that holds a file or folder, and selects it there.
pub fn show_in_folder(path: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Without a slash at the end, which would escape the quote.
    let path = strip_verbatim(path).components().collect::<PathBuf>();
    let path = path.to_string_lossy().replace('/', r"\");
    // The name has quotes inside the option. Windows does not allow them in paths.
    std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn().map(drop)
}

/// Holds the folder, which also keeps every folder above it in place, then looks for links.
pub fn open_unlinked(path: &Path) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(invalid("Use an absolute path"));
    }
    let dir = open_dir(path)?;
    check_unlinked(path)?;
    Ok(dir)
}

pub fn check_unlinked(path: &Path) -> io::Result<()> {
    for part in path.ancestors().take_while(|p| p.parent().is_some()) {
        if part.symlink_metadata()?.is_symlink() {
            return Err(linked());
        }
    }
    Ok(())
}

pub fn held_path(dir: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0_u16; 512];
    loop {
        // SAFETY: the handle is open and the buffer length is exact.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                dir.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        match len {
            0 => return Err(io::Error::last_os_error()),
            _ if len < buf.len() => return Ok(std::ffi::OsString::from_wide(&buf[..len]).into()),
            _ => buf.resize(len + 1, 0),
        }
    }
}

/// Strips Windows' `\\?\` and `\\?\UNC\` verbatim prefixes so shell tools accept the path.
fn strip_verbatim(path: &Path) -> PathBuf {
    let mut parts = path.components();
    let start = match parts.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:\\", char::from(letter))),
            Prefix::VerbatimUNC(server, share) => {
                let mut start = std::ffi::OsString::from(r"\\");
                start.push(server);
                start.push(r"\");
                start.push(share);
                start.push(r"\");
                start.into()
            }
            _ => return path.to_owned(),
        },
        _ => return path.to_owned(),
    };
    parts.filter(|p| matches!(p, Component::Normal(_))).fold(start, |path, part| path.join(part))
}

/// The held path without the `\\?\` prefix, as Explorer shows it.
pub fn location(dir: &File) -> io::Result<PathBuf> {
    Ok(strip_verbatim(&held_path(dir)?))
}

/// A security descriptor owned by the system allocator.
struct Descriptor(*mut core::ffi::c_void);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the functions that fill this in document LocalFree as its release.
        unsafe { LocalFree(self.0) };
    }
}

/// The current user's token data, aligned for `TOKEN_USER`.
fn user() -> io::Result<Vec<u64>> {
    let mut token = null_mut();
    // SAFETY: writes one handle, closed below.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
    // A user's SID has at most 68 bytes.
    let mut buf = vec![0_u64; 32];
    let mut len = 0;
    // SAFETY: the buffer is aligned and its size in bytes is exact.
    let result = check(unsafe { GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), 256, &mut len) });
    // SAFETY: the token is open and not used again.
    unsafe { CloseHandle(token) };
    result.map(|()| buf)
}

fn sid(user: &[u64]) -> PSID {
    // SAFETY: `user` filled the buffer with a TOKEN_USER, whose SID points into the same buffer.
    unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid }
}

/// Whether only the user, administrators and the system have any of the `rights`. For the user's
/// `own` entries this includes the owner and what new contents inherit.
fn only_user(file: &File, rights: u32, own: bool) -> io::Result<bool> {
    let (mut owner, mut list, mut held) = (null_mut(), null_mut::<ACL>(), Descriptor(null_mut()));
    // SAFETY: the handle is open. Owner and list point into the descriptor, which outlives them.
    let error = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut list,
            null_mut(),
            &mut held.0,
        )
    };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    // SAFETY: both come from the descriptor in `held`.
    unsafe { excludes_others(owner, list, rights, own) }
}

/// # Safety
/// `owner` and `list` must come from one valid security descriptor that outlives the call.
unsafe fn excludes_others(owner: PSID, list: *const ACL, rights: u32, own: bool) -> io::Result<bool> {
    let user = user()?;
    // Administrators can read and change everything anyway, and own what they create when elevated.
    // SAFETY: called only with SIDs from valid descriptors and tokens.
    let trusted = |id: PSID| unsafe {
        EqualSid(id, sid(&user)) != 0
            || IsWellKnownSid(id, WinLocalSystemSid) != 0
            || IsWellKnownSid(id, WinBuiltinAdministratorsSid) != 0
            // These two stand for the owner, who is checked separately.
            || IsWellKnownSid(id, WinCreatorOwnerSid) != 0
            || IsWellKnownSid(id, WinCreatorOwnerRightsSid) != 0
    };
    if own && !trusted(owner) {
        return Ok(false);
    }
    // Without a list, everyone has every right.
    if list.is_null() {
        return Ok(false);
    }
    // SAFETY: the caller passes a valid list. GetAce checks the index and returns entries
    // inside it, which start with a header. Allow entries hold a SID at `SidStart`.
    unsafe {
        for index in 0..u32::from((*list).AceCount) {
            let mut entry = null_mut();
            check(GetAce(list, index, &mut entry))?;
            let header = *entry.cast::<ACE_HEADER>();
            let later = u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0;
            if header.AceType == DENY_ACE || later && !own {
                continue;
            }
            let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
            // Conditional and other rare entries are refused rather than interpreted.
            if header.AceType != ALLOW_ACE {
                return Ok(false);
            }
            let id: PSID = (&raw mut (*entry).SidStart).cast();
            // Read/execute grants to SiFlux's build AppContainer SID keep a folder private because
            // Windows enforces a dual access check requiring both the User SID and the Package SID.
            if let Some(sandbox) = super::tool::windows::sandbox_sid()
                && EqualSid(id, sandbox) != 0
                && (*entry).Mask & WRITE == 0
            {
                continue;
            }
            if (*entry).Mask & rights != 0 && !trusted(id) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub fn is_own(file: &File) -> io::Result<bool> {
    only_user(file, WRITE, true)
}

pub fn is_private(dir: &File) -> io::Result<bool> {
    only_user(dir, READ | WRITE, true)
}

pub fn keeps_entries(dir: &File) -> io::Result<bool> {
    only_user(dir, REPLACE, false)
}

/// Access rules for the user, administrators and the system. Contents inherit them. `more` adds rules.
fn private_rules(more: &str) -> io::Result<Descriptor> {
    let user = user()?;
    let mut text = null_mut();
    // SAFETY: valid SID, and the string is released with LocalFree.
    check(unsafe { ConvertSidToStringSidW(sid(&user), &mut text) })?;
    let text = Descriptor(text.cast());
    // SAFETY: a NUL-terminated string from the call above.
    let id = unsafe {
        let start = text.0.cast::<u16>();
        let len = (0..).take_while(|&i| *start.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(start, len))
    };
    let rules = format!("O:{id}D:P(A;OICI;FA;;;{id})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA){more}\0");
    let rules: Vec<u16> = rules.encode_utf16().collect();
    let mut held = Descriptor(null_mut());
    // SAFETY: NUL-terminated rules. The descriptor is released with LocalFree.
    check(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rules.as_ptr(),
            SDDL_REVISION_1,
            &mut held.0,
            null_mut(),
        )
    })?;
    Ok(held)
}

/// Creates a folder that only the user, administrators and the system can open. Fails if it exists.
pub fn create_dir(path: &Path) -> io::Result<()> {
    let held = private_rules("")?;
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: held.0,
        bInheritHandle: 0,
    };
    // SAFETY: NUL-terminated path, and the descriptor outlives the call.
    check(unsafe { CreateDirectoryW(wide(path).as_ptr(), &security) })
}

/// Lets everyone have `rights`, written as in an access rule.
#[cfg(test)]
pub fn share(path: &Path, rights: &str) -> io::Result<()> {
    let held = private_rules(&format!("(A;OICI;{rights};;;WD)"))?;
    // SAFETY: NUL-terminated path and a valid descriptor.
    check(unsafe {
        windows_sys::Win32::Security::SetFileSecurityW(wide(path).as_ptr(), DACL_SECURITY_INFORMATION, held.0)
    })
}

/// Creates a file with the access rules of its folder. Fails if it exists.
pub fn create_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// The name decides what is a program. Fails if the file is missing.
pub fn make_program(path: &Path) -> io::Result<()> {
    open_file(path).map(|_| ())
}

/// Whether the current user can create and replace entries in `dir`.
pub fn dir_writable(dir: &Path) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    static PROBE: AtomicU64 = AtomicU64::new(0);
    if !dir.is_dir() {
        return false;
    }
    let seq = PROBE.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(".siflux-write-probe-{}-{seq}", std::process::id()));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .attributes(FILE_ATTRIBUTE_HIDDEN)
        .open(&probe)
        .is_ok()
}

pub fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    file.seek_read(buf, at)
}

pub fn write_at(file: &File, buf: &[u8], at: u64) -> io::Result<usize> {
    file.seek_write(buf, at)
}

pub fn file_id(file: &File) -> io::Result<(u64, u64)> {
    // SAFETY: all-zero is valid for this plain Win32 structure.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `file` is open and `info` has the exact type expected.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    if info.nNumberOfLinks == 0 {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Directory removed"));
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok((u64::from(info.dwVolumeSerialNumber), index))
}

/// Folders cannot be locked, so this holds a file inside. Windows removes it with the process.
pub fn try_lock(dir: &Dir) -> io::Result<Option<File>> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .attributes(FILE_ATTRIBUTE_HIDDEN)
        .open(dir.join(".siflux-lock"))
        .map(Some)
}

/// NTFS keeps folder changes in its own journal.
pub fn sync(_: &File) -> io::Result<()> {
    Ok(())
}

/// Virus scanners, indexers and closing child processes briefly hold files, which blocks
/// renames and removals. Wait up to half a second.
pub fn patiently(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..25 {
        match action() {
            Err(e)
                if [ERROR_ACCESS_DENIED, ERROR_DIR_NOT_EMPTY, ERROR_SHARING_VIOLATION]
                    .map(|c| Some(c as i32))
                    .contains(&e.raw_os_error()) =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
    action()
}

pub fn rename_new(dir: &Dir, from: &str, to: &str) -> io::Result<()> {
    let (from, to) = (dir.join(from), dir.join(to));
    if to.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let (from, to) = (wide(&from), wide(&to));
    // SAFETY: NUL-terminated paths. Without flags an existing target is an error.
    patiently(|| check(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) }))
}

pub fn understood_by_tools(path: &Path) -> bool {
    let path: Vec<u16> = path.as_os_str().encode_wide().collect();
    let mut replaced = 0;
    // UTF-8 as the system's language has every letter, and does not accept the last argument.
    // SAFETY: takes no pointers.
    let replaced_at = if unsafe { GetACP() } == CP_UTF8 { null_mut() } else { &raw mut replaced };
    // SAFETY: the length of the path is exact, and an empty output only asks for the size.
    let size = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            if replaced_at.is_null() { 0 } else { WC_NO_BEST_FIT_CHARS },
            path.as_ptr(),
            path.len() as i32,
            null_mut(),
            0,
            null(),
            replaced_at,
        )
    };
    size > 0 && replaced == 0
}

pub fn check_tool_support() -> Result<(), String> {
    Ok(())
}

/// Year, month, day, hour and minute in the user's time zone.
pub fn local_time(seconds: i64) -> Option<[i32; 5]> {
    // SAFETY: localtime_s initializes the caller-owned value on success.
    let t = unsafe {
        let mut t = std::mem::MaybeUninit::uninit();
        if libc::localtime_s(t.as_mut_ptr(), &seconds) != 0 {
            return None;
        }
        t.assume_init()
    };
    Some([t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min])
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::{GetSecurityDescriptorDacl, GetSecurityDescriptorOwner};

    #[test]
    fn strip_verbatim_handles_disk_and_unc_paths() {
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\Users\Alice\sketch.ino")),
            PathBuf::from(r"C:\Users\Alice\sketch.ino")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\UNC\nas\projects\sketch.ino")),
            PathBuf::from(r"\\nas\projects\sketch.ino")
        );
        assert_eq!(strip_verbatim(Path::new(r"C:\SiFlux\sketch.ino")), PathBuf::from(r"C:\SiFlux\sketch.ino"));
    }

    #[test]
    fn compilers_only_open_names_in_the_systems_letters() {
        assert!(understood_by_tools(Path::new(r"C:\Users\A b\SiFlux")));
        // No code page of Windows except UTF-8 has both of these.
        // SAFETY: takes no pointers.
        let utf8 = unsafe { GetACP() } == CP_UTF8;
        assert_eq!(understood_by_tools(Path::new(r"C:\Users\Б日ü")), utf8);
    }

    #[test]
    fn only_rules_for_other_people_matter() {
        // The state for listing, changing and replacing entries, with one more rule.
        let state = |more: &str| {
            let held = private_rules(more).unwrap();
            let (mut owner, mut list, mut unused) = (null_mut(), null_mut(), 0);
            // SAFETY: a valid descriptor, and every pointer is a live local.
            unsafe {
                check(GetSecurityDescriptorDacl(held.0, &mut unused, &mut list, &mut unused)).unwrap();
                check(GetSecurityDescriptorOwner(held.0, &mut owner, &mut unused)).unwrap();
            }
            // SAFETY: both point into `held`.
            [(READ | WRITE, true), (WRITE, true), (REPLACE, false)]
                .map(|(rights, own)| unsafe { excludes_others(owner, list, rights, own) }.unwrap())
        };
        assert_eq!(state(""), [true; 3]);
        assert_eq!(state("(A;;0x1200a9;;;WD)"), [false, true, true]);
        // Authenticated users may add and change files, as on a second drive.
        assert_eq!(state("(A;;0x1301bf;;;AU)"), [false, false, true]);
        assert_eq!(state("(A;;FA;;;BU)"), [false; 3]);
        assert_eq!(state("(A;;GA;;;WD)"), [false; 3]);
        // Rules that take rights away, or give later contents to whoever creates them.
        assert_eq!(state("(D;;FA;;;WD)"), [true; 3]);
        assert_eq!(state("(A;OICIIO;FA;;;CO)"), [true; 3]);
        // New contents would be open to everyone.
        assert_eq!(state("(A;OICIIO;FA;;;WD)"), [false, false, true]);
        // No rules at all means that everyone may do everything.
        // SAFETY: a missing list is allowed.
        assert!(!unsafe { excludes_others(null_mut(), null_mut(), REPLACE, false) }.unwrap());
    }
}
