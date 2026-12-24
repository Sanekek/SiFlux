use super::*;
use crate::boards::all;

fn board(text: &str) -> Board {
    text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn ids(board: Board, setting: Setting) -> Vec<&'static str> {
    board.choices(setting).map(|choice| choice.id).collect()
}

/// Every combination of settings that a board has.
pub(crate) fn combinations(board: Board) -> Vec<Board> {
    let mut found = vec![board];
    for setting in board.settings() {
        let next = found.iter().flat_map(|b| setting.values(b.id).iter().filter_map(|id| b.set(setting, id)));
        found = next.collect();
    }
    found.retain(|board| board.fits());
    found
}

#[test]
fn boards_only_have_the_settings_of_their_modules() {
    use Setting::*;
    for board in all() {
        let expected: &[Setting] = match board.id {
            "esp32" => &[Psram, FlashSize, FlashMode, AppSpace],
            "esp32s2" | "esp32s3" => &Setting::ALL,
            "esp32c3" | "esp32c6" => &[FlashSize, FlashMode, AppSpace, Serial],
            "esp32cam" => &[FlashMode, AppSpace],
            "lolin32" | "c3-supermini" | "xiao-c3" | "xiao-c6" => &[AppSpace],
            "c6-supermini" => &[FlashMode, AppSpace],
            "xiao-s3" => &[Psram],
            _ => &[],
        };
        assert_eq!(board.settings().collect::<Vec<_>>(), expected, "{}", board.id);
        assert_eq!((board.changed().count(), board.to_string().as_str()), (0, board.id));
        assert_eq!(board.fqbn(), board.arduino);
        assert_eq!(board.flash_limit(), board.flash, "{}", board.id);
        for setting in board.settings() {
            let choices: Vec<_> = board.choices(setting).collect();
            assert!(choices.len() > 1 && board.chosen(setting) == Some(choices[0]), "{} {setting:?}", board.id);
            assert!(choices.iter().all(|choice| !choice.label.is_empty() && choice.label != choice.id));
        }
    }
}

#[test]
fn every_combination_survives_being_written() {
    let mut count = 0;
    for board in all().flat_map(combinations) {
        assert_eq!(board.to_string().parse(), Ok(board));
        let json = serde_json::to_string(&board).unwrap();
        assert_eq!(serde_json::from_str::<Board>(&json).unwrap(), board);
        let settings = board.to_string().split_once(':').map(|(_, settings)| settings.to_owned());
        let separator = if board.arduino.contains('=') { "," } else { ":" };
        let settings = settings.map_or(String::new(), |settings| format!("{separator}{settings}"));
        assert_eq!(board.fqbn(), format!("{}{settings}", board.arduino));
        // Arduino CLI only takes one list of options.
        assert!(board.fqbn().matches(':').count() <= 3);
        assert_eq!(board.standard(), find(board.id).unwrap());
        assert!(board.space().is_none_or(|space| space.flash <= board.flash_megabytes()));
        count += 1;
    }
    assert!(count > 400, "{count}");
    let s3 = board("esp32s3:PSRAM=opi,FlashSize=16M,PartitionScheme=app3M_fat9M_16MB,CDCOnBoot=cdc");
    assert_eq!(s3.fqbn(), format!("esp32:esp32:{s3}"));
    assert_eq!((s3.flash_limit(), s3.flash_megabytes()), (3 << 20, 16));
    let c6 = board("c6-supermini:FlashMode=dio,PartitionScheme=no_ota");
    assert_eq!(c6.fqbn(), "esp32:esp32:makergo_c6_supermini:CDCOnBoot=cdc,FlashMode=dio,PartitionScheme=no_ota");
    assert_eq!(board("xiao-s3:PSRAM=opi").fqbn(), "esp32:esp32:XIAO_ESP32S3:USBMode=hwcdc,PSRAM=opi");
    assert_eq!((board("xiao-s3").flash_megabytes(), board("nano-esp32").flash_megabytes()), (8, 16));
    // The order does not matter, and standard values may be there.
    assert_eq!(
        board("esp32s3:FlashSize=16M,FlashMode=qio,PSRAM=opi").to_string(),
        "esp32s3:PSRAM=opi,FlashSize=16M"
    );
}

#[test]
fn nothing_else_becomes_a_part_of_a_build() {
    for text in [
        "",
        ":",
        "esp32s3:",
        "ESP32S3",
        "unknown",
        "esp32s3:PSRAM",
        "esp32s3:PSRAM=",
        "esp32s3:PSRAM=opi,",
        "esp32s3:PSRAM=opi;reboot",
        "esp32s3:psram=opi",
        "esp32s3:EraseFlash=all",
        "esp32s3:PartitionScheme=custom",
        "esp32s3:PSRAM=opi --build-property x=y",
        "esp32:PSRAM=opi",
        "esp32c3:PSRAM=enabled",
        "uno:FlashSize=16M",
        "nano:cpu=atmega328",
        "nodemcu-32s:FlashSize=16M",
        "xiao-c6:PartitionScheme=min_spiffs",
        "xiao-s3:PSRAM=enabled",
        "xiao-s3:USBMode=default",
        "nano-esp32:PartitionScheme=spiffs",
        // Not together.
        "esp32s3:PartitionScheme=default_8MB",
        "esp32s3:FlashMode=opi",
        "esp32s3:PSRAM=enabled,FlashMode=opi",
        "esp32s3:FlashSize=16M,PartitionScheme=app13M_data7M_32MB",
    ] {
        assert!(text.parse::<Board>().is_err(), "{text}");
        assert!(serde_json::from_value::<Board>(serde_json::json!(text)).is_err(), "{text}");
    }
}

#[test]
fn choices_go_with_the_other_settings() {
    let s3 = board("esp32s3");
    assert_eq!(ids(s3, Setting::FlashMode), ["qio", "dio"]);
    let opi = s3.with(Setting::Psram, "opi").unwrap();
    assert_eq!(ids(opi, Setting::FlashMode), ["qio", "dio", "opi"]);
    for (size, count, last) in [
        ("4M", 6, "noota_3g"),
        ("8M", 7, "default_8MB"),
        ("16M", 9, "fatflash"),
        ("32M", 11, "app13M_data7M_32MB"),
    ] {
        let spaces = ids(s3.with(Setting::FlashSize, size).unwrap(), Setting::AppSpace);
        assert_eq!((spaces.len(), spaces[0], *spaces.last().unwrap()), (count, "default", last));
    }
    // Memory can always be picked. What it rules out follows.
    let full = board("esp32s3:PSRAM=opi,FlashSize=32M,FlashMode=opi,PartitionScheme=app13M_data7M_32MB");
    assert_eq!(ids(full, Setting::Psram), ["disabled", "enabled", "opi"]);
    assert_eq!(ids(full, Setting::FlashSize), ["4M", "8M", "16M", "32M"]);
    for board in all().flat_map(combinations) {
        for setting in board.settings() {
            for choice in board.choices(setting) {
                let next = board.with(setting, choice.id).unwrap();
                assert_eq!(next.chosen(setting), Some(choice));
            }
        }
    }
}

#[test]
fn a_setting_only_resets_what_it_rules_out() {
    let big = board("esp32s3:PSRAM=opi,FlashSize=16M,FlashMode=dio,PartitionScheme=fatflash,CDCOnBoot=cdc");
    let small = big.with(Setting::FlashSize, "8M").unwrap();
    assert_eq!(small.to_string(), "esp32s3:PSRAM=opi,FlashSize=8M,FlashMode=dio,CDCOnBoot=cdc");
    let mode = board("esp32s3:PSRAM=opi,FlashSize=16M,FlashMode=opi,PartitionScheme=fatflash");
    let without = mode.with(Setting::Psram, "disabled").unwrap();
    assert_eq!(without.to_string(), "esp32s3:FlashSize=16M,PartitionScheme=fatflash");
    // These are never offered.
    assert_eq!(board("esp32s3").with(Setting::FlashMode, "opi"), None);
    assert_eq!(board("esp32s3").with(Setting::AppSpace, "fatflash"), None);
    assert_eq!(board("uno").with(Setting::FlashSize, "8M"), None);
}

#[test]
fn simulations_have_standard_memory_and_as_much_room_as_fits() {
    for (chosen, simulated) in [
        ("esp32s3", "esp32s3"),
        ("esp32s3:PSRAM=opi,FlashSize=16M,FlashMode=dio,CDCOnBoot=cdc", "esp32s3"),
        ("esp32s3:FlashSize=16M,PartitionScheme=min_spiffs", "esp32s3:PartitionScheme=min_spiffs"),
        ("esp32s3:FlashSize=16M,PartitionScheme=fatflash", "esp32s3:PartitionScheme=huge_app"),
        ("esp32cam:PartitionScheme=no_ota", "esp32cam:PartitionScheme=no_ota"),
        ("lolin32:PartitionScheme=no_ota", "lolin32:PartitionScheme=no_ota"),
        ("xiao-s3:PSRAM=opi", "xiao-s3"),
        ("xiao-c3:PartitionScheme=huge_app", "xiao-c3:PartitionScheme=huge_app"),
        ("mega2560", "mega2560"),
    ] {
        assert_eq!(board(chosen).simulated().to_string(), simulated);
    }
    for board in all().flat_map(combinations) {
        let simulated = board.simulated();
        let megabytes = board.standard().flash_megabytes();
        assert_eq!((simulated.simulated(), simulated.flash_megabytes()), (simulated, megabytes));
        assert!(simulated.flash_limit() >= board.flash_limit().min(3 << 20) || board.family() == Family::Avr);
    }
}

#[test]
fn psram_says_which_pins_it_takes() {
    for (text, pins) in [
        ("esp32s3", None),
        ("esp32s3:PSRAM=enabled", Some("GPIO26")),
        ("esp32s3:PSRAM=opi", Some("GPIO33 to GPIO37")),
        ("esp32s2:PSRAM=enabled", Some("GPIO26")),
        ("esp32:PSRAM=enabled", Some("GPIO16 and GPIO17")),
        ("esp32c3:FlashSize=16M", None),
        ("xiao-s3:PSRAM=opi", None),
        ("uno", None),
    ] {
        assert_eq!(board(text).taken().is_some(), pins.is_some(), "{text}");
        assert!(pins.is_none_or(|pins| board(text).taken().unwrap().contains(pins)), "{text}");
    }
}

/// Compares the table with the files that the core has.
#[test]
#[ignore = "simulator esp32: flash layouts"]
fn layouts_are_what_their_labels_say() {
    let root = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap());
    let folder = root.join("esp32/data/packages/esp32/hardware/esp32/3.3.12/tools/partitions");
    for space in SPACES {
        let text = std::fs::read_to_string(folder.join(space.file)).unwrap();
        assert_eq!(crate::live::sha(text.as_bytes()), space.sha256, "{}", space.id);
        let rows: Vec<Vec<&str>> = text
            .lines()
            .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
            .map(|line| line.split(',').map(str::trim).collect())
            .collect();
        let hex = |text: &str| u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap();
        let size = |bytes: u64| match bytes >> 10 {
            kilobytes if kilobytes < 256 => format!("{kilobytes} KB"),
            _ => format!("{:.1} MB", (bytes as f64 / 1048576. * 10. - 0.01).round() / 10.).replace(".0 ", " "),
        };
        assert_eq!((rows[2][0], hex(rows[2][3]), hex(rows[2][4])), ("app0", 0x10000, space.app), "{}", space.id);
        let last = rows.last().unwrap();
        assert!(hex(last[3]) + hex(last[4]) <= space.flash << 20, "{}", space.id);
        let twice = if rows.iter().any(|row| row[0] == "app1") { " ×2" } else { "" };
        let files = rows.iter().find(|row| matches!(row[2], "spiffs" | "fat"));
        let files = files.map_or("no files".into(), |row| {
            format!("{} {}", size(hex(row[4])), if row[2] == "fat" { "FAT" } else { "files" })
        });
        assert_eq!(space.label, format!("{}{twice} · {files}", size(space.app)));
    }
}

/// Arduino refuses a program that is too big with the limit of its menu. It has to be the one of the layout.
#[test]
#[ignore = "simulator esp32: program sizes"]
fn arduino_has_the_same_layouts_and_limits() {
    let root = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap());
    let menus =
        std::fs::read_to_string(root.join("esp32/data/packages/esp32/hardware/esp32/3.3.12/boards.txt")).unwrap();
    let menus: std::collections::HashMap<_, _> = menus.lines().filter_map(|line| line.split_once('=')).collect();
    for board in all().filter(|board| board.family() == Family::Esp32) {
        let name = board.arduino.split(':').nth(2).unwrap();
        let standard = |key: &str| menus.get(format!("{name}.{key}").as_str()).copied();
        for board in std::iter::once(board).chain(combinations(board)) {
            let id = board.value(Setting::AppSpace).unwrap_or(board.space().unwrap().id);
            let menu = |key: &str| menus.get(format!("{name}.menu.PartitionScheme.{id}.{key}").as_str()).copied();
            let limit = menu("upload.maximum_size").or(standard("upload.maximum_size")).unwrap();
            assert_eq!(limit.parse(), Ok(board.flash_limit()), "{board}");
            let file = menu("build.partitions").or(standard("build.partitions")).unwrap();
            assert_eq!(format!("{file}.csv"), board.space().unwrap().file, "{board}");
        }
        if let Some(option) = board.arduino.split(':').nth(3) {
            let key = format!("{name}.menu.{}", option.replace('=', "."));
            assert!(menus.contains_key(key.as_str()), "{key}");
        }
        for (setting, choice) in board.settings().flat_map(|s| s.values(board.id).iter().map(move |id| (s, id))) {
            let key = format!("{name}.menu.{}.{choice}", setting.menu());
            assert!(menus.contains_key(key.as_str()), "{key}");
        }
    }
}
