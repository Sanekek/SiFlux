//! Compare both real CLI runs with the original M1a observations.
use embedded_lab::{END, Trace};
use serde_json::Value;
use std::{env, fs, path::Path, process::Command};

fn json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
#[ignore = "requires an explicitly provisioned M1A_HOME with Arduino CLI and simavr"]
fn compare_uno_images() {
    let home = env::var_os("M1A_HOME").expect("set M1A_HOME first");
    // simavr 1.7 models one extra UART bit and waits for an empty TX buffer.
    for (id, exit, offset) in [("2hz", 0, 0), ("1hz", 1, 33_350)] {
        let output = Command::new(env!("CARGO_BIN_EXE_embedded-lab"))
            .arg(id)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        assert!(output.stdout.len() <= 4096);
        let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(summary["backend"], "simavr 1.7 (atmega328p)");
        let run = Path::new(&home)
            .join("runs")
            .join(summary["evidence"]["run"].as_str().unwrap());
        assert!(!run.join("incomplete").exists());
        let baseline = Path::new("evidence/m1a").join(id);
        let original = json(&baseline.join("manifest.json"));
        let current = json(&run.join("manifest.json"));
        assert_eq!(current["summary"], summary);
        for key in ["source", "hex", "flash"] {
            assert_eq!(
                current["sha256"][key], original["sha256"][key],
                "{id} {key}"
            );
        }
        // M1b rejects redundant transitions. Preserve the original check digest in M1a.
        let check = ring::digest::digest(&ring::digest::SHA256, include_bytes!("../src/lib.rs"));
        let hex: String = check.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(current["sha256"]["check"], hex);
        for key in ["verdict", "reason", "interval_count"] {
            assert_eq!(summary[key], original["summary"][key]);
        }
        let expected_uart: &[u8] = if id == "1hz" { b"PASS 2 Hz\r\n" } else { b"" };
        assert_eq!(fs::read(run.join("uart.bin")).unwrap(), expected_uart);

        let read_trace = |dir: &Path| -> Trace {
            serde_json::from_slice(&fs::read(dir.join("trace.json")).unwrap()).unwrap()
        };
        let before = read_trace(&baseline);
        let after = read_trace(&run);
        assert!(!after.truncated);
        assert_eq!(after.end_exclusive, END);
        assert_eq!(before.events.len(), after.events.len());
        for (old, new) in before.events.iter().zip(&after.events) {
            assert_eq!((old.output, old.high), (new.output, new.high));
            let expected = if old.cycle == 0 {
                0
            } else {
                old.cycle + offset
            };
            assert_eq!(new.cycle, expected, "{id} transition at {}", old.cycle);
        }
    }
}

#[test]
fn missing_tool_never_installs_or_publishes() {
    let mut nonce = [0; 12];
    use ring::rand::SecureRandom;
    ring::rand::SystemRandom::new().fill(&mut nonce).unwrap();
    let root = env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("missing µ {nonce:x?}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    }
    #[cfg(windows)]
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("ready"),
        br#"{"observer_binary":"","observer_source":"","simavr_archive":""}"#,
    )
    .unwrap();
    let invoke = |arg| {
        Command::new(env!("CARGO_BIN_EXE_embedded-lab"))
            .env("M1A_HOME", &root)
            .env("M1B_DISCONNECTED", "1")
            .arg(arg)
            .output()
            .unwrap()
    };
    assert_eq!(invoke("../2hz").status.code(), Some(3));
    assert!(!root.join("runs").exists());
    let result = invoke("2hz");
    assert_eq!(result.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("missing tool: observe"),
        "{result:?}"
    );
    assert!(!root.join("data").exists());
    let run = fs::read_dir(root.join("runs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(run.join("incomplete").exists());
    assert!(!run.join("manifest.json").exists());
    fs::remove_dir_all(root).unwrap();
}
