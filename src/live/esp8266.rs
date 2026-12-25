//! Builds for ESP8266 boards on every system. SiFlux has no simulator for them.
use super::*;
#[cfg(target_os = "linux")]
use crate::desktop::ports::upload::Firmware;

const PACKAGES: &str = "data/packages/esp8266";
/// How the compiler asks for `bits/messages_members.h` of its C++ library, after the tool folder:
/// `esp8266/data/packages/…/bin/../lib/gcc/xtensa-lx106-elf/10.3.0/../../../../xtensa-lx106-elf/include/c++/…`.
pub(super) const LONGEST_PATH: usize = 206;
const CORE: &str = "hardware/esp8266/3.1.2";
const COMPILER: &str = "tools/xtensa-lx106-elf-gcc/3.1.0-gcc10.3-e5f9fec/bin/xtensa-lx106-elf-g++";
/// Runs the build steps of the core. On Linux it only starts the Python of the system.
const PYTHON: &str = "tools/python3/3.7.2-post1/python3";

const COMPILER_SHA256: &str = if cfg!(windows) {
    "ac810fe7a99f54f29db711d2da8f9effe10afb6485a33eb255cce84a02edeaec"
} else if cfg!(target_os = "macos") {
    "b0535b6cf6f65254fd7a2baf21b3b170862bf6972364fb6ff014ad69d6c3254a"
} else {
    "73e00b9ece949c2d8c7cec41696cf3425c40577b07c5238c9328c6e35c90c5df"
};
const PYTHON_SHA256: &str = if cfg!(windows) {
    "4695914575f30e2ffe1807bf6a032eaebe241809abf97f65f161b7d0ff0031c9"
} else if cfg!(target_os = "macos") {
    "41cdb4be230415f56a10d80ddc4e2755e2593530f5ba6ed80056f585dcad282a"
} else {
    "0c60297a6c18c6ee76009ad52cbe6af15ac0ba474bd7337251651501487ce385"
};

#[rustfmt::skip]
const FILES: [(&str, &str); 9] = [
    ("boards.txt", "c692b92f15f076d8ce0d81c5b1caf45306897af97c37a10a279b85d6e5eeef60"),
    ("platform.txt", "cb5802e844f15398579102703e0b339101309648a75037cf9e556cd9fe772cff"),
    ("bootloaders/eboot/eboot.elf", "814875af83e57a794c164a799fb9f08e931e687bc0fb99989ab52ae2aa5e7e99"),
    ("tools/cp.py", "640f9d5a6e413d5b4827f5225c8ebc4ac931e39acd901bbd2d5bf19398501346"),
    ("tools/elf2bin.py", "3e0bc208e0c783eca57a29829eb9b0d30731163154215d97b6c7d79206f367b4"),
    ("tools/mkbuildoptglobals.py", "5f8514bfe0fe3adc19ae61ce7ad8711e47ae13bd93d07590ad7fdc3605253203"),
    ("tools/mkdir.py", "7de725b9f64ea4fa0c4bb047f3273767f89f8845125c57ea3c490ec109a0859c"),
    ("tools/signing.py", "8c3fa02d2bbae80bc2b1363c7c4e248347aca91282103d3bece2de1a57099eb4"),
    ("tools/sizes.py", "e71e7c0a9b4b4cf9258d454924db918f20131b224f368a62833abc281f19cf94"),
];

pub(super) fn preflight(root: &Path, board: Board) -> Result<()> {
    packages::check(root, Family::Esp8266)?;
    let packages = data_root(root, board).join(PACKAGES);
    let core = packages.join(CORE);
    packages::check_core(Family::Esp8266, &core, &FILES)?;
    let (variant, digest) = match board.id {
        "nodemcu" => ("nodemcu", "c4c9624b5cd95f10fd76c00a098353f91d1eb6da6e5fc34a15e0a35ee5b54dda"),
        "d1-mini" => ("d1_mini", "d2034377294f91c7f840a5e250737ac6c523585cfa0a0f7bf8e50d48a66fff63"),
        "esp8266" => ("generic", "c2fc45c99aa91d6429e318f8725bd1471b82c903dfc661436213347a98366d9f"),
        _ => return Err("Unsupported ESP8266 profile".into()),
    };
    for (path, digest) in [
        (core.join("variants").join(variant).join("pins_arduino.h"), digest),
        (tool(&packages, COMPILER), COMPILER_SHA256),
        (tool(&packages, PYTHON), PYTHON_SHA256),
    ] {
        packages::check_file(Family::Esp8266, &path, digest)?;
    }
    // Every build includes this file. The core makes it, and only fills it for flags that SiFlux refuses.
    match core.join("cores/esp8266/CommonHFile.h").symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(found) if found.is_file() && found.len() == 0 => Ok(()),
        _ => Err("The ESP8266 compiler is damaged: CommonHFile.h has content. Remove it in Tools → Compiler setup, then install it again.".into()),
    }
}

/// The boot program takes the first sector. The header of the sketch comes after it.
const SKETCH: usize = 0x1000;
/// Where the core stores the length of the whole file and its CRC.
const LENGTH: usize = SKETCH + 16;
/// What the file has beside the parts that count for the flash limit: the first sector, the headers of the
/// sketch and its parts, the checksum and what fills up its last line.
const EXTRA: u64 = 0x1000 + 64;

/// The CRC that the boot program computes, with zeros in the place of the length and the CRC.
fn crc(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for (at, &byte) in bytes.iter().enumerate() {
        let byte = if (LENGTH..LENGTH + 8).contains(&at) { 0 } else { byte };
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc >> 31 == 1 { crc << 1 ^ 0x04c1_1db7 } else { crc << 1 };
        }
    }
    crc
}

fn check_image(bytes: &[u8]) -> Result<()> {
    let word = |at: usize| {
        let word = bytes.get(at..at + 4).and_then(|word| word.try_into().ok());
        word.map(u32::from_le_bytes).ok_or("The ESP8266 program is too short. Build it again.")
    };
    if [0, SKETCH].iter().any(|&start| bytes.get(start) != Some(&0xe9)) {
        return Err("The ESP8266 program has an unexpected header. Build it again.".into());
    }
    if word(LENGTH)? as usize != bytes.len() || word(LENGTH + 4)? != crc(bytes) {
        return Err("The ESP8266 program has another length or checksum than it says. Build it again.".into());
    }
    Ok(())
}

/// What an upload writes, for the person who approves it.
pub(crate) fn prepare_firmware(board: Board, image: &[u8]) -> Result<Value> {
    if board.family() != Family::Esp8266 || image.len() as u64 > board.flash_limit() + EXTRA {
        return Err("The program does not fit this board. Choose the right board, then build again.".into());
    }
    check_image(image)?;
    Ok(json!({
        "schema": 1,
        "board": board.fqbn(),
        "mcu": "esp8266",
        "chip_erase": false,
        "regions": [{
            "memory": "flash",
            "role": "application",
            "offset": 0,
            "bytes_half_open": [0, image.len()],
            "sha256": sha(image),
        }]
    }))
}

/// What the linker and Arduino CLI mean when something is too big. The linker looks at each part of the
/// program, Arduino CLI at all that goes into flash.
const FULL: [(&[&str], &str); 3] = [
    (
        &["irom0_0_seg", "text section exceeds available space"],
        "The program is too big for this board. Use fewer or smaller libraries.",
    ),
    (
        &["dram0_0_seg", "data section exceeds available space"],
        "The variables are too big for the memory of this board. Make them smaller, or keep fixed data in flash with PROGMEM.",
    ),
    (&["iram1_0_seg"], "Too much code has to stay in memory. Mark only functions for interrupts with IRAM_ATTR."),
];

/// Newer versions of Python warn about the scripts of the core. The user cannot do anything about it.
fn without_python_warnings(log: &mut process::Log) {
    let text = String::from_utf8_lossy(&log.bytes);
    let mut lines = text.split_inclusive('\n');
    let mut kept = String::new();
    while let Some(line) = lines.next() {
        if line.contains(".py:") && line.contains("Warning: ") {
            // The line of the script comes after it.
            lines.next();
        } else {
            kept.push_str(line);
        }
    }
    log.bytes = kept.into_bytes();
}

pub(super) fn build(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    sketch: &crate::desktop::Sketch,
    run: &str,
    hashes: Value,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(300);
    control.check(deadline)?;
    let board = sketch.board;
    preflight(root, board)?;
    let source = sketch.source.as_bytes();
    // The core leaves this open, so that Arduino CLI could not say how full the flash is.
    let limit = format!("upload.maximum_size={}", board.flash_limit());
    let properties = [limit.as_str()];
    let compiled =
        run_compiler(control, root, dir, source, &sketch.tabs, &sketch.libraries, board, &properties, deadline);
    let Compiled { mut logs, ms, build, core_reused } = compiled.map_err(|e| {
        let full = FULL.iter().find(|(messages, _)| failed_with(control, messages));
        full.map_or(e, |(_, message)| (*message).into())
    })?;
    let work = dir.join("work");
    let path = build.join("blink.ino.bin");
    check_unlinked(&path)?;
    let image = read(&path, board.flash_limit() + EXTRA)?;
    check_image(&image)?;
    fs::write(dir.join("blink.ino.bin"), &image)?;
    let mut result = json!({"schema":1,"run":run,"board":board.fqbn(),"source_sha256":hashes,
        "cli_sha256":CLI_SHA256,"core":"esp8266:esp8266@3.1.2","build_args":board.args(&properties),
        "archives_sha256":sha(packages::note(Family::Esp8266).as_bytes()),
        "compile_ms":ms,"core_reused":core_reused,"compile_logs":logs,"flash_bytes":image.len(),
        "flash_sha256":sha(&image),"artifact":"blink.ino.bin","simulation_requested":false});
    if control.diagnostics.is_some() {
        without_python_warnings(&mut logs[1]);
        result["compiler_output"] = json!(process::redact_compiler_output(&logs, &data_root(root, board), &work));
    }
    #[cfg(target_os = "linux")]
    {
        result["firmware"] = prepare_firmware(board, &image)?;
    }
    write_json(dir, "build.json", &result)?;
    fs::remove_dir_all(work)?;
    control.check(deadline)?;
    #[cfg(target_os = "linux")]
    hand_over(control, Firmware::esp8266(board, image))?;
    fs::remove_file(dir.join("incomplete"))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Vec<u8> {
        let mut bytes = vec![0x5a; SKETCH + 64];
        (bytes[0], bytes[SKETCH]) = (0xe9, 0xe9);
        let length = bytes.len() as u32;
        bytes[LENGTH..LENGTH + 4].copy_from_slice(&length.to_le_bytes());
        let sum = crc(&bytes);
        bytes[LENGTH + 4..LENGTH + 8].copy_from_slice(&sum.to_le_bytes());
        bytes
    }

    #[test]
    fn only_a_complete_program_counts() {
        let good = image();
        check_image(&good).unwrap();
        // Text with a known sum.
        assert_eq!(crc(b"123456789"), 0x0376_e6e7);
        for length in [0, 1, SKETCH, SKETCH + 1, LENGTH + 4, LENGTH + 7, good.len() - 1] {
            assert!(check_image(&good[..length]).is_err(), "{length}");
        }
        assert!(check_image(&[good.as_slice(), &[0]].concat()).is_err());
        for at in [0, 1, SKETCH, SKETCH + 1, LENGTH, LENGTH + 4, good.len() - 1] {
            let mut bad = good.clone();
            bad[at] ^= 1;
            assert!(check_image(&bad).is_err(), "{at}");
        }
    }

    #[test]
    fn an_upload_names_the_program_and_its_board() {
        let good = image();
        for id in ["nodemcu", "d1-mini", "esp8266"] {
            let board = boards::find(id).unwrap();
            let manifest = prepare_firmware(board, &good).unwrap();
            assert_eq!((&manifest["mcu"], &manifest["board"]), (&json!("esp8266"), &json!(board.fqbn())));
            let region = json!({"memory":"flash","role":"application","offset":0,
                "bytes_half_open":[0, good.len()],"sha256":sha(&good)});
            assert_eq!(manifest["regions"], json!([region]));
            let mut large = vec![0; (board.flash_limit() + EXTRA) as usize + 1];
            large[..good.len()].copy_from_slice(&good);
            assert!(prepare_firmware(board, &large).unwrap_err().to_string().contains("does not fit"));
        }
        assert!(prepare_firmware(boards::find("esp32").unwrap(), &good).is_err());
        assert!(prepare_firmware(boards::find("d1-mini").unwrap(), &good[1..]).is_err());
    }

    #[test]
    fn warnings_about_the_core_stay_out_of_the_log() {
        let text = "blink.ino:1:2: warning: unused\n<tools>/elf2bin.py:54: SyntaxWarning: \"\\s\" is odd\n  words = 1\n\
                    . Code in flash\r\n<tools>/elf2bin.py:73: DeprecationWarning: old";
        let mut log = process::Log { bytes: text.into(), discarded_bytes: 0 };
        without_python_warnings(&mut log);
        assert_eq!(log.bytes, b"blink.ino:1:2: warning: unused\n. Code in flash\r\n");
    }

    #[test]
    fn missing_tools_say_where_to_get_them() {
        // Short enough for Windows.
        let missing = std::env::temp_dir().join(&new_id("").unwrap()[..9]);
        for board in crate::boards::fixed().filter(|board| board.family() == Family::Esp8266) {
            let error = preflight(&missing, board).unwrap_err().to_string();
            assert!(error.contains("ESP8266 boards is missing. Install it in Tools"), "{error}");
        }
        assert!(!missing.exists());
    }
}
