use super::*;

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
