//! The command line against real tools, and its behavior without them.
use serde_json::Value;
use std::{env, fs, path::Path, process::Command};

#[test]
#[ignore = "simulator avr: the four recorded checks"]
fn live_runs_match_the_recorded_traces() {
    let home = env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS first");
    for (id, exit) in [("2hz", 0), ("1hz", 1), ("stuck-high", 1), ("pullup", 1)] {
        let output = Command::new(env!("CARGO_BIN_EXE_embedded-lab")).arg(id).output().unwrap();
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(summary["backend"], "simavr 1.7 (atmega328p)");
        let run = Path::new(&home).join("runs").join(summary["evidence"]["run"].as_str().unwrap());
        assert!(!run.join("incomplete").exists());
        let read = |path: &Path| -> Value { serde_json::from_slice(&fs::read(path).unwrap()).unwrap() };
        assert_eq!(read(&run.join("manifest.json"))["summary"], summary);
        let recorded = read(Path::new(&format!("tests/recorded/{id}.json")));
        assert_eq!(read(&run.join("trace.json")), recorded, "{id}");
        // The 1 Hz sketch claims success over serial and must still fail.
        let uart: &[u8] = if id == "1hz" { b"PASS 2 Hz\r\n" } else { b"" };
        assert_eq!(fs::read(run.join("uart.bin")).unwrap(), uart);
    }
}

#[test]
fn missing_tool_never_installs_or_publishes() {
    let mut nonce = [0; 12];
    use ring::rand::SecureRandom;
    ring::rand::SystemRandom::new().fill(&mut nonce).unwrap();
    let root = env::temp_dir().canonicalize().unwrap().join(format!("missing µ {nonce:x?}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    }
    #[cfg(windows)]
    fs::create_dir(&root).unwrap();
    fs::write(root.join("ready"), br#"{"simavr_archive":""}"#).unwrap();
    let invoke = |arg| {
        Command::new(env!("CARGO_BIN_EXE_embedded-lab"))
            .env("SIFLUX_TOOLS", &root)
            .env("SIFLUX_DISCONNECTED", "1")
            .arg(arg)
            .output()
            .unwrap()
    };
    assert_eq!(invoke("../2hz").status.code(), Some(3));
    assert!(!root.join("runs").exists());
    let result = invoke("2hz");
    assert_eq!(result.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&result.stderr).contains("missing tool: arduino-cli"), "{result:?}");
    assert!(!root.join("data").exists());
    let run = fs::read_dir(root.join("runs")).unwrap().next().unwrap().unwrap().path();
    assert!(run.join("incomplete").exists());
    assert!(!run.join("manifest.json").exists());
    fs::remove_dir_all(root).unwrap();
}
