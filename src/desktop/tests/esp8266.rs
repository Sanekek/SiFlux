//! Real builds for ESP8266 boards. `tests/simulator.py` runs all tests of a board in the same tool folder, so
//! they share its compiled core.
use super::*;

/// A build like one from the window, which also has what the compiler said.
fn build(board: &str, source: &str, tabs: Value) -> (Value, Operation) {
    let data = json!({"board":board,"source":source,"tabs":tabs,"simulate":false});
    let operation = Operation::default();
    (operation.run(data.to_string().as_bytes()), operation)
}

/// Uploads only work on Linux so far.
#[cfg(target_os = "linux")]
fn check_firmware(result: &Value, operation: &Operation) {
    use crate::desktop::ports::upload::check_real_tool;
    let region = &result["firmware"]["regions"][0];
    assert_eq!((&region["offset"], &region["sha256"]), (&json!(0), &result["flash_sha256"]));
    let firmware = operation.take_firmware().unwrap();
    assert!(operation.take_firmware().is_none());
    let root = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap());
    check_real_tool(&root, &firmware).unwrap();
}

#[cfg(not(target_os = "linux"))]
fn check_firmware(result: &Value, operation: &Operation) {
    assert!(result["firmware"].is_null() && operation.take_firmware().is_none());
}

fn run_folder(result: &Value) -> std::path::PathBuf {
    let root = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap());
    root.join("runs").join(result["run"].as_str().unwrap())
}

const HEADER: &str = "#pragma once\nconstexpr int STEP = 250;\nvoid blink();\n";
const TAB: &str = "#include <Arduino.h>\n#include \"blink.h\"\nvoid blink() { digitalWrite(LED_BUILTIN, !digitalRead(LED_BUILTIN)); delay(STEP); }\n";

mod boards {
    use super::*;

    /// Blink for the right board and pins, optionally rebuilding once more to verify core reuse.
    fn check_blink(id: &str, name: &str, pins: &str, recheck: bool) {
        let source = format!(
            "#include \"blink.h\"\n#if !defined(ARDUINO_ESP8266_{name}) || F_CPU != 80000000L || LED_BUILTIN != 2\n#error Wrong target\n#endif\n{pins}\nvoid setup() {{ pinMode(LED_BUILTIN, OUTPUT); Serial.begin(115200); }}\nvoid loop() {{ blink(); Serial.println(millis()); }}\n"
        );
        let passes: &[bool] = if recheck { &[false, true] } else { &[false] };
        let mut results = vec![];
        for &again in passes {
            let (result, operation) =
                build(id, &source, json!({"blink.h":HEADER,"src/blink.cpp":TAB.replace("blink.h", "../blink.h")}));
            assert!(result["error"].is_null(), "{result:#}");
            // Another test may have left the core for the first build.
            assert!(!again || result["core_reused"] == true);
            assert_eq!(result["board"], crate::boards::find(id).unwrap().fqbn());
            assert!(result["measurement"].is_null());
            let log = result["compiler_output"].as_str().unwrap();
            let limit = crate::boards::find(id).unwrap().flash_limit();
            for expected in [&format!("Maximum is {limit} bytes."), "Global variables use ", "Instruction RAM"] {
                assert!(log.contains(expected), "{expected} missing from {log}");
            }
            assert!(!log.contains("Warning"), "{log}");
            let folder = run_folder(&result);
            let program = std::fs::read(folder.join("blink.ino.bin")).unwrap();
            assert_eq!(result["flash_sha256"], crate::live::sha(&program));
            assert_eq!(result["flash_bytes"], program.len());
            assert!(folder.join("build.json").exists() && !folder.join("work").exists());
            assert!(!folder.join("incomplete").exists());
            if again || !recheck {
                check_firmware(&result, &operation);
            }
            results.push(result);
        }
        if recheck {
            assert_eq!(results[0]["flash_bytes"], results[1]["flash_bytes"]);
        }
    }

    const NAMES: &str = "static_assert(D0 == 16 && D1 == 5 && D2 == 4 && D3 == 0 && D4 == 2 && D5 == 14 && D6 == 12 && D7 == 13 && D8 == 15);";

    mod nodemcu {
        #[test]
        #[ignore = "simulator esp8266: Blink on NodeMCU"]
        fn builds_blink_for_nodemcu() {
            super::check_blink("nodemcu", "NODEMCU_ESP12E", super::NAMES, false);
        }

        #[test]
        #[ignore = "simulator esp8266: Wi-Fi on NodeMCU"]
        fn builds_a_web_server_for_nodemcu() {
            super::super::check_wifi("nodemcu");
        }
    }

    mod d1_mini {
        #[test]
        #[ignore = "simulator esp8266: Blink on D1 mini"]
        fn builds_blink_for_d1_mini() {
            super::check_blink("d1-mini", "WEMOS_D1MINI", super::NAMES, false);
        }

        #[test]
        #[ignore = "simulator esp8266: Wi-Fi on D1 mini"]
        fn builds_a_web_server_for_d1_mini() {
            super::super::check_wifi("d1-mini");
        }
    }

    mod generic {
        #[test]
        #[ignore = "simulator esp8266: Blink on the generic module"]
        fn builds_blink_for_the_generic_module() {
            super::check_blink("esp8266", "GENERIC", "", true);
        }

        #[test]
        #[ignore = "simulator esp8266: Wi-Fi on the generic module"]
        fn builds_a_web_server_for_the_generic_module() {
            super::super::check_wifi("esp8266");
        }

        #[test]
        #[ignore = "simulator esp8266: what does not build"]
        fn says_what_does_not_build_for_esp8266() {
            super::super::check_failures("esp8266");
        }
    }
}

/// The libraries that most sketches for these boards use, and one that belongs to the project.
fn check_wifi(id: &str) {
    let source = include_str!("../../../fixtures/esp8266-web.ino");
    let library = json!({"dir":"Chime","files":{"Chime.h":"#pragma once\nint chime();\n",
        "Chime.cpp":"#include \"Chime.h\"\n#include <Ticker.h>\nstatic Ticker ticker;\nint chime() { ticker.once(1, [] {}); return 7; }\n",
        "library.properties":"name=Chime\nversion=1.0.0\n"}});
    let source = format!("#include <Chime.h>\n{source}\nint used = chime();\n");
    let data = json!({"board":id,"source":source,"tabs":{},"simulate":false,"libraries":[library]});
    let result = Operation::default().run(data.to_string().as_bytes());
    assert!(result["error"].is_null(), "{result:#}");
    assert!(result["flash_bytes"].as_u64().unwrap() > 300_000, "{result:#}");
}

/// Nothing in a log says where the tools are, however a program writes that.
fn check_paths(log: &str) {
    let plain = |text: &str| text.replace('\\', "/").replace("//", "/").to_lowercase();
    assert!(!plain(log).contains(&plain(&std::env::var("SIFLUX_TOOLS").unwrap())), "{log}");
}

fn check_failures(id: &str) {
    let failed = |source: &str| {
        let (result, _) = build(id, source, json!({}));
        (
            result["error"].as_str().unwrap_or_default().to_owned(),
            result["log"].as_str().unwrap_or_default().to_owned(),
        )
    };
    let (_, log) = failed("void setup() {\n  missing();\n}\nvoid loop() {}\n");
    let place = format!("<sketch>{}blink.ino:2:3: error: 'missing' was not declared", std::path::MAIN_SEPARATOR);
    assert!(log.contains(&place), "{log}");
    check_paths(&log);

    let flash = "const char big[1100000] PROGMEM = {1};\nvoid setup() { Serial.println(pgm_read_byte(big + millis())); }\nvoid loop() {}\n";
    let memory =
        "char big[90000];\nvoid setup() {}\nvoid loop() { big[millis()]++; Serial.println(big[micros()]); }\n";
    let code = "void IRAM_ATTR __attribute__((noinline)) big() { asm volatile(\".space 40000\"); }\nvoid setup() { big(); }\nvoid loop() {}\n";
    // The linker takes this one, but there is no room for its variables.
    let almost = flash.replace("1100000", "712000");
    for (source, expected, reason) in [
        (flash, "The program is too big", "irom0_0_seg"),
        (&almost, "The program is too big", "text section exceeds"),
        (memory, "The variables are too big", "dram0_0_seg"),
        (code, "Too much code", "iram1_0_seg"),
        (
            "int gone();\nvoid setup() { gone(); }\nvoid loop() {}\n",
            "offline tool failed",
            "undefined reference to",
        ),
    ] {
        let (error, log) = failed(source);
        assert!(error.contains(expected) && log.contains(reason), "{expected}: {error}\n{log}");
        check_paths(&log);
    }

    // The limits that Arduino gets are those of the linker.
    let root = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap());
    let core = root.join("esp8266/data/packages/esp8266/hardware/esp8266/3.1.2");
    let menus = std::fs::read_to_string(core.join("boards.txt")).unwrap();
    for board in crate::boards::fixed().filter(|board| board.family() == Family::Esp8266) {
        let name = board.fqbn().rsplit(':').next().unwrap().to_owned();
        let menu = format!("{name}.menu.eesz.");
        // The first of a menu is what a build without settings gets.
        let line =
            menus.lines().find(|line| line.starts_with(&menu) && line.contains(".build.flash_ld=")).unwrap();
        let script =
            std::fs::read_to_string(core.join("tools/sdk/ld").join(line.split_once('=').unwrap().1)).unwrap();
        let region = script.lines().find(|line| line.contains("irom0_0_seg :")).unwrap();
        let length = region.rsplit_once("0x").unwrap().1.trim();
        assert_eq!(u64::from_str_radix(length, 16).unwrap(), board.flash_limit(), "{} {line}", board.id);
    }
}
