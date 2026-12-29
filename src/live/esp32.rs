//! Desktop ESP32 application builds. Simulation needs Linux for now; no device access.
use super::*;
pub(crate) mod qemu;

/// Longest path opened by `esp-rv32` relative to the tool folder:
/// `esp32/data/packages/…/bin/../lib/gcc/riscv32-esp-elf/14.2.0/../../../../riscv32-esp-elf/include/c++/…`.
pub(super) const LONGEST_PATH: usize = 208;

const GEN_PART: (&str, &str) = if cfg!(windows) {
    ("tools/gen_esp32part.exe", "f45c4726611870fcfd6f5e8c47c55b11fe61b782cee23b9985170f9bbeba81b1")
} else {
    ("tools/gen_esp32part.py", "b82195fe2ff6b0841a8c8927e07cc90efc31695168f4c6b776194fa9b4f2950c")
};
const RV32_SHA256: &str = if cfg!(windows) {
    "8dc9eeb8a7f3908baf0e7a7b2374dae7fe830dc79d005454136c3f8689905687"
} else if cfg!(target_os = "macos") {
    "d2bf984231d1513fee6a13c21c3da569a2f82844a5509816d6c79afb26643233"
} else {
    "13976d952160abd3f9a711b0d92733bc182753766cf905c94f2c36c5f40d6554"
};
const X32_SHA256: &str = if cfg!(windows) {
    "89b89fd786af7dcce46388476c7592bc867db24d4e53947fa547f8db346eb825"
} else if cfg!(target_os = "macos") {
    "a74434aa9be158155bd6e6cc0772780031d2f5fa13458f9e9ce4b8e19b331306"
} else {
    "eab5c333330a4c6fbbcc789a3d833f8068c8cd75ff10ce4c708c625020b9cb65"
};

pub(crate) fn preflight_esp(root: &Path, board: Board) -> Result<()> {
    packages::check(root, Family::Esp32)?;
    let esp = data_root(root, board);
    let packages = esp.join("data/packages/esp32");
    let core = packages.join("hardware/esp32/3.3.12");
    let verify = |path: &Path, expected: &str| packages::check_file(Family::Esp32, path, expected);
    packages::check_core(
        Family::Esp32,
        &core,
        &[
            ("boards.txt", "31c820f215889dfb1da31fc437c59f6a5684f483de84f867942f9bcbf4828f37"),
            ("platform.txt", "a205ad3ee8db95e95b4ba2419413af78dfb79145782ac847146f1396e875b187"),
            GEN_PART,
        ],
    )?;
    verify(&tool(&packages, "tools/esptool_py/5.3.1/esptool"), ESPTOOL_SHA256)?;
    if matches!(board.pins, Pins::Esp32(5 | 13, _)) {
        verify(&tool(&packages, "tools/esp-rv32/2601/bin/riscv32-esp-elf-g++"), RV32_SHA256)?;
    } else {
        verify(&tool(&packages, "tools/esp-x32/2601/bin/xtensa-esp-elf-g++"), X32_SHA256)?;
    }
    let space = board.space().ok_or("Unsupported ESP32 profile")?;
    verify(&core.join("tools/partitions").join(space.file), space.sha256)?;
    let (variant, digest) = match board.id {
        "esp32" | "esp32cam" => ("esp32", "4468b01f68155d1f5c8144c336ff1a702adfcd216e90528e52008f32d259cfd2"),
        "esp32s2" => ("esp32s2", "a7f9e86b1d787a78776002d36e78300c8bcb1667ea97837d9f567daa06f6113e"),
        "esp32s3" => ("esp32s3", "fe230e638996db32a1e4ea8a3ea43a7ed1b3197070898b8b5a0adbbf8eeb2c5d"),
        "esp32c3" => ("esp32c3", "d8d56d687a293fa3a63a9f4ef1cd8f1eb2d9ff8f69424e60c37291e0f6eff7e0"),
        "esp32c6" => ("esp32c6", "bc5ca79ead7b098eed0c2edc697426575a524cfa3a3cc8c34e1c54b71958ec4b"),
        "nodemcu-32s" => ("nodemcu-32s", "f0800256f0b16691b20c7bb93ac83cb18efe76c3d13c125c0e12a1b39838edd9"),
        "esp32doit-devkit-v1" => {
            ("doitESP32devkitV1", "16027150f1a7fdb055f23d1d59fba3490f93b204d81a5cb2b765676bb248b522")
        }
        "lolin32" => ("lolin32", "1d12842af264352bc17a2882c2575b13433d0643f0e02272aaa5a137dc9fa257"),
        "c3-supermini" => {
            ("makergo_c3_supermini", "36cb4e5288a1bcc49ebf4a3e0175ba1bf25cc752b13b530ea38a46faa21a4aed")
        }
        "c6-supermini" => {
            ("makergo_c6_supermini", "f6b592f6f56e7d812204a5ed299fffb9fb668d140df74ad645ee570f6c81ad25")
        }
        "xiao-c3" => ("XIAO_ESP32C3", "3ca43dbbba1c26f8612ac63331cb76679ba6528ea6d3610d5017a0a656be3056"),
        "xiao-c6" => ("XIAO_ESP32C6", "9cdb00a2ef0a3e95826e99cb8b581780cd1ef9db14750a59059be7043dab0360"),
        "xiao-s3" => ("XIAO_ESP32S3", "8da0bfde21f829ad1ecf90b20412f4870d5a4261a826fd05b688bc895497e11a"),
        "nano-esp32" => ("arduino_nano_nora", "1eca4aa0874410c22f1cc83fac655ec11254a084ab4bbd4f90ebd9d2f7cda7ae"),
        _ => return Err("Unsupported ESP32 profile".into()),
    };
    verify(&core.join("variants").join(variant).join("pins_arduino.h"), digest)
}

fn validate_image(bytes: &[u8], chip: u16) -> Result<()> {
    if bytes.len() < 64
        || bytes[0] != 0xe9
        || !(1..=16).contains(&bytes[1])
        || bytes[12..14] != chip.to_le_bytes()
        || bytes[23] != 1
    {
        return Err("Unexpected ESP32 application header or chip ID".into());
    }
    let (body, hash) = bytes.split_at(bytes.len() - 32);
    if digest::digest(&digest::SHA256, body).as_ref() != hash {
        return Err("Invalid ESP32 application digest".into());
    }
    Ok(())
}

pub(crate) const BOOT_APP0_SHA256: &str = "f94c5d786a7a8fab06ac5d10e33bf37711a6697636dc037559ea19cc410a17f0";
pub(crate) const ESPTOOL_VERSION: &str = "5.3.1";
pub(crate) const ESPTOOL_SHA256: &str = if cfg!(windows) {
    "a939e28fe2fbb53e65e46f0246a4d71b9fd6c052ef0e046182df4a4fe8bec946"
} else if cfg!(target_os = "macos") {
    "cb6109272050558582626b676b2bbf3737ed126df5faef373c5c66fae9c27097"
} else {
    "4be9c2060450b6a5add9d909e353b405bab40a4781ddd79cf9fa9eb92f3f6a40"
};

pub(crate) const fn chip_name(chip: u16) -> Option<&'static str> {
    match chip {
        0 => Some("esp32"),
        2 => Some("esp32s2"),
        5 => Some("esp32c3"),
        9 => Some("esp32s3"),
        13 => Some("esp32c6"),
        _ => None,
    }
}

// The pinned Arduino boards.txt places the S2 bootloader at the same
// offset as the original ESP32. Layout support alone cannot enable F5.
pub(crate) fn bootloader_offset(chip: u16) -> Result<usize> {
    match chip {
        0 | 2 => Ok(0x1000),
        5 | 9 | 13 => Ok(0),
        _ => Err("Unsupported virtual flash layout".into()),
    }
}

/// Validate all four ESP32 flash regions and bind their offsets, byte ranges,
/// and SHA-256 digests into the operator consent manifest.
pub(crate) fn prepare_firmware(
    board: Board,
    chip: u16,
    boot: &[u8],
    partitions: &[u8],
    ota: &[u8],
    app: &[u8],
) -> Result<Value> {
    prepare_firmware_with_ota_hash(board, chip, boot, partitions, ota, app, BOOT_APP0_SHA256)
}

fn prepare_firmware_with_ota_hash(
    board: Board,
    chip: u16,
    boot: &[u8],
    partitions: &[u8],
    ota: &[u8],
    app: &[u8],
    expected_ota: &str,
) -> Result<Value> {
    let mcu = chip_name(chip).ok_or("Unsupported ESP32 chip ID")?;
    let boot_offset = bootloader_offset(chip)?;
    validate_image(boot, chip)?;
    validate_image(app, chip)?;
    if sha(ota) != expected_ota {
        return Err("Unexpected ESP OTA data".into());
    }
    if boot.len() > 0x8000 - boot_offset
        || partitions.len() != 0xc00
        || partitions[64..72] != [0xaa, 0x50, 0, 0x10, 0, 0, 1, 0]
        || u64::from(u32::from_le_bytes(partitions[72..76].try_into()?)) != board.flash_limit()
        || ota.len() != 0x2000
        || app.len() as u64 > board.flash_limit()
    {
        return Err("Unexpected ESP32 flash layout".into());
    }
    // The bootloader refuses partitions that end after the flash it was made for.
    if 1 << (boot[3] >> 4) != board.flash_megabytes() {
        return Err("The ESP32 bootloader was made for another flash size".into());
    }
    let region = |role: &str, offset: usize, bytes: &[u8]| {
        json!({
            "memory": "flash",
            "role": role,
            "offset": offset,
            "bytes_half_open": [offset, offset + bytes.len()],
            "sha256": sha(bytes),
        })
    };
    Ok(json!({
        "schema": 1,
        "board": board.fqbn(),
        "mcu": mcu,
        "chip_id": chip,
        "chip_erase": false,
        "regions": [
            region("bootloader", boot_offset, boot),
            region("partitions", 0x8000, partitions),
            region("ota", 0xe000, ota),
            region("application", 0x10000, app),
        ]
    }))
}

// Assemble fresh virtual flash from the same four inputs as the pinned
// platform's merge-bin recipe. Never reuse writable flash across checks.
fn virtual_flash(
    megabytes: usize,
    chip: u16,
    boot: &[u8],
    partitions: &[u8],
    ota: &[u8],
    app: &[u8],
) -> Result<Vec<u8>> {
    let offset = bootloader_offset(chip)?;
    validate_image(boot, chip)?;
    validate_image(app, chip)?;
    // The third partition is app0 in every layout.
    if boot.len() > 0x8000 - offset
        || partitions.len() != 0xc00
        || partitions[64..72] != [0xaa, 0x50, 0, 0x10, 0, 0, 1, 0]
        || ota.len() != 0x2000
        || app.len() > u32::from_le_bytes(partitions[72..76].try_into()?) as usize
    {
        return Err("Unexpected ESP32 virtual flash layout".into());
    }
    let mut flash = vec![0xff; megabytes << 20];
    for (start, bytes) in [(offset, boot), (0x8000, partitions), (0xe000, ota), (0x10000, app)] {
        flash[start..start + bytes.len()].copy_from_slice(bytes);
    }
    Ok(flash)
}

pub(super) struct EspBuild {
    pub result: Value,
    #[cfg(target_os = "linux")]
    pub firmware: Option<crate::desktop::ports::upload::Firmware>,
}

/// QEMU has no USB. It shows what comes out of UART0.
const UART0: &str = "build.cdc_on_boot=0";
/// A Nano ESP32 fades its LED for a second before the sketch starts, to notice a second press of RST. The
/// simulator looks at the pins by then. These macros replace the call in its variant.cpp, but not the function.
const NO_LIGHT_SHOW: &str =
    r#"compiler.cpp.extra_flags="-Drgb_pulse_delay(x)=rgb_pulse_delay_##x()" "-Drgb_pulse_delay_()=(void)0""#;

pub(super) fn build(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    sketch: &crate::desktop::Sketch,
    chip: u16,
    run: &str,
    hashes: Value,
) -> Result<EspBuild> {
    let deadline = Instant::now() + Duration::from_secs(300);
    control.check(deadline)?;
    let board = sketch.board;
    preflight(root, board)?;
    let simulator = if sketch.simulate {
        let machine = qemu::machine(board.id).ok_or("No ESP simulator for this board")?;
        Some(qemu::preflight(root, machine, sketch.panel.is_some())?)
    } else {
        None
    };
    let properties: &[&str] = match board.pins {
        _ if !sketch.simulate => &[],
        Pins::Esp32(_, Header::NanoEsp32) => &[UART0, NO_LIGHT_SHOW],
        _ if board.only_native_usb() => &[UART0],
        _ => &[],
    };
    let Compiled { logs, ms, build, core_reused } = run_compiler(
        control,
        root,
        dir,
        sketch.source.as_bytes(),
        &sketch.tabs,
        &sketch.libraries,
        board,
        properties,
        deadline,
    )?;
    let work = dir.join("work");
    let load = |name: &str, limit| {
        let path = build.join(name);
        check_unlinked(&path)?;
        read(&path, limit)
    };
    let image = load("blink.ino.bin", board.flash_limit())?;
    validate_image(&image, chip)?;
    fs::write(dir.join("blink.ino.bin"), &image)?;
    let mut result = json!({"schema":1,"run":run,"board":board.fqbn(),"source_sha256":hashes,
        "cli_sha256":CLI_SHA256,"core":"esp32:esp32@3.3.12","build_args":board.args(properties),
        "archives_sha256":sha(packages::note(Family::Esp32).as_bytes()),
        "compile_ms":ms,"core_reused":core_reused,"compile_logs":logs,"flash_bytes":image.len(),"flash_sha256":sha(&image),
        "artifact":"blink.ino.bin","chip_id":chip,"simulation_requested":sketch.simulate});
    if control.diagnostics.is_some() {
        result["compiler_output"] = json!(process::redact_compiler_output(&logs, &root.join("esp32"), &work));
    }
    let boot = load("blink.ino.bootloader.bin", 0x8000)?;
    let partitions = load("blink.ino.partitions.bin", 0xc00)?;
    let ota = load("boot_app0.bin", 8192)?;
    #[cfg(target_os = "linux")]
    let mut firmware = None;
    match prepare_firmware(board, chip, &boot, &partitions, &ota, &image) {
        Ok(manifest) => {
            result["firmware"] = manifest;
            #[cfg(target_os = "linux")]
            {
                firmware = Some(crate::desktop::ports::upload::Firmware::esp32(
                    board,
                    chip,
                    boot.clone(),
                    partitions.clone(),
                    ota.clone(),
                    image.clone(),
                ));
            }
        }
        Err(error) => result["firmware_error"] = json!(error.to_string()),
    }
    if let Some(pins) = simulator {
        // Simulation still requires the pinned bootloader, partition table and OTA input.
        if let Some(error) = result["firmware_error"].as_str() {
            return Err(error.to_owned().into());
        }
        let megabytes = board.flash_megabytes();
        let flash = virtual_flash(megabytes.try_into()?, chip, &boot, &partitions, &ota, &image)?;
        if flash != load("blink.ino.merged.bin", megabytes << 20)? {
            return Err("virtual flash differs from Arduino merge-bin".into());
        }
        fs::write(dir.join("flash.bin"), &flash)?;
        result["merged_sha256"] = json!(sha(&flash));
        result["flash_offsets"] =
            json!({"bootloader":bootloader_offset(chip)?,"partitions":32768,"ota":57344,"application":65536});
        write_json(dir, "build.json", &result)?;
        share_build(control, &result);
        qemu::run(control, root, dir, sketch, pins, &mut result)?;
    } else {
        write_json(dir, "build.json", &result)?;
    }
    fs::remove_dir_all(work)?;
    if sketch.panel.is_none() {
        control.check(deadline)?;
    }
    fs::remove_file(dir.join("incomplete"))?;
    Ok(EspBuild {
        result,
        #[cfg(target_os = "linux")]
        firmware,
    })
}

#[cfg(test)]
mod tests;
