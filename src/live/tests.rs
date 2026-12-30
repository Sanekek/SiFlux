use super::*;

#[test]
#[ignore = "simulator avr: compiler failure"]
fn bad_sketch_cannot_reuse_previous_output() {
    let tools = lock_root().unwrap();
    let ok = crate::desktop::Sketch::parse(
        br#"{"board":"uno","source":"void setup(){} void loop(){}","tabs":{},"simulate":false}"#,
    )
    .unwrap();
    let before = tools.desktop(&process::Control::default(), &ok).unwrap();
    let runs = tools.root.join("runs");
    let prior = runs.join(before["run"].as_str().unwrap());
    let prior_hex = fs::read(prior.join("blink.ino.hex")).unwrap();
    let existing: Vec<_> = fs::read_dir(&runs).unwrap().map(|entry| entry.unwrap().path()).collect();
    let bad = crate::desktop::Sketch::parse(
        br##"{"board":"uno","source":"#error deliberate compiler failure\r\n","tabs":{},"simulate":false}"##,
    )
    .unwrap();
    let error =
        tools.desktop(&process::Control::default(), &bad).expect_err("bad source must fail before simulation");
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
