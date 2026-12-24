//! Linux desktop ESP32 application builds. No device access.
use super::*;
pub(crate) mod qemu;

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
            ("tools/gen_esp32part.py", "b82195fe2ff6b0841a8c8927e07cc90efc31695168f4c6b776194fa9b4f2950c"),
        ],
    )?;
    verify(
        &packages.join("tools/esptool_py/5.3.1/esptool"),
        "4be9c2060450b6a5add9d909e353b405bab40a4781ddd79cf9fa9eb92f3f6a40",
    )?;
    if matches!(board.pins, Pins::Esp32(5 | 13, _)) {
        verify(
            &packages.join("tools/esp-rv32/2601/bin/riscv32-esp-elf-g++"),
            "13976d952160abd3f9a711b0d92733bc182753766cf905c94f2c36c5f40d6554",
        )?;
    } else {
        verify(
            &packages.join("tools/esp-x32/2601/bin/xtensa-esp-elf-g++"),
            "eab5c333330a4c6fbbcc789a3d833f8068c8cd75ff10ce4c708c625020b9cb65",
        )?;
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
pub(crate) const ESPTOOL_SHA256: &str = "4be9c2060450b6a5add9d909e353b405bab40a4781ddd79cf9fa9eb92f3f6a40";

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
    let deadline = Instant::now() + Duration::from_secs(120);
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
mod tests {
    use super::*;
    use crate::boards;

    fn test_image(chip: u16, fill: u8, len: usize) -> Vec<u8> {
        assert!(len >= 64);
        let mut bytes = vec![fill; len];
        bytes[0] = 0xe9;
        bytes[1] = 1;
        bytes[3] = 0x2f; // 4 MB
        bytes[12..14].copy_from_slice(&chip.to_le_bytes());
        bytes[23] = 1;
        let (body, hash) = bytes.split_at_mut(len - 32);
        let digest = digest::digest(&digest::SHA256, body);
        hash.copy_from_slice(digest.as_ref());
        bytes
    }

    fn test_partitions() -> Vec<u8> {
        let mut table = vec![0xff; 0xc00];
        table[64..76].copy_from_slice(&[0xaa, 0x50, 0, 0x10, 0, 0, 1, 0, 0, 0, 0x14, 0]);
        table
    }

    fn firmware(board: Board, chip: u16, boot: &[u8], partitions: &[u8], ota: &[u8], app: &[u8]) -> Result<Value> {
        prepare_firmware_with_ota_hash(board, chip, boot, partitions, ota, app, &sha(ota))
    }

    #[test]
    fn firmware_manifest_binds_four_regions_for_each_chip() -> Result<()> {
        for (id, chip, name, boot_offset) in [
            ("esp32", 0, "esp32", 0x1000),
            ("esp32s2", 2, "esp32s2", 0x1000),
            ("esp32c3", 5, "esp32c3", 0),
            ("esp32s3", 9, "esp32s3", 0),
            ("esp32c6", 13, "esp32c6", 0),
        ] {
            let board = boards::find(id).unwrap();
            let boot = test_image(chip, 0x11, 96);
            let partitions = test_partitions();
            let ota = vec![0x5a; 0x2000];
            let app = test_image(chip, 0x5a, 128);
            let manifest = firmware(board, chip, &boot, &partitions, &ota, &app)?;
            assert_eq!(manifest["schema"], 1);
            assert_eq!(manifest["board"], board.fqbn());
            assert_eq!(manifest["mcu"], name);
            assert_eq!(manifest["chip_id"], json!(chip));
            assert_eq!(manifest["chip_erase"], json!(false));
            assert_eq!(chip_name(chip), Some(name));
            let regions = manifest["regions"].as_array().unwrap();
            assert_eq!(regions.len(), 4);
            for (region, role, offset, bytes) in [
                (&regions[0], "bootloader", boot_offset, boot.as_slice()),
                (&regions[1], "partitions", 0x8000, partitions.as_slice()),
                (&regions[2], "ota", 0xe000, ota.as_slice()),
                (&regions[3], "application", 0x10000, app.as_slice()),
            ] {
                assert_eq!(region["memory"], "flash");
                assert_eq!(region["role"], role);
                assert_eq!(region["offset"], json!(offset));
                assert_eq!(region["bytes_half_open"], json!([offset, offset + bytes.len()]));
                assert_eq!(region["sha256"], sha(bytes));
            }
        }
        assert_eq!(chip_name(99), None);
        Ok(())
    }

    #[test]
    fn firmware_manifest_rejects_bad_ota_and_layout() -> Result<()> {
        let board = boards::find("esp32").unwrap();
        let chip = 0;
        let boot = test_image(chip, 0x11, 96);
        let partitions = test_partitions();
        let ota = vec![0x5a; 0x2000];
        let app = test_image(chip, 0x5a, 128);
        assert!(firmware(board, chip, &boot, &partitions, &ota, &app).is_ok());

        let public = prepare_firmware(board, chip, &boot, &partitions, &ota, &app).unwrap_err();
        assert_eq!(public.to_string(), "Unexpected ESP OTA data");
        let wrong_ota =
            prepare_firmware_with_ota_hash(board, chip, &boot, &partitions, &ota, &app, &"0".repeat(64));
        assert_eq!(wrong_ota.unwrap_err().to_string(), "Unexpected ESP OTA data");

        let wrong_chip = test_image(9, 0x5a, 128);
        assert!(firmware(board, chip, &boot, &partitions, &ota, &wrong_chip).is_err());
        let long_boot = test_image(chip, 0x11, 0x7001);
        assert!(firmware(board, chip, &long_boot, &partitions, &ota, &app).is_err());
        let short_ota = &ota[..0x1fff];
        assert!(firmware(board, chip, &boot, &partitions, short_ota, &app).is_err());
        assert!(firmware(board, chip, &boot, &partitions[..0xbff], &ota, &app).is_err());
        let mut moved = partitions.clone();
        moved[70] = 2;
        assert!(firmware(board, chip, &boot, &moved, &ota, &app).is_err());
        let mut small = partitions;
        small[72..76].copy_from_slice(&16u32.to_le_bytes());
        assert!(firmware(board, chip, &boot, &small, &ota, &app).is_err());
        assert!(firmware(board, 99, &boot, &small, &ota, &app).is_err());
        Ok(())
    }

    #[test]
    fn firmware_has_the_flash_and_layout_of_the_settings() -> Result<()> {
        let (chip, ota) = (9, vec![0x5a; 0x2000]);
        let sized = |code: u8, len| {
            let mut boot = test_image(chip, 0x11, len);
            boot[3] = code << 4 | 0xf;
            let (body, hash) = boot.split_at_mut(len - 32);
            hash.copy_from_slice(digest::digest(&digest::SHA256, body).as_ref());
            boot
        };
        let layout = |megabytes: u8| {
            let mut table = test_partitions();
            table[72..76].copy_from_slice(&[0, 0, megabytes << 4, 0]);
            table
        };
        let app = test_image(chip, 0x5a, (2 << 20) + 64);
        let board: Board = "esp32s3:FlashSize=16M,PartitionScheme=app3M_fat9M_16MB".parse()?;
        let manifest = firmware(board, chip, &sized(4, 96), &layout(3), &ota, &app)?;
        assert_eq!(manifest["board"], format!("esp32:esp32:{board}"));
        // Another flash size, another layout, and a program that only fits another layout.
        assert!(firmware(board, chip, &sized(2, 96), &layout(3), &ota, &app).is_err());
        assert!(firmware(board, chip, &sized(4, 96), &layout(2), &ota, &app).is_err());
        assert!(firmware(board, chip, &sized(4, 96), &test_partitions(), &ota, &app).is_err());
        let standard = board.standard();
        assert!(firmware(standard, chip, &sized(2, 96), &test_partitions(), &ota, &app).is_err());
        let small = test_image(chip, 0x5a, 128);
        assert!(firmware(standard, chip, &sized(2, 96), &test_partitions(), &ota, &small).is_ok());
        Ok(())
    }

    #[test]
    fn reject_wrong_chip_corruption_and_truncation() {
        let mut bytes = vec![0; 64];
        bytes[0] = 0xe9;
        bytes[1] = 2;
        bytes[12] = 9;
        bytes[23] = 1;
        let hash = digest::digest(&digest::SHA256, &bytes);
        bytes.extend_from_slice(hash.as_ref());
        validate_image(&bytes, 9).unwrap();
        assert!(validate_image(&bytes, 5).is_err());
        for n in 0..bytes.len() {
            assert!(validate_image(&bytes[..n], 9).is_err());
        }
        for offset in [0, 1, 23, 35, 88] {
            bytes[offset] ^= 0xff;
            assert!(validate_image(&bytes, 9).is_err());
            bytes[offset] ^= 0xff;
        }
    }

    #[test]
    #[ignore = "simulator esp32: GPIO13 check"]
    fn check_gpio13() -> Result<()> {
        let id = env::var("SIFLUX_TEST_ESP32").unwrap_or_else(|_| "esp32".into());
        let machine = qemu::machine(&id).ok_or("unsupported ESP simulator")?;
        let mut tools = lock_root()?;
        tools.runs = tools.root.join("esp32-checks");
        let fixture = include_str!("../../fixtures/esp32-gpio13.ino");
        let case = env::var("SIFLUX_CASE").unwrap_or_else(|_| "blink".into());
        let (source, verdict, reason) = match case.as_str() {
            "blink" => (fixture.to_string(), "pass", "within_bounds"),
            "slow" => (fixture.replace("= 250;", "= 500;"), "fail", "period"),
            "stuck" => (fixture.replace("13, LOW", "13, HIGH"), "fail", "insufficient_intervals"),
            "input" => (fixture.replace("13, OUTPUT", "13, INPUT_PULLUP"), "fail", "not_output"),
            _ => return Err("unknown GPIO fixture".into()),
        };
        let sketch = crate::desktop::Sketch::parse(&serde_json::to_vec(
            &json!({"board":id,"source":source,"tabs":{},"simulate":true}),
        )?)?;
        let result = tools.desktop(&process::Control::default(), &sketch)?;
        let m = &result["measurement"];
        eprintln!("{id} {case} {} {} {} {}", result["run"], m["verdict"], m["reason"], m["measured"]);
        assert_eq!(result["simulation"]["machine"], machine);
        assert_eq!(m["pin"], "GPIO13");
        let uart: Vec<u8> = serde_json::from_value(m["uart"].clone())?;
        assert!(String::from_utf8_lossy(&uart).contains("GPIO13 passes at 2 Hz"));
        assert_eq!(m["truncated"], false);
        assert_eq!(m["end_exclusive"], crate::END);
        assert_eq!(m["verdict"], verdict);
        assert_eq!(m["reason"], reason);
        Ok(())
    }

    #[test]
    fn virtual_flash_checks_offsets_and_bounds() {
        let mut table = [0xff; 0xc00];
        table[64..76].copy_from_slice(&[0xaa, 0x50, 0, 0x10, 0, 0, 1, 0, 0, 0, 0x14, 0]);
        let ota = [0; 0x2000];
        for (chip, offset) in [(0u16, 0x1000), (2, 0x1000), (5, 0), (9, 0), (13, 0)] {
            let mut image = vec![0; 64];
            image[0] = 0xe9;
            image[1] = 1;
            image[12..14].copy_from_slice(&chip.to_le_bytes());
            image[23] = 1;
            let hash = digest::digest(&digest::SHA256, &image);
            image.extend_from_slice(hash.as_ref());
            let flash = virtual_flash(4, chip, &image, &table, &ota, &image).unwrap();
            assert!(flash[..offset].iter().all(|&b| b == 0xff));
            assert_eq!(&flash[offset..offset + image.len()], image);
            if chip == 2 {
                assert!(virtual_flash(4, 9, &image, &table, &ota, &image).is_err());
            }
            assert_eq!(&flash[0x10000..0x10000 + image.len()], image);
            assert_eq!(&flash[0xe000..0x10000], ota);
            assert!(flash[0x9000..0xe000].iter().all(|&v| v == 0xff));
            let larger = virtual_flash(16, chip, &image, &table, &ota, &image).unwrap();
            assert_eq!((larger.len(), &larger[..flash.len()]), (16 << 20, &flash[..]));
            assert!(virtual_flash(4, chip, &image, &table[..64], &ota, &image).is_err());
            assert!(virtual_flash(4, chip, &image, &table, &ota[..1], &image).is_err());
            let mut bad = table;
            bad[70] = 2;
            assert!(virtual_flash(4, chip, &image, &bad, &ota, &image).is_err());
        }
    }

    #[test]
    fn missing_tools_and_shell_characters_are_explained() {
        let board: Board = serde_json::from_str(r#""esp32""#).unwrap();
        for path in ["/tool root", "/tool'root", "/tool$(echo)", "/tmp/µ"] {
            assert!(preflight_esp(Path::new(path), board).unwrap_err().to_string().contains("only plain letters"));
        }
        let temp = std::env::temp_dir().join(new_id("esp32").unwrap());
        // Every path on Windows has a character that shells know.
        let expected = if cfg!(windows) { "only plain letters" } else { "Install it in Tools" };
        assert!(preflight_esp(&temp, board).unwrap_err().to_string().contains(expected));
        assert!(!temp.exists());
    }
}
