//! esptool 3.0, which Arduino-ESP8266 brings along as a Python program. Uploads run a private copy of it.
use super::stage::Stage;
use crate::{Result, boards::Family, live::packages, platform::Reach, process};
use std::{path::Path, time::Instant};

const TOOLS: &str = "esp8266/data/packages/esp8266/hardware/esp8266/3.1.2/tools";
/// From the pinned archive of the core. esptool loads no other file.
#[rustfmt::skip]
const FILES: [(&str, &str, &str); 9] = [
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

/// Runs in the upload folder. Python ignores its settings and packages of the user, and writes nothing there.
/// The tool gives the chip only 50 ms for one of its answers and fails after that. A USB-UART chip can take
/// 16 ms of them and the way through SiFlux 20.
const LAUNCHER: &[u8] = b"#!/usr/bin/env -S python3 -I -B -u -W ignore
import sys
sys.path.insert(0, \".\")
import esptool
esptool.MEM_END_ROM_TIMEOUT = 0.5
esptool._main()
";

/// Puts the tool into the upload folder. It starts like the esptool for ESP32 chips.
pub(super) fn stage(control: &process::Control, root: &Path, work: &Stage, deadline: Instant) -> Result<()> {
    for folder in ["serial", "serial/tools"] {
        work.folder(folder)?;
    }
    for (package, name, digest) in FILES {
        let path = root.join(TOOLS).join(package).join(name);
        work.write_mode(name, &packages::read_file(Family::Esp8266, &path, digest)?, 0o400)?;
    }
    work.write_mode("esptool", LAUNCHER, 0o500)?;
    check(control, root, work.path(), deadline)
}

/// Fails unless the Python of this computer can run the tool. The upload itself would only find out after it
/// restarted the board.
fn check(control: &process::Control, root: &Path, work: &Path, deadline: Instant) -> Result<()> {
    let logs = process::run(control, root, work, &work.join("esptool"), Reach::Everything, &["version"], deadline);
    control.check(deadline)?;
    if logs.is_ok_and(|logs| logs[0].bytes.starts_with(b"esptool.py v3.0")) {
        return Ok(());
    }
    Err("The upload tool for ESP8266 boards does not run with the python3 of your system. Update or reinstall python3, then upload again.".into())
}

#[cfg(test)]
pub(super) mod tests;
