use super::*;
use crate::boards::added::tests::Tools;

#[test]
fn the_file_for_most_people_comes_first() {
    let tools = Tools::new("files");
    let build = tools.root.join("build");
    fs::create_dir(&build).unwrap();
    assert!(collect(&build).unwrap().is_empty());
    for name in [
        "blink.ino.bin",
        "blink.ino.elf",
        "blink.ino.map",
        "blink.ino.with_bootloader.hex",
        "blink.ino.hex",
        "blink.ino.merged.bin",
        "blink.ino.uf2",
        "blink.ino.bootloader.bin",
        "other.hex",
        "blink.ino.a b.bin",
    ] {
        fs::write(build.join(name), name).unwrap();
    }
    fs::write(build.join("blink.ino.zip"), []).unwrap();
    let files = collect(&build).unwrap();
    let kinds: Vec<_> = files.iter().map(|file| file.kind.as_str()).collect();
    assert_eq!(kinds, ["uf2", "merged.bin", "hex", "bin", "with_bootloader.hex", "bootloader.bin"]);
    assert_eq!(files[0].bytes, b"blink.ino.uf2");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(build.join("other.hex"), build.join("blink.ino.dfu")).unwrap();
        assert!(collect(&build).is_err());
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for item in fs::read_dir(from).unwrap().map(|item| item.unwrap()) {
        let (path, to) = (item.path(), to.join(item.file_name()));
        if path.is_dir() {
            copy(&path, &to);
        } else {
            fs::copy(path, to).unwrap();
        }
    }
}

/// Uses the core and compiler of Arduino as if someone else had made them.
#[test]
#[ignore = "simulator avr: builds for an added board"]
fn added_boards_build_with_their_own_tools() {
    let root = private_root().unwrap();
    let packages = "data/packages/arduino";
    let boards = fs::read_to_string(root.join(CORE).join("boards.txt")).unwrap();
    let platform = added::Platform::new("siflux-test", "avr", "Test boards", "1.0.0", "test").unwrap();
    let folder = root.join(platform.folder());
    let _ = fs::remove_dir_all(&folder);
    copy(&root.join(CORE), &folder.join(platform.hardware()));
    let tools = folder.join("data/packages/siflux-test/tools");
    copy(&root.join(packages).join("tools/avr-gcc"), &tools.join("avr-gcc"));
    copy(&root.join("data/packages/builtin"), &folder.join("data/packages/builtin"));
    let sample = fs::read_to_string(folder.join(platform.hardware()).join("boards.txt")).unwrap();
    assert_eq!(sample, boards);
    fs::write(folder.join("data/package_index.json"), r#"{"packages":[]}"#).unwrap();
    fs::write(folder.join("data/library_index.json"), r#"{"libraries":[]}"#).unwrap();
    platform.finish(&folder).unwrap();
    added::load(&root);

    let build = |board: &str, source: &str| {
        let op = crate::desktop::Operation::default();
        let sketch = json!({"board":board,"source":source,"tabs":{},"simulate":false});
        let result = op.run_with_tools(sketch.to_string().as_bytes(), Some(&root));
        (result, op.take_program(), op.take_program())
    };
    let source = "void setup(){Serial.begin(9600);}\r\nvoid loop(){Serial.println(F(\"µ\"));}\r\n";
    let (result, files, again) = build("siflux-test:avr:nano:cpu=atmega168", source);
    assert!(result.get("error").is_none(), "{result}");
    assert_eq!(result["board"], "siflux-test:avr:nano:cpu=atmega168");
    assert!(again.is_empty());
    // Only Linux uploads.
    #[cfg(target_os = "linux")]
    {
        let firmware = &result["firmware"];
        assert_eq!((&firmware["mcu"], &firmware["baud"]), (&json!("atmega168"), &json!(19200)), "{result}");
        assert_eq!(firmware["hex_sha256"], result["files"][0]["sha256"]);
    }
    let kinds: Vec<_> = files.iter().map(|file| file.kind.as_str()).collect();
    assert_eq!(kinds, ["hex", "with_bootloader.hex", "with_bootloader.bin"]);
    assert!(files[0].bytes.starts_with(b":10000000"));
    let (result, files, _) = build("siflux-test:avr:uno", "void setup(){oops();}\nvoid loop(){}\n");
    assert!(result["error"].is_string() && files.is_empty());
    assert!(result.to_string().contains("oops"), "{result}");
    let (result, ..) = build("siflux-test:avr:gone", source);
    assert!(result["error"].as_str().unwrap().contains("does not have this board"), "{result}");
    fs::write(folder.join(added_hardware()).join("platform.local.txt"), "x=y\n").unwrap();
    let (result, ..) = build("siflux-test:avr:uno", source);
    assert!(result["error"].as_str().unwrap().contains("are damaged"), "{result}");
    fs::remove_dir_all(&folder).unwrap();
    added::load(&root);
    let (result, ..) = build("siflux-test:avr:uno", source);
    assert!(result["error"].as_str().unwrap().contains("not installed"), "{result}");
}

fn added_hardware() -> &'static str {
    "data/packages/siflux-test/hardware/avr/1.0.0"
}
