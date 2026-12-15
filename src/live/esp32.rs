//! Linux desktop application images only. No bootloader, upload or simulator.
use super::*;

fn verify(path: &Path, expected: &str) -> Result<()> {
    check_path(path)?;
    if sha(&read(path, 32 * 1024 * 1024)?) != expected {
        return Err("ESP32 tool input mismatch. Check the private ESP32 installation.".into());
    }
    Ok(())
}

fn preflight_esp(root: &Path, board: Board) -> Result<()> {
    // Pinned platform hooks interpolate the staged paths into Bash commands.
    if !root
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b"/._+-".contains(b))
    {
        return Err("ESP32 requires a simple tool path without spaces or shell characters".into());
    }
    let esp = root.join("esp32");
    let pins = esp.join("archives.json");
    if !pins.is_file() {
        return Err(
            "ESP32 tools missing. Run python3 tools/esp32_setup.py with the cached archives."
                .into(),
        );
    }
    check_path(&pins)?;
    if read(&pins, 8192)? != include_bytes!("../../tools/esp32-archives.json") {
        return Err("Unexpected ESP32 tool versions".into());
    }
    let packages = esp.join("data/packages/esp32");
    let core = packages.join("hardware/esp32/3.3.12");
    for file in ["platform.local.txt", "boards.local.txt"] {
        match core.join(file).symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
            Ok(_) => return Err("Unapproved ESP32 recipe override".into()),
        }
    }
    verify(
        &core.join("boards.txt"),
        "31c820f215889dfb1da31fc437c59f6a5684f483de84f867942f9bcbf4828f37",
    )?;
    verify(
        &core.join("platform.txt"),
        "a205ad3ee8db95e95b4ba2419413af78dfb79145782ac847146f1396e875b187",
    )?;
    verify(
        &core.join("tools/gen_esp32part.py"),
        "b82195fe2ff6b0841a8c8927e07cc90efc31695168f4c6b776194fa9b4f2950c",
    )?;
    verify(
        &packages.join("tools/esptool_py/5.3.1/esptool"),
        "4be9c2060450b6a5add9d909e353b405bab40a4781ddd79cf9fa9eb92f3f6a40",
    )?;
    if matches!(board.id, "esp32c3" | "esp32c6") {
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
    let (partition, expected) = if board.id == "esp32cam" {
        (
            "huge_app.csv",
            "46c75a0243c80cae6a1a95cc28b47a29ff6c8239d370986c39332596758c17de",
        )
    } else {
        (
            "default.csv",
            "2683fd26b661bc909dcb8a9f05723d36c4000f9396995941a278fda409b753f7",
        )
    };
    verify(&core.join("tools/partitions").join(partition), expected)?;
    let (variant, digest) = match board.id {
        "esp32" | "esp32cam" => (
            "esp32",
            "4468b01f68155d1f5c8144c336ff1a702adfcd216e90528e52008f32d259cfd2",
        ),
        "esp32s2" => (
            "esp32s2",
            "a7f9e86b1d787a78776002d36e78300c8bcb1667ea97837d9f567daa06f6113e",
        ),
        "esp32s3" => (
            "esp32s3",
            "fe230e638996db32a1e4ea8a3ea43a7ed1b3197070898b8b5a0adbbf8eeb2c5d",
        ),
        "esp32c3" => (
            "esp32c3",
            "d8d56d687a293fa3a63a9f4ef1cd8f1eb2d9ff8f69424e60c37291e0f6eff7e0",
        ),
        "esp32c6" => (
            "esp32c6",
            "bc5ca79ead7b098eed0c2edc697426575a524cfa3a3cc8c34e1c54b71958ec4b",
        ),
        "nodemcu-32s" => (
            "nodemcu-32s",
            "f0800256f0b16691b20c7bb93ac83cb18efe76c3d13c125c0e12a1b39838edd9",
        ),
        "esp32doit-devkit-v1" => (
            "doitESP32devkitV1",
            "16027150f1a7fdb055f23d1d59fba3490f93b204d81a5cb2b765676bb248b522",
        ),
        "lolin32" => (
            "lolin32",
            "1d12842af264352bc17a2882c2575b13433d0643f0e02272aaa5a137dc9fa257",
        ),
        _ => return Err("Unsupported ESP32 profile".into()),
    };
    verify(
        &core.join("variants").join(variant).join("pins_arduino.h"),
        digest,
    )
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

pub(super) fn build(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    sketch: &crate::desktop::Sketch,
    chip: u16,
    run: &str,
    hashes: Value,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(120);
    control.check(deadline)?;
    let observer = preflight(root)?;
    let board = sketch.board;
    preflight_esp(root, board)?;
    let (logs, ms) = run_compiler(
        control,
        root,
        dir,
        sketch.source.as_bytes(),
        &sketch.tabs,
        board,
        deadline,
    )?;
    let work = dir.join("work");
    let path = work.join("build/blink.ino.bin");
    check_path(&path)?;
    let image = read(&path, board.flash_limit)?;
    validate_image(&image, chip)?;
    fs::write(dir.join("blink.ino.bin"), &image)?;
    let result = json!({"schema":1,"run":run,"board":board.fqbn,"source_sha256":hashes,
        "cli_sha256":observer.arduino_cli,"core":"esp32:esp32@3.3.12","build_args":board.args(),
        "archives_sha256":sha(include_bytes!("../../tools/esp32-archives.json")),
        "compile_ms":ms,"compile_logs":logs,"flash_bytes":image.len(),"flash_sha256":sha(&image),
        "artifact":"blink.ino.bin","chip_id":chip,"simulation_requested":false});
    write_json(dir, "build.json", &result)?;
    fs::remove_dir_all(work)?;
    control.check(deadline)?;
    fs::remove_file(dir.join("incomplete"))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn reject_missing_addon_and_shell_metacharacters() {
        let board: Board = serde_json::from_str(r#""esp32""#).unwrap();
        for path in ["/tool root", "/tool'root", "/tool$(echo)", "/tmp/µ"] {
            assert!(
                preflight_esp(Path::new(path), board)
                    .unwrap_err()
                    .to_string()
                    .contains("simple tool path")
            );
        }
        let temp = std::env::temp_dir().join(new_id("esp32").unwrap());
        assert!(preflight_esp(&temp, board).is_err());
        assert!(!temp.exists());
    }
}
