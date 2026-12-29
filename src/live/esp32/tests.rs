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
    let wrong_ota = prepare_firmware_with_ota_hash(board, chip, &boot, &partitions, &ota, &app, &"0".repeat(64));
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
    let fixture = include_str!("../../../fixtures/esp32-gpio13.ino");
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
    let bad_paths: &[&str] = if cfg!(windows) {
        &[r"C:\tool&root", r"C:\tool%root", r"C:\tool(1)", r"C:\tool:bad"]
    } else {
        &["/tool&root", "/tool'root", "/tool$(echo)", "/tmp/µ"]
    };
    for path in bad_paths {
        assert!(
            preflight_esp(Path::new(path), board).unwrap_err().to_string().contains("only plain letters"),
            "{path}"
        );
    }
    let temp = if cfg!(windows) {
        PathBuf::from(r"C:\").join(&new_id("e").unwrap()[..8])
    } else {
        std::env::temp_dir().join(new_id("esp32").unwrap())
    };
    let error = preflight_esp(&temp, board).unwrap_err().to_string();
    assert!(error.contains("Install it in Tools"), "{error}");
    assert!(!temp.exists());
}
