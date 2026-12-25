use super::*;

#[test]
fn build_profiles() {
    let mut ids = std::collections::BTreeSet::new();
    let mut targets = std::collections::BTreeSet::new();
    for board in crate::boards::fixed() {
        assert!(ids.insert(board.id));
        assert!(targets.insert(board.fqbn()));
        assert_eq!(board.args(&[])[5..7], ["--fqbn".into(), board.fqbn()]);
        let start = match board.family() {
            Family::Avr => "arduino:avr:",
            Family::Esp32 => "esp32:esp32:",
            Family::Esp8266 => "esp8266:esp8266:",
            Family::Added => unreachable!(),
        };
        assert!(board.fqbn().starts_with(start));
        assert_eq!(
            board.flash_limit(),
            match board.id {
                "esp32cam" | "nano-esp32" => 3145728,
                "xiao-s3" => 3342336,
                "nodemcu" | "d1-mini" => 1044464,
                "esp8266" => 958448,
                _ if board.family() == Family::Esp32 => 1310720,
                "uno" => 32256,
                "mega2560" => 253952,
                "mega1280" => 126976,
                "leonardo" | "micro" | "mini" => 28672,
                id if id.contains("168") => 14336,
                _ => 30720,
            }
        );
    }
    assert_eq!(ids.len(), 37);
}

#[test]
#[ignore = "simulator avr: compiler failure"]
fn bad_sketch_cannot_reuse_previous_output() {
    let root = private_root().unwrap();
    let before = execute("2hz", include_bytes!("../../fixtures/2hz.ino")).unwrap();
    let runs = root.join("runs");
    let prior = runs.join(before["evidence"]["run"].as_str().unwrap());
    let prior_hex = fs::read(prior.join("blink.ino.hex")).unwrap();
    let existing: Vec<_> = fs::read_dir(&runs).unwrap().map(|entry| entry.unwrap().path()).collect();
    let error = execute("bad-sketch", b"#error deliberate compiler failure\r\n")
        .expect_err("bad source must fail before simulation");
    assert_eq!(error.to_string(), "offline tool failed");
    let failed =
        fs::read_dir(&runs).unwrap().map(|entry| entry.unwrap().path()).find(|p| !existing.contains(p)).unwrap();
    assert!(failed.join("incomplete").exists());
    assert!(failed.join("work/blink/blink.ino").exists());
    for name in ["blink.ino.hex", "flash.bin", "manifest.json", "trace.json"] {
        assert!(!failed.join(name).exists(), "{name} reused");
    }
    assert_eq!(fs::read(prior.join("blink.ino.hex")).unwrap(), prior_hex);
}
