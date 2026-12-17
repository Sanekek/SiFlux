//! Experimental GPIO register observation, independent of guest UART output.
use super::*;

const QEMU_SHA256: &str = "939874d6509a0a2a5ce0c93d98533777ff54b1b4297e90e242c4318ac21f884f";
const PATCH: &[u8] = include_bytes!("../../../tools/esp32-gpio.patch");
const S2_MACHINE: &[u8] = include_bytes!("../../../tools/esp32s2.inc.c");
const S2_ROM: &str = "esp32s2-rom.bin";
const S2_ROM_HASH: &str = "7f9c7d4761d909a7f06fa99189229e05d09f72f5d9be1877c42295186661c98c";
const VERSION: &str = "Espressif QEMU 9.2.2-20261109 · GPIO13 registers";

pub(crate) fn machine(id: &str) -> Option<&'static str> {
    match id {
        "esp32" | "esp32cam" | "nodemcu-32s" | "esp32doit-devkit-v1" | "lolin32" => Some("esp32"),
        "esp32s2" => Some("esp32s2"),
        "esp32s3" => Some("esp32s3"),
        "esp32c3" => Some("esp32c3"),
        "esp32c6" => Some("esp32c6"),
        _ => None,
    }
}

fn files(machine: &str) -> &'static [&'static str] {
    match machine {
        "esp32c3" => &["qemu-system-riscv32", "esp32c3-rom.bin"],
        "esp32c6" => &["qemu-system-riscv32", "esp32c6-rom.bin"],
        "esp32s2" => &["qemu-system-xtensa", S2_ROM],
        "esp32s3" => &["qemu-system-xtensa", "esp32s3_rev0_rom.bin"],
        _ => &["qemu-system-xtensa", "esp32-v3-rom.bin", "esp32-v3-rom-app.bin"],
    }
}

fn observer_dir(root: &Path, machine: &str) -> PathBuf {
    root.join(if machine == "esp32s2" { "esp-qemu-s2" } else { "esp-qemu" })
}

pub(super) fn preflight(root: &Path, machine: &str) -> Result<Value> {
    let dir = observer_dir(root, machine);
    let ready = dir.join("ready.json");
    if machine == "esp32s2" && !ready.is_file() {
        return Err("Missing S2 prototype. Run python3 tools/esp32_qemu.py /absolute/cache --s2".into());
    }
    if !ready.is_file() {
        return Err("Missing ESP simulator. Run python3 tools/esp32_qemu.py with the pinned source cache.".into());
    }
    check_path(&ready)?;
    let pins: Value = serde_json::from_slice(&read(&ready, 4096)?)?;
    if pins["patch"] != sha(PATCH) || pins["sources"]["qemu"] != QEMU_SHA256 {
        return Err("ESP simulator version mismatch".into());
    }
    if machine == "esp32s2" && (pins["s2_machine"] != sha(S2_MACHINE) || pins[S2_ROM] != S2_ROM_HASH) {
        return Err("S2 machine or ROM version mismatch".into());
    }
    if machine == "esp32c6" && pins["esp32c6-rom.bin"].is_null() {
        return Err("Missing C6 ROM. Run python3 tools/esp32_qemu.py /absolute/cache --add-c6".into());
    }
    for name in files(machine) {
        verify(&dir.join(name), pins[*name].as_str().ok_or("Missing ESP simulator digest")?)?;
    }
    Ok(pins)
}

// QEMU reports virtual nanoseconds. Use the fixed scorer's 16 MHz time
// base, retaining the original trace. Colliding ticks remain inconclusive.
fn parse(raw: &[u8]) -> Result<Trace> {
    let mut trace = Trace { events: vec![], end_exclusive: 0, truncated: false };
    let mut previous = None;
    for (index, line) in std::str::from_utf8(raw)?.lines().enumerate() {
        if trace.end_exclusive != 0 {
            return Err("Trailing GPIO data".into());
        }
        if line == "end 4500000000" {
            trace.end_exclusive = crate::END;
        } else if line == "overflow" {
            trace.truncated = true;
        } else {
            let (ns, state) = line.split_once(' ').ok_or("Malformed GPIO trace")?;
            let ns: u64 = ns.parse()?;
            let state: u8 = state.parse()?;
            if state > 3
                || ns >= 4_500_000_000
                || index >= crate::MAX_EVENTS
                || (trace.events.is_empty() && (ns != 0 || state != 0))
            {
                return Err("Unexpected GPIO observation".into());
            }
            if previous.is_some_and(|t| ns <= t) {
                trace.truncated = true;
            }
            previous = Some(ns);
            // Preserve the state at the end of the fixed ROM boot allowance.
            if ns <= 500_000_000 {
                trace.events.clear();
            }
            trace.events.push(crate::Event {
                cycle: ns.saturating_sub(500_000_000) * crate::CLOCK / 1_000_000_000,
                output: Some(state & 2 != 0),
                high: state & 1 != 0,
            });
        }
    }
    if trace.truncated {
        trace.end_exclusive = 0;
    }
    Ok(trace)
}

pub(super) fn run(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    machine: &str,
    pins: Value,
    result: &mut Value,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    if preflight(root, machine)? != pins {
        return Err("ESP simulator changed during build".into());
    }
    let work = dir.join("work");
    let sim = work.join("sim");
    private_dir(&sim)?;
    let tool_dir = observer_dir(root, machine);
    let program = tool_dir.join(files(machine)[0]);
    let roms = tool_dir.to_str().ok_or("Invalid ESP tool path")?;
    fs::copy(dir.join("flash.bin"), sim.join("flash.bin"))?;
    let mut args = vec![
        "-L",
        roms,
        "-machine",
        machine,
        "-nodefaults",
        "-display",
        "none",
        "-monitor",
        "none",
        "-serial",
        "file:/dev/stdout",
        "-nic",
        "none",
        "-no-reboot",
        "-icount",
        "shift=3,sleep=off",
    ];
    if machine == "esp32s2" {
        // The S2 prototype loads both files directly from the private working directory.
        fs::copy(tool_dir.join(S2_ROM), sim.join(S2_ROM))?;
        verify(&sim.join(S2_ROM), S2_ROM_HASH)?;
    } else {
        args.extend(["-drive", "file=flash.bin,if=mtd,format=raw"]);
    }
    let start = Instant::now();
    let logs = process::run(control, root, &sim, &program, &args, deadline)?;
    let raw = read(&sim.join("gpio13.trace"), 1_500_000)?;
    let trace = parse(&raw)?;
    fs::write(dir.join("gpio13.trace"), &raw)?;
    let uart = &logs[0].bytes;
    fs::write(dir.join("uart.bin"), uart)?;
    let mut data = crate::summary(&crate::score(&trace));
    data["pin"] = json!("GPIO13");
    data["backend"] = if machine == "esp32s2" {
        json!(format!("{VERSION} · S2 prototype with S3 CPU model"))
    } else {
        json!(VERSION)
    };
    data["uart_omitted"] = json!(logs[0].discarded_bytes + uart.len().saturating_sub(4096));
    result["measurement"] = crate::desktop::display_measurement(&trace, &uart[..uart.len().min(4096)], data);
    result["simulation"] = json!({"machine":machine,"observer":pins,"trace_sha256":sha(&raw),"uart_sha256":sha(uart),
        "time_unit":"virtual ns","window_start_ns":500000000,"icount_shift":3,"reset":"ROM boot","simulation_ms":start.elapsed().as_millis(),"logs":logs});
    write_json(dir, "observation.json", result)?;
    control.check(deadline)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Verdict, score};

    #[test]
    fn virtual_time_and_incomplete_observations() {
        let mut raw = String::from("0 0\n1000000 2\n");
        for i in 4..18 {
            raw.push_str(&format!("{} {}\n", i * 250_000_000u64, 3 - i % 2));
        }
        let verdict = |text: &str| score(&parse(text.as_bytes()).unwrap()).verdict;
        assert_eq!(verdict(&raw), Verdict::Inconclusive);
        let end = "end 4500000000\n";
        assert_eq!(verdict(&format!("{raw}overflow\n{end}")), Verdict::Inconclusive);
        raw.push_str(end);
        assert_eq!(verdict(&raw), Verdict::Pass);
        assert_eq!(verdict(&raw.replace("1000000 2", "500000001 2")), Verdict::Inconclusive);
        assert_eq!(verdict(&raw.replace("1000000000 3\n", "1000000000 1\n")), Verdict::Fail);
        for bad in ["0 1", "0 0\n1 4", "0 0\n4500000000 2", "0 0\nend 4500000000\n2 3", "UART says pass"] {
            assert!(parse(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn selected_machine_and_observer_files() {
        for board in crate::boards::BOARDS {
            let expected = match board.pins {
                Pins::Esp32(0) => Some("esp32"),
                Pins::Esp32(2) => Some("esp32s2"),
                Pins::Esp32(5) => Some("esp32c3"),
                Pins::Esp32(13) => Some("esp32c6"),
                Pins::Esp32(9) => Some("esp32s3"),
                _ => None,
            };
            assert_eq!(machine(board.id), expected);
            if let Some(m) = expected {
                assert_eq!(crate::desktop::check_pin(board.id), Some("GPIO13"));
                assert_eq!(
                    files(m)[0],
                    if matches!(m, "esp32c3" | "esp32c6") { "qemu-system-riscv32" } else { "qemu-system-xtensa" }
                );
            }
        }
    }

    #[test]
    fn c6_requires_its_own_rom_without_breaking_c3() -> Result<()> {
        let root = env::temp_dir().canonicalize()?.join(new_id("c6")?);
        let dir = root.join("esp-qemu");
        fs::create_dir_all(&dir)?;
        let mut pins = json!({"patch":sha(PATCH),"sources":{"qemu":QEMU_SHA256}});
        for name in files("esp32c3") {
            fs::write(dir.join(name), name)?;
            pins[*name] = json!(sha(name.as_bytes()));
        }
        write_json(&dir, "ready.json", &pins)?;
        preflight(&root, "esp32c3")?;
        assert!(preflight(&root, "esp32s2").unwrap_err().to_string().contains("--s2"));
        let s2 = observer_dir(&root, "esp32s2");
        fs::create_dir(&s2)?;
        write_json(&s2, "ready.json", &pins)?;
        assert!(preflight(&root, "esp32s2").unwrap_err().to_string().contains("version mismatch"));
        assert!(preflight(&root, "esp32c6").unwrap_err().to_string().contains("--add-c6"));
        pins["esp32c6-rom.bin"] = json!(sha(b"c6"));
        write_json(&dir, "ready.json", &pins)?;
        fs::write(dir.join("esp32c6-rom.bin"), b"c3")?;
        assert!(preflight(&root, "esp32c6").is_err());
        fs::write(dir.join("esp32c6-rom.bin"), b"c6")?;
        preflight(&root, "esp32c6")?;
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn observer_required_only_for_simulation() {
        let root = env::temp_dir().join(new_id("absent").unwrap());
        assert!(preflight(&root, "esp32").unwrap_err().to_string().contains("esp32_qemu.py"));
        assert!(!root.exists());
    }
}
