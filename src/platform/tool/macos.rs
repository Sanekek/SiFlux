//! macOS Seatbelt (`sandbox-exec`) confinement for `Reach::Only` builds and simulators.
//! Denies all filesystem writes, network/Unix sockets, serial devices and arbitrary Mach services
//! by default, allowing reads/execution only on standard macOS/Xcode/Rosetta system paths and
//! explicitly granted tool/project folders, and writes only inside the private staging home and
//! explicit `write` folders.
use std::{
    fs, io,
    path::{Path, PathBuf},
};
#[cfg(target_os = "macos")]
use std::{
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::OnceLock,
};

#[cfg(target_os = "macos")]
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

#[cfg(target_os = "macos")]
pub fn limits_files() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| Path::new(SANDBOX_EXEC).is_file())
}

#[cfg(target_os = "macos")]
pub fn limits_sockets() -> bool {
    limits_files()
}

#[cfg(target_os = "macos")]
pub fn confined_command(profile: &str, program: &Path) -> Command {
    let mut cmd = Command::new(SANDBOX_EXEC);
    cmd.args(["-p", profile]).arg(program).stdin(Stdio::null()).process_group(0);
    cmd
}

fn escape_scheme_path(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Non-UTF-8 path in macOS sandbox"))?;
    if text.is_empty() || !text.starts_with('/') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "macOS sandbox path must be absolute"));
    }
    // Apple libsandbox rejects `(subpath "/foo/")` with a trailing slash.
    let trimmed = if text == "/" { "/" } else { text.trim_end_matches('/') };
    if trimmed.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid root path in macOS sandbox"));
    }
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_control() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Control character in macOS sandbox path"));
        }
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    Ok(out)
}

/// Resolves symlinks on the longest existing ancestor so paths under `/var` or `/tmp`
/// still resolve to `/private/var` or `/private/tmp` even before the target exists.
fn canonicalize_best_effort(path: &Path) -> Option<PathBuf> {
    if let Ok(canon) = fs::canonicalize(path) {
        return Some(canon);
    }
    let mut tail = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else { break };
        if let Ok(mut resolved) = fs::canonicalize(parent) {
            for part in tail.into_iter().rev() {
                resolved.push(part);
            }
            return Some(resolved);
        }
        cur = parent;
    }
    None
}

fn push_rule(out: &mut String, action: &str, path: &Path, literal: bool) -> io::Result<()> {
    let filter = if literal { "literal" } else { "subpath" };
    let raw = escape_scheme_path(path)?;
    if raw == "/" && action.contains("file-write*") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Refusing writable root in macOS sandbox"));
    }
    out.push_str(&format!("(allow {action} ({filter} \"{raw}\"))\n"));
    if let Some(canon) = canonicalize_best_effort(path) {
        let resolved = escape_scheme_path(&canon)?;
        if resolved != raw {
            if resolved == "/" && action.contains("file-write*") {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Refusing writable root in macOS sandbox",
                ));
            }
            out.push_str(&format!("(allow {action} ({filter} \"{resolved}\"))\n"));
        }
    }
    Ok(())
}

/// Builds a deny-by-default Seatbelt profile for one tool invocation.
pub(super) fn build_profile(program: &Path, home: &Path, read: &[&Path], write: &[&Path]) -> io::Result<String> {
    let mut profile = String::from(
        "(version 1)\n\
         (deny default)\n\
         (allow process-fork)\n\
         (allow signal (target same-sandbox))\n\
         (allow process-info* (target same-sandbox))\n\
         (allow sysctl-read)\n\
         (allow mach-lookup\n\
           (global-name \"com.apple.system.logger\")\n\
           (global-name \"com.apple.system.notification_center\")\n\
           (global-name \"com.apple.bsd.dirhelper\")\n\
           (global-name \"com.apple.oahd\")\n\
           (global-name \"com.apple.oahd-root-helper\"))\n\
         (allow ipc-posix-shm-read-data (ipc-posix-name \"apple.shm.notification_center\"))\n\
         (allow file-read-metadata)\n\
         (allow file-read-data (literal \"/\"))\n\
         (allow file-read* file-map-executable process-exec*\n\
           (subpath \"/System\")\n\
           (subpath \"/usr/lib\")\n\
           (subpath \"/usr/bin\")\n\
           (subpath \"/usr/share\")\n\
           (subpath \"/usr/libexec\")\n\
           (subpath \"/bin\")\n\
           (subpath \"/sbin\")\n\
           (subpath \"/Library/Apple\")\n\
           (subpath \"/Library/Developer/CommandLineTools\")\n\
           (subpath \"/Applications/Xcode.app\")\n\
           (subpath \"/private/var/db/dyld\")\n\
           (subpath \"/private/var/db/oah\"))\n\
         (allow file-read*\n\
           (literal \"/private/etc/localtime\")\n\
           (literal \"/etc/localtime\")\n\
           (subpath \"/private/var/db/timezone\")\n\
           (literal \"/dev/null\")\n\
           (literal \"/dev/zero\")\n\
           (literal \"/dev/random\")\n\
           (literal \"/dev/urandom\")\n\
           (literal \"/dev/dtracehelper\")\n\
           (subpath \"/dev/fd\"))\n\
         (allow file-write*\n\
           (literal \"/dev/null\")\n\
           (literal \"/dev/zero\")\n\
           (literal \"/dev/dtracehelper\"))\n\
         (allow file-ioctl (literal \"/dev/dtracehelper\"))\n",
    );

    if let Ok(meta) = fs::metadata(program) {
        push_rule(&mut profile, "file-read* file-map-executable process-exec*", program, !meta.is_dir())?;
    } else {
        push_rule(&mut profile, "file-read* file-map-executable process-exec*", program, true)?;
    }

    for path in read {
        let is_file = fs::metadata(path).is_ok_and(|m| !m.is_dir());
        push_rule(&mut profile, "file-read* file-map-executable process-exec*", path, is_file)?;
    }

    for path in write.iter().chain([&home]) {
        let is_file = fs::metadata(path).is_ok_and(|m| !m.is_dir());
        push_rule(&mut profile, "file-read* file-write* file-map-executable process-exec*", path, is_file)?;
    }

    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seatbelts_escape_paths_strip_trailing_slashes_and_stay_scoped() {
        let profile = build_profile(
            Path::new("/tools/avr \"g++\"\\bin"),
            Path::new("/tmp/home/"),
            &[Path::new("/tools/core/")],
            &[Path::new("/tmp/out/")],
        )
        .unwrap();
        assert!(profile.contains("(deny default)"));
        assert!(!profile.contains("network"));
        assert!(!profile.contains("(subpath \"/dev\")"));
        assert!(!profile.contains("(allow mach-lookup)\n"));
        assert!(!profile.contains("(allow process-exec*)\n"));
        assert!(profile.contains(
            r#"(allow file-read* file-map-executable process-exec* (literal "/tools/avr \"g++\"\\bin"))"#
        ));
        assert!(
            profile.contains(r#"(allow file-read* file-map-executable process-exec* (subpath "/tools/core"))"#)
        );
        assert!(profile.contains(
            r#"(allow file-read* file-write* file-map-executable process-exec* (subpath "/tmp/home"))"#
        ));
        assert!(
            profile.contains(
                r#"(allow file-read* file-write* file-map-executable process-exec* (subpath "/tmp/out"))"#
            )
        );

        assert!(build_profile(Path::new("/bad\npath"), Path::new("/tmp/home"), &[], &[]).is_err());
        assert!(build_profile(Path::new("/ok"), Path::new("/bad\rhome"), &[], &[]).is_err());
        assert!(build_profile(Path::new("relative/bin"), Path::new("/tmp/home"), &[], &[]).is_err());
        assert!(build_profile(Path::new("/ok"), Path::new("/"), &[], &[]).is_err());
    }
}
