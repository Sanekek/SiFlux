//! esptool 3.0, which Arduino-ESP8266 brings along as a Python program. Uploads run a private copy of it.
use super::stage::Stage;
#[cfg(not(target_os = "linux"))]
use crate::live::{self, esp8266};
use crate::{Result, boards::Family, live::packages, platform::Reach, process};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

const TOOLS: &str = "esp8266/data/packages/esp8266/hardware/esp8266/3.1.2/tools";
#[cfg(not(target_os = "linux"))]
const PACKAGES: &str = "esp8266/data/packages/esp8266";

/// From the pinned archive of the core. esptool loads no other file.
#[cfg(target_os = "linux")]
#[rustfmt::skip]
const FILES: &[(&str, &str, &str)] = &[
    ("esptool", "esptool.py", "3890239b620be540e07963ebe689300faffc120b9909e80f1e20cc50a4cc872a"),
    ("pyserial", "serial/__init__.py", "5dec897fdef45a0eaf63eacda1e01d62e1e75490302584ae0238f75376592344"),
    ("pyserial", "serial/serialutil.py", "3c84f8c7c319f161a85d6f8db5bedc4f65255714589bdcbeee6f2daf65a17c0a"),
    ("pyserial", "serial/serialposix.py", "5d56f98513391e1766a1847a04e2e1202ced4172a152803ba1c823a149a9b6f9"),
    ("pyserial", "serial/tools/__init__.py", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("pyserial", "serial/tools/list_ports.py", "7830e8c888684b77fd0f7095a6d86a95052a891da5f97d154c618e063b8ce1ec"),
    ("pyserial", "serial/tools/list_ports_common.py", "c791c88211b8348cfe5dfe625fa1a4ef165f75e69db36b6a0ac7f226187721fb"),
    ("pyserial", "serial/tools/list_ports_linux.py", "5275355583f534923b27c667ee063e03699b8b596e81b159495ced7d7f0fd695"),
    ("pyserial", "serial/tools/list_ports_posix.py", "118a83e6445b9347f66b9b1c6914b8b605860729e4a551fbee36bf1ba4b75211"),
];

#[cfg(target_os = "macos")]
#[rustfmt::skip]
const FILES: &[(&str, &str, &str)] = &[
    ("esptool", "esptool.py", "3890239b620be540e07963ebe689300faffc120b9909e80f1e20cc50a4cc872a"),
    ("pyserial", "serial/__init__.py", "5dec897fdef45a0eaf63eacda1e01d62e1e75490302584ae0238f75376592344"),
    ("pyserial", "serial/serialutil.py", "3c84f8c7c319f161a85d6f8db5bedc4f65255714589bdcbeee6f2daf65a17c0a"),
    ("pyserial", "serial/serialposix.py", "5d56f98513391e1766a1847a04e2e1202ced4172a152803ba1c823a149a9b6f9"),
    ("pyserial", "serial/tools/__init__.py", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("pyserial", "serial/tools/list_ports.py", "7830e8c888684b77fd0f7095a6d86a95052a891da5f97d154c618e063b8ce1ec"),
    ("pyserial", "serial/tools/list_ports_common.py", "c791c88211b8348cfe5dfe625fa1a4ef165f75e69db36b6a0ac7f226187721fb"),
    ("pyserial", "serial/tools/list_ports_osx.py", "7a879f3068ae26a0be382bbd6805aaa895fbe701a5073a2a67a91d98c03cd8b3"),
    ("pyserial", "serial/tools/list_ports_posix.py", "118a83e6445b9347f66b9b1c6914b8b605860729e4a551fbee36bf1ba4b75211"),
];

#[cfg(windows)]
#[rustfmt::skip]
const FILES: &[(&str, &str, &str)] = &[
    ("esptool", "esptool.py", "3890239b620be540e07963ebe689300faffc120b9909e80f1e20cc50a4cc872a"),
    ("pyserial", "serial/__init__.py", "5dec897fdef45a0eaf63eacda1e01d62e1e75490302584ae0238f75376592344"),
    ("pyserial", "serial/serialutil.py", "3c84f8c7c319f161a85d6f8db5bedc4f65255714589bdcbeee6f2daf65a17c0a"),
    ("pyserial", "serial/serialwin32.py", "17681ea9a650120c71db1aae9b8881301a40d38c47b34bb0da050e3f5bfbbe00"),
    ("pyserial", "serial/win32.py", "964eaba1df661e4ab381c8666aa077ca08939260164cd434d0827df39663bd32"),
    ("pyserial", "serial/tools/__init__.py", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("pyserial", "serial/tools/list_ports.py", "7830e8c888684b77fd0f7095a6d86a95052a891da5f97d154c618e063b8ce1ec"),
    ("pyserial", "serial/tools/list_ports_common.py", "c791c88211b8348cfe5dfe625fa1a4ef165f75e69db36b6a0ac7f226187721fb"),
    ("pyserial", "serial/tools/list_ports_windows.py", "53813370e02253ae8b5a83dd317236a0e3382c2779bcac0edc381e4d3e8cdea7"),
    ("pyserial", "serial/urlhandler/__init__.py", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("pyserial", "serial/urlhandler/protocol_socket.py", "428b5a1c23ddeadf74dd6ffd7dad8bbffe6e125ab49e88abd828b5d1af7ced73"),
];

/// Runs in the upload folder. Python ignores its settings and packages of the user, and writes nothing there.
/// The tool gives the chip only 50 ms for one of its answers and fails after that. A USB-UART chip can take
/// 16 ms of them and the way through SiFlux 20.
#[cfg(target_os = "linux")]
const LAUNCHER: &[u8] = b"#!/usr/bin/env -S python3 -I -B -u -W ignore
import sys
sys.path.insert(0, \".\")
import esptool
esptool.MEM_END_ROM_TIMEOUT = 0.5
esptool._main()
";

#[cfg(not(target_os = "linux"))]
const SCRIPT: &[u8] = b"import sys
sys.path.insert(0, \".\")
import esptool
esptool.MEM_END_ROM_TIMEOUT = 0.5
esptool._main()
";

#[cfg(not(target_os = "linux"))]
fn python_path(root: &Path) -> PathBuf {
    live::tool(&root.join(PACKAGES), esp8266::PYTHON)
}

/// Program and leading flags to run the staged esptool 3.0 launcher.
pub(super) fn command(root: &Path, work: &Path) -> (PathBuf, Vec<&'static str>) {
    #[cfg(target_os = "linux")]
    {
        let _ = root;
        (work.join("esptool"), Vec::new())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = work;
        (python_path(root), vec!["-I", "-B", "-u", "-W", "ignore", "launcher.py"])
    }
}

/// Puts the tool into the upload folder. It starts like the esptool for ESP32 chips.
pub(super) fn stage(control: &process::Control, root: &Path, work: &Stage, deadline: Instant) -> Result<()> {
    let folders: &[&str] =
        if cfg!(windows) { &["serial", "serial/tools", "serial/urlhandler"] } else { &["serial", "serial/tools"] };
    for folder in folders {
        work.folder(folder)?;
    }
    for &(package, name, digest) in FILES {
        let path = root.join(TOOLS).join(package).join(name);
        work.write(name, &packages::read_file(Family::Esp8266, &path, digest)?, false)?;
    }
    #[cfg(target_os = "linux")]
    work.write("esptool", LAUNCHER, true)?;
    #[cfg(not(target_os = "linux"))]
    {
        packages::read_file(Family::Esp8266, &python_path(root), esp8266::PYTHON_SHA256)?;
        work.write("launcher.py", SCRIPT, false)?;
    }
    check(control, root, work.path(), deadline)
}

/// Fails unless the Python runtime can run the tool. The upload itself would only find out after it
/// restarted the board.
fn check(control: &process::Control, root: &Path, work: &Path, deadline: Instant) -> Result<()> {
    let (program, mut args) = command(root, work);
    args.push("version");
    let logs = process::run(control, root, work, &program, Reach::Everything, &args, deadline);
    control.check(deadline)?;
    if logs.is_ok_and(|logs| logs[0].bytes.starts_with(b"esptool.py v3.0")) {
        return Ok(());
    }
    Err(if cfg!(target_os = "linux") {
        "The upload tool for ESP8266 boards does not run with the python3 of your system. Update or reinstall python3, then upload again."
    } else {
        "The bundled Python 3 for ESP8266 uploads did not run. Remove ESP8266 boards in Tools → Compiler setup, then install them again."
    }
    .into())
}

#[cfg(all(test, target_os = "linux"))]
pub(super) mod tests;

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn launcher_command_matches_platform() {
        let (root, work) = (Path::new("tools"), Path::new("work"));
        let (program, args) = command(root, work);
        #[cfg(target_os = "linux")]
        {
            assert_eq!(program, work.join("esptool"));
            assert!(args.is_empty());
        }
        #[cfg(not(target_os = "linux"))]
        {
            assert_eq!(program, live::tool(&root.join("esp8266/data/packages/esp8266"), esp8266::PYTHON));
            assert_eq!(args, ["-I", "-B", "-u", "-W", "ignore", "launcher.py"]);
        }
    }

    #[test]
    fn stage_rejects_missing_esp8266_tools() {
        let base = crate::platform::Dir::open(&std::env::temp_dir()).unwrap().location().unwrap();
        let root = base.join(crate::live::new_id("esptool3-miss").unwrap());
        crate::platform::create_dir(&root).unwrap();
        let work = Stage::create(&root).unwrap();
        let error =
            stage(&process::Control::default(), &root, &work, Instant::now() + std::time::Duration::from_secs(5))
                .unwrap_err()
                .to_string();
        assert!(error.contains("ESP8266 compiler is damaged"), "{error}");
        drop(work);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
