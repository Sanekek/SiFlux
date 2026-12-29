//! Experimental GPIO register observation, independent of guest UART output.
use super::*;

const QEMU_SHA256: &str = "939874d6509a0a2a5ce0c93d98533777ff54b1b4297e90e242c4318ac21f884f";
const PANEL: &[u8] = include_bytes!("../../../tools/esp-panel.inc.c");
const PATCH: &[u8] = include_bytes!("../../../tools/esp32-gpio.patch");
const S2_MACHINE: &[u8] = include_bytes!("../../../tools/esp32s2.inc.c");
const S2_ROM: &str = "esp32s2-rom.bin";
const S2_ROM_HASH: &str = "7f9c7d4761d909a7f06fa99189229e05d09f72f5d9be1877c42295186661c98c";
const VERSION: &str = "Espressif QEMU 9.2.2-20261109 · GPIO13 registers";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EspUartMode {
    /// Live bidirectional UART0 RX/TX over QEMU stdio chardev.
    Bidirectional,
    /// Live bidirectional UART0 RX/TX, but Espressif QEMU 9.2.2 C6 UART
    /// interrupts only on RXFIFO_FULL (not RX timeout).
    BidirectionalFifoFull,
    /// Live UART0 TX only (experimental S2 prototype has no UART0 RX peripheral).
    TxOnly,
}

pub(crate) fn machine(id: &str) -> Option<&'static str> {
    match crate::boards::find(id)?.pins {
        Pins::Esp32(chip, _) => chip_name(chip),
        Pins::Avr(_) | Pins::Esp8266(_) | Pins::Added(_) => None,
    }
}

pub(crate) fn uart_mode(machine: &str) -> EspUartMode {
    match machine {
        "esp32s2" => EspUartMode::TxOnly,
        "esp32c6" => EspUartMode::BidirectionalFifoFull,
        _ => EspUartMode::Bidirectional,
    }
}

pub fn board_uart_mode(board: &str) -> Option<EspUartMode> {
    machine(board).map(uart_mode)
}

pub const SIM_FOLDER: &str = "esp-sim";

const XTENSA: &str = if cfg!(windows) { "qemu-system-xtensa.exe" } else { "qemu-system-xtensa" };
const RISCV32: &str = if cfg!(windows) { "qemu-system-riscv32.exe" } else { "qemu-system-riscv32" };
const ESP_UART_TAIL_LIMIT: usize = 65_536;

fn push_uart_tail(control: &process::Control, chunk: &[u8], now: Duration) {
    if chunk.is_empty() {
        return;
    }
    if let Ok(mut slot) = control.uart.lock() {
        slot.0 = slot.0.saturating_add(chunk.len() as u64);
        if let Ok(mut ends) = control.line_ends.lock() {
            // QEMU sends at any speed, so this is only the usual baud rate.
            ends.arrived(chunk, slot.0, 115_200, now);
        }
        if chunk.len() >= ESP_UART_TAIL_LIMIT {
            slot.1.clear();
            slot.1.extend_from_slice(&chunk[chunk.len() - ESP_UART_TAIL_LIMIT..]);
        } else {
            let overflow = (slot.1.len() + chunk.len()).saturating_sub(ESP_UART_TAIL_LIMIT);
            if overflow > 0 {
                slot.1.drain(..overflow);
            }
            slot.1.extend_from_slice(chunk);
        }
    }
}

/// Non-blocking host-to-QEMU stdin bridge for live ESP32 UART0 RX.
#[derive(Default)]
struct UartTxPump {
    buf: Vec<u8>,
    offset: usize,
    closed: bool,
}

impl UartTxPump {
    fn poll(
        &mut self,
        control: &process::Control,
        ready: bool,
        command: u128,
        pipe: Option<&mut dyn std::io::Write>,
    ) -> std::io::Result<()> {
        use crate::desktop::UartInput;
        let close = |control: &process::Control| -> std::io::Result<()> {
            let mut slot =
                control.uart_input.lock().map_err(|_| std::io::Error::other("UART input unavailable"))?;
            *slot = UartInput::Closed;
            Ok(())
        };
        if self.closed || command & 1 != 0 {
            self.buf.clear();
            self.offset = 0;
            return close(control);
        }
        if !ready {
            return Ok(());
        }
        if command & 2 != 0 {
            return Ok(());
        }
        if self.buf.is_empty() {
            let mut slot =
                control.uart_input.lock().map_err(|_| std::io::Error::other("UART input unavailable"))?;
            match std::mem::replace(&mut *slot, UartInput::Ready) {
                UartInput::Closed | UartInput::Ready => (),
                UartInput::Queued(bytes) => {
                    self.buf = bytes;
                    self.offset = 0;
                    *slot = UartInput::Pending;
                }
                UartInput::Pending => {
                    *slot = UartInput::Pending;
                }
            }
        }
        if self.buf.is_empty() {
            return Ok(());
        }
        let Some(pipe) = pipe else {
            self.buf.clear();
            self.closed = true;
            return close(control);
        };
        while self.offset < self.buf.len() {
            match pipe.write(&self.buf[self.offset..]) {
                Ok(0) => {
                    self.buf.clear();
                    self.offset = 0;
                    self.closed = true;
                    return close(control);
                }
                Ok(n) => self.offset += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {
                    self.buf.clear();
                    self.offset = 0;
                    self.closed = true;
                    return close(control);
                }
                Err(e) => return Err(e),
            }
        }
        self.buf.clear();
        self.offset = 0;
        let mut slot = control.uart_input.lock().map_err(|_| std::io::Error::other("UART input unavailable"))?;
        if matches!(*slot, UartInput::Pending) {
            *slot = UartInput::Ready;
        }
        Ok(())
    }
}

fn files(machine: &str) -> &'static [&'static str] {
    match machine {
        "esp32c3" => &[RISCV32, "esp32c3-rom.bin"],
        "esp32c6" => &[RISCV32, "esp32c6-rom.bin"],
        "esp32s2" => &[XTENSA, S2_ROM],
        "esp32s3" => &[XTENSA, "esp32s3_rev0_rom.bin"],
        _ => &[XTENSA, "esp32-v3-rom.bin", "esp32-v3-rom-app.bin"],
    }
}

fn observer_dir(root: &Path, machine: &str) -> PathBuf {
    root.join(if machine == "esp32s2" { "esp-qemu-s2" } else { "esp-qemu" })
}

fn panel_dir(root: &Path) -> PathBuf {
    let installed = root.join(SIM_FOLDER);
    if installed.join("ready.json").is_file() { installed } else { root.join(format!("esp-panel-{}", sha(PANEL))) }
}

fn tool_dir(root: &Path, machine: &str, panel: bool) -> PathBuf {
    if panel { panel_dir(root) } else { observer_dir(root, machine) }
}

/// True when the interactive ESP32 simulator is installed in [`SIM_FOLDER`] and verified for all chips.
pub fn sim_installed(root: &Path) -> bool {
    let dir = root.join(SIM_FOLDER);
    dir.join("ready.json").is_file()
        && ["esp32", "esp32s2", "esp32s3", "esp32c3", "esp32c6"]
            .into_iter()
            .all(|machine| preflight_dir(&dir, machine, true).is_ok())
}

fn safe_rel_path(rel: &str) -> bool {
    let path = Path::new(rel);
    !rel.is_empty()
        && !path.is_absolute()
        && path.components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn verify(dir: &Path, name: &str, expected: &str) -> Result<()> {
    if safe_rel_path(name) && packages::intact(&dir.join(name), expected) {
        return Ok(());
    }
    Err(format!(
        "The ESP32 simulator is damaged: {name} is missing or not the original. Remove ESP32 simulator in Tools → Compiler setup, then install it again."
    )
    .into())
}

pub(super) fn preflight(root: &Path, machine: &str, panel: bool) -> Result<Value> {
    preflight_dir(&tool_dir(root, machine, panel), machine, panel)
}

fn preflight_dir(dir: &Path, machine: &str, panel: bool) -> Result<Value> {
    let ready = dir.join("ready.json");
    if panel && !ready.is_file() {
        return Err("Missing ESP32 simulator. Install it in Tools → Compiler setup.".into());
    }
    if machine == "esp32s2" && !ready.is_file() {
        return Err("Missing S2 prototype. Run python3 tools/esp32_qemu.py /absolute/cache --s2".into());
    }
    if !ready.is_file() {
        return Err("Missing ESP simulator. Run python3 tools/esp32_qemu.py with the pinned source cache.".into());
    }
    check_unlinked(&ready)?;
    let pins: Value = serde_json::from_slice(&read(&ready, 16_384)?)?;
    if (panel && pins["panel"] != sha(PANEL))
        || pins["patch"] != sha(PATCH)
        || pins["sources"]["qemu"] != QEMU_SHA256
    {
        return Err("ESP simulator version mismatch".into());
    }
    if machine == "esp32s2" && (pins["s2_machine"] != sha(S2_MACHINE) || pins[S2_ROM] != S2_ROM_HASH) {
        return Err("S2 machine or ROM version mismatch".into());
    }
    if machine == "esp32c6" && pins["esp32c6-rom.bin"].is_null() {
        return Err("Missing C6 ROM. Run python3 tools/esp32_qemu.py /absolute/cache --add-c6".into());
    }
    for name in files(machine) {
        verify(dir, name, pins[*name].as_str().ok_or("Missing ESP simulator digest")?)?;
    }
    if let Some(libs) = pins.get("libs") {
        let libs = libs.as_object().ok_or("Invalid ESP simulator library list")?;
        for (rel, digest) in libs {
            verify(dir, rel, digest.as_str().ok_or("Missing ESP simulator library digest")?)?;
        }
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
    sketch: &crate::desktop::Sketch,
    pins: Value,
    result: &mut Value,
) -> Result<()> {
    let machine = machine(sketch.board.id).ok_or("Unsupported ESP board")?;
    let panel = sketch.panel.is_some();
    let mode = uart_mode(machine);
    let bidirectional = panel && mode != EspUartMode::TxOnly;
    let seconds = if panel { 300 } else { 30 };
    let deadline = Instant::now() + Duration::from_secs(seconds);
    if preflight(root, machine, panel)? != pins {
        return Err("ESP simulator changed during build".into());
    }
    let work = dir.join("work");
    let sim = work.join("sim");
    create_dir(&sim)?;
    let tool_dir = tool_dir(root, machine, panel);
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
        "-chardev",
        "stdio,id=uart0,signal=off",
        "-serial",
        "chardev:uart0",
    ];
    args.extend([
        "-nic",
        "none",
        "-no-reboot",
        "-icount",
        if panel { "shift=3,sleep=on" } else { "shift=3,sleep=off" },
    ]);
    if machine == "esp32s2" {
        // The S2 prototype loads both files directly from the private working directory.
        verify(&tool_dir, S2_ROM, S2_ROM_HASH)?;
        fs::copy(tool_dir.join(S2_ROM), sim.join(S2_ROM))?;
    } else {
        args.extend(["-drive", "file=flash.bin,if=mtd,format=raw"]);
    }
    if matches!(sketch.board.pins, Pins::Esp32(_, Header::NanoEsp32)) {
        // Before a sketch starts, the board looks for a double press of RST. The mark for it is in its PSRAM.
        args.extend(["-m", "8M", "-global", "driver=ssi_psram,property=is_octal,value=true"]);
    }
    let start = Instant::now();
    if let Some(plan) = &sketch.panel {
        let (valid, outputs) = crate::design::chip_gpio(sketch.board.id).ok_or("Missing GPIO map")?;
        let mut inputs = 0u64;
        let mut external = 0u64;
        let mut high = 0u64;
        // QEMU takes no command in the first second and treats every contact as open. A sensor
        // that starts on is therefore described by its other side: open and on.
        let mut inverted = 0u64;
        for c in plan.inputs.values() {
            if c.pin >= 64 || valid & (1 << c.pin) == 0 {
                return Err("Invalid GPIO contact".into());
            }
            inputs |= 1 << c.pin;
            if c.pull {
                external |= 1 << c.pin;
            }
            let invert = c.driven && c.closed;
            inverted |= u64::from(invert) << c.pin;
            if c.active_high != invert {
                high |= 1 << c.pin;
            }
        }
        let encode = |command: u128| (command as u64 ^ inverted << 2).to_le_bytes();
        let file = fs::File::options().create_new(true).read(true).write(true).open(sim.join("panel"))?;
        // The original 56 GPIO bytes precede a GPIO mask, 16 channel keys,
        // an eight-byte ownership flag and 100 rows of 16 little-endian mV values.
        // QEMU clears the flag only after copying the entire block.
        file.set_len(3288)?;
        let mut adc_mv = None;
        let mut adc = if let Some(config) = &plan.adc {
            let mut keys = [0u8; 16];
            let mut mask = 0u64;
            for (slot, &pin) in config.gpios.iter().enumerate() {
                let mapping = crate::design::esp_adc(sketch.board.id, pin).ok_or("Missing ESP ADC mapping")?;
                keys[slot] = mapping.unit * 16 + mapping.channel;
                mask |= 1 << pin;
            }
            platform::write_all_at(&file, &mask.to_le_bytes(), 56)?;
            platform::write_all_at(&file, &keys, 64)?;
            let graph = sketch.circuit.as_ref().ok_or("Missing ADC circuit")?;
            Some((config, crate::design::analog::adc::Feed::new(graph, config)?))
        } else {
            None
        };
        let mut queue = |positions: &std::collections::BTreeMap<String, u16>| -> std::io::Result<_> {
            let Some((config, feed)) = &mut adc else { return Ok(None) };
            let block = feed.block(config, positions).map_err(std::io::Error::other)?;
            platform::write_all_at(&file, &block, 88)?;
            platform::write_all_at(&file, &1u64.to_le_bytes(), 80)?;
            let last = &block[block.len() - 32..];
            Ok(Some(std::array::from_fn(|i| u16::from_le_bytes([last[i * 2], last[i * 2 + 1]]))))
        };
        if plan.adc.is_some() {
            let positions = control.adc.lock().map_err(|_| "ADC unavailable")?.clone();
            adc_mv = queue(&positions)?;
        }
        platform::write_all_at(&file, &external.to_le_bytes(), 40)?;
        platform::write_all_at(&file, &high.to_le_bytes(), 48)?;
        platform::write_all_at(&file, &inputs.to_le_bytes(), 0)?;
        let first = control.panel.lock().map_err(|_| "Panel unavailable")?.0;
        platform::write_all_at(&file, &encode(first), 8)?;
        write_json(dir, "circuit.json", &json!(sketch.circuit))?;
        result["circuit_sha256"] =
            json!(sha(&read(&dir.join("circuit.json"), crate::design::MAX_CIRCUIT as u64)?));
        let uart_mode_label = match mode {
            EspUartMode::Bidirectional => "bidirectional",
            EspUartMode::BidirectionalFifoFull => "bidirectional_fifo_full",
            EspUartMode::TxOnly => "tx_only",
        };
        result["interactive"] = json!({"backend":"Espressif QEMU 9.2.2-20261109 · GPIO registers","machine":machine,
            "s2_prototype":machine=="esp32s2","plan":plan,"observer":pins,"icount_shift":3,
            "icount_sleep":true,"uart_rx":bidirectional,"uart_mode":uart_mode_label,
            "coverage":if bidirectional {
                "GPIO OUT/ENABLE, digital pulls, wired contacts and live bidirectional UART0. Unbiased unwired inputs read low. No pad routing, peripheral signals or electrical verdict."
            } else {
                "GPIO OUT/ENABLE, digital pulls, wired contacts and UART0 TX capture. Unbiased unwired inputs read low. No pad routing, peripheral signals or electrical verdict."
            },
            "step_ns":10000000,"first_sample_ns":1000000000,"controls_recorded":false});
        if plan.adc.is_some() {
            result["interactive"]["backend"] = json!("Espressif QEMU 9.2.2-20261109 · GPIO and SAR ADC registers");
            result["interactive"]["coverage"] = json!(if bidirectional {
                "GPIO OUT/ENABLE, contacts, selected analogRead inputs and live bidirectional UART0. No ADC calibration, attenuation, loading, continuous mode or electrical verdict."
            } else {
                "GPIO OUT/ENABLE, contacts, selected analogRead inputs and UART0 TX capture. No ADC calibration, attenuation, loading, continuous mode or electrical verdict."
            });
            result["interactive"]["adc_model"] = json!({
                "mode":"ideal single-ended one-shot","full_scale_mv":3300,
                "bits":if machine=="esp32s2"{13}else{12},"step_ns":100000,
                "boot":"first block final sample held until first GPIO publication"
            });
        }
        write_json(dir, "build.json", result)?;
        let mut recorder = crate::desktop::capture::Recorder::new(
            control,
            plan,
            "Espressif QEMU 9.2.2-20261109",
            sketch.board.id,
            None,
        )?;
        let mut tx_pump = UartTxPump::default();
        let started = Instant::now();
        let on_stdout = |chunk: &[u8]| push_uart_tail(control, chunk, started.elapsed());
        super::super::set_build_progress(control, 100, "Simulation running");
        let logs = process::run_with_io(
            control,
            root,
            &sim,
            &program,
            crate::platform::Reach::Only { read: &[&tool_dir], write: &[] },
            &args,
            deadline,
            bidirectional,
            &on_stdout,
            |stdin| {
                let mut bytes = [0; 16];
                platform::read_exact_at(&file, &mut bytes, 16)?;
                let levels = u64::from_le_bytes(bytes[..8].try_into().expect("eight level bytes"));
                let direction = u64::from_le_bytes(bytes[8..].try_into().expect("eight direction bytes"));
                let sample = crate::desktop::Sample {
                    adc_mv,
                    ready: levels >> 63 != 0,
                    levels: (levels & valid).into(),
                    outputs: (direction & outputs).into(),
                };
                let command = {
                    let mut state =
                        control.panel.lock().map_err(|_| std::io::Error::other("Panel unavailable"))?;
                    state.1 = sample;
                    state.0
                };
                recorder.poll(sample, command)?;
                platform::write_all_at(&file, &encode(command), 8)?;
                if bidirectional {
                    tx_pump.poll(control, sample.ready, command, stdin)?;
                }
                if plan.adc.is_some() && command & 3 == 0 {
                    let mut ready = [0; 8];
                    platform::read_exact_at(&file, &mut ready, 80)?;
                    if ready == [0; 8] {
                        let positions =
                            control.adc.lock().map_err(|_| std::io::Error::other("ADC unavailable"))?.clone();
                        adc_mv = queue(&positions)?;
                    }
                }
                Ok(())
            },
        )?;
        let mut done = [0; 8];
        platform::read_exact_at(&file, &mut done, 32)?;
        if u64::from_le_bytes(done) != 1 {
            return Err("ESP simulation stopped before panel completion".into());
        }
        let uart = &logs[0].bytes;
        fs::write(dir.join("uart.bin"), uart)?;
        result["interactive"]["uart_sha256"] = json!(sha(uart));
        result["interactive"]["logs"] = json!(logs);
        result["interactive"]["simulation_ms"] = json!(start.elapsed().as_millis());
        write_json(dir, "observation.json", result)?;
        control.check(deadline)?;
        return Ok(());
    }
    super::super::set_build_progress(control, 100, "Running check…");
    let logs = process::run(
        control,
        root,
        &sim,
        &program,
        crate::platform::Reach::Only { read: &[&tool_dir], write: &[] },
        &args,
        deadline,
    )?;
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
mod tests;
