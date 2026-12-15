//! Trusted desktop builds only. No new CLI or MCP operations.
//! The UI freezes the full snapshot before asking the operator to trust it.
pub use crate::design::{describe, project};
use crate::{Result, Trace, live, process::Control, score, summary};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ffi::{CString, c_char},
    sync::atomic::Ordering,
};

#[derive(Deserialize, serde::Serialize)]
pub(crate) struct Panel {
    pub inputs: BTreeMap<String, Contact>,
    pub outputs: BTreeMap<String, u8>,
}

#[derive(Deserialize, serde::Serialize)]
pub(crate) struct Contact {
    pub pin: u8,
    pub toggle: bool,
    pub pull: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sketch {
    #[serde(default)]
    pub board: crate::boards::Board,
    pub source: String,
    pub tabs: BTreeMap<String, String>,
    pub simulate: bool,
    pub probe: Option<u8>,
    pub circuit: Option<Value>,
    #[serde(skip)]
    pub panel: Option<Panel>,
}

impl Sketch {
    fn parse(input: &[u8]) -> Result<Self> {
        let sketch: Sketch = serde_json::from_slice(input)?;
        if sketch.board != crate::boards::UNO && (sketch.simulate || sketch.circuit.is_some()) {
            return Err(
                "Simulation and wiring require Arduino Uno. Use Build for this board.".into(),
            );
        }
        if let Some(pin) = sketch.probe
            && (!sketch.simulate
                || !matches!(pin, 0 | 2..=13)
                || sketch.circuit.as_ref().is_some_and(|c| c["version"] != 2))
        {
            return Err("pin sampling requires a plain sketch or custom Uno simulation".into());
        }
        if sketch.tabs.len() > 7 {
            return Err("use at most seven additional files".into());
        }
        for name in sketch.tabs.keys() {
            // The ESP32 platform consumes this file as a compiler response file.
            if matches!(sketch.board.pins, crate::boards::Pins::Esp32(_))
                && name.eq_ignore_ascii_case("build_opt.h")
            {
                return Err(
                    "ESP32 reserves build_opt.h for compiler flags. Rename this header.".into(),
                );
            }
            let Some((base, "h" | "cpp")) = name.split_once('.') else {
                return Err("only .h and .cpp tabs are supported".into());
            };
            if !valid_base(base) {
                return Err("invalid tab name".into());
            }
        }
        for file in sketch.tabs.values().chain([&sketch.source]) {
            if file.len() > 65536 || file.contains('\0') {
                return Err("use UTF-8 files up to 64 KiB without NUL".into());
            }
        }
        Ok(sketch)
    }
}

fn valid_base(base: &str) -> bool {
    base.len() <= 32
        && base.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && base.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn measurement(trace: &Trace, uart: &[u8], backend: &str) -> Value {
    let report = score(trace);
    let mut data = summary(&report);
    data["backend"] = json!(backend);
    data["uart"] = json!(uart);
    data["truncated"] = json!(trace.truncated);
    data["end_exclusive"] = json!(trace.end_exclusive);
    // The display never receives an unbounded event vector. Score every edge
    // first, then send a contiguous window around the first offending period.
    let index = report
        .first_violation_cycle
        .map(|t| trace.events.partition_point(|e| e.cycle < t))
        .unwrap_or(0);
    let start = index.saturating_sub(128);
    let end = trace.events.len().min(start + 256);
    data["events"] = json!(&trace.events[start..end]);
    data["omitted"] = json!(trace.events.len() - (end - start));
    data
}

fn validated_panel(data: &Value) -> Result<Panel> {
    let checked = crate::design::describe(&serde_json::to_vec(data)?)?;
    if checked["ready"] != true {
        return Err(checked["issue"].to_string().into());
    }
    Ok(serde_json::from_value(checked["interactive"].clone())?)
}

fn request(control: &Control, input: &[u8]) -> Result<Value> {
    request_with_tools(control, input, None)
}

fn request_with_tools(
    control: &Control,
    input: &[u8],
    tools: Option<&std::path::Path>,
) -> Result<Value> {
    let lock = || match tools {
        Some(path) => {
            live::desktop_tools(path).map_err(|e| format!("Check Tools → Setup and folders. {e}"))
        }
        None => live::lock_root().map_err(|e| e.to_string()),
    };
    if input == b"boards" {
        return Ok(json!({"profiles":crate::boards::BOARDS}));
    }
    if let Some(bytes) = input.strip_prefix(b"wiring:") {
        return crate::design::describe(bytes);
    }
    if let Some(bytes) = input.strip_prefix(b"project:") {
        return crate::design::project(bytes);
    }
    if let Some(bytes) = input.strip_prefix(b"proposal:") {
        return crate::design::propose(bytes);
    }
    #[cfg(test)]
    if input == b"1hz" || input == b"2hz" {
        let (bytes, uart): (&[u8], &[u8]) = if input == b"1hz" {
            (
                include_bytes!("../evidence/m1a/simavr/1hz/trace.json"),
                include_bytes!("../evidence/m1a/simavr/1hz/uart.bin"),
            )
        } else {
            (include_bytes!("../evidence/m1a/simavr/2hz/trace.json"), b"")
        };
        return Ok(
            json!({"measurement":measurement(&serde_json::from_slice(bytes)?, uart, "M1a replay · simavr 1.7")}),
        );
    }
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("desktop builds await host qualification, use replay".into());
    }
    let sketch = prepared(input)?;
    if sketch.panel.is_some() {
        return lock()?.desktop(control, &sketch);
    }
    if sketch.simulate
        && let Some(data) = &sketch.circuit
    {
        let mut graph: crate::circuit::Graph = serde_json::from_value(data.clone())?;
        graph.normalize()?;
        let obs = lock()?.button(
            control,
            &live::new_id("button")?,
            &graph,
            sketch.source.as_bytes(),
            &sketch.tabs,
        )?;
        let mut result = obs.summary.clone();
        result["flash_sha256"] = obs.digests["flash"].clone();
        let mut data = obs.summary;
        data["end_exclusive"] = json!(obs.trace.end_exclusive);
        data["truncated"] = json!(obs.trace.truncated);
        data["events"] = json!(obs.trace.events.iter().take(256).collect::<Vec<_>>());
        data["omitted"] = json!(obs.trace.events.len().saturating_sub(256));
        result["measurement"] = data;
        return Ok(result);
    }
    lock()?.desktop(control, &sketch)
}

/// Fixed profiles shared by the desktop frontends.
pub fn boards() -> Value {
    json!(crate::boards::BOARDS)
}

/// Check a frozen snapshot without loading tools or touching the filesystem.
pub fn validate(input: &[u8]) -> Result<()> {
    if input.len() > 3_200_000 {
        return Err("request too large".into());
    }
    prepared(input).map(|_| ())
}

fn prepared(input: &[u8]) -> Result<Sketch> {
    let mut sketch = Sketch::parse(input)?;
    if let Some(pin) = sketch.probe {
        let panel = match &sketch.circuit {
            None => Panel {
                inputs: BTreeMap::new(),
                outputs: BTreeMap::new(),
            },
            Some(data) => validated_panel(data)?,
        };
        if pin != 0 && !panel.inputs.values().any(|contact| contact.pin == pin) {
            return Err("choose a wired digital contact for the pin test".into());
        }
        sketch.panel = Some(panel);
    } else if sketch.simulate
        && let Some(data) = &sketch.circuit
    {
        if data["version"] == 2 {
            sketch.panel = Some(validated_panel(data)?);
        } else {
            let mut graph: crate::circuit::Graph = serde_json::from_value(data.clone())?;
            graph.normalize()?;
        }
    }
    Ok(sketch)
}

/// One worker per operator-approved snapshot. Only the worker calls run.
/// The event loop can cancel and exchange panel state without FFI or blocking.
pub struct Operation(Control);

impl Default for Operation {
    fn default() -> Self {
        Self(Control {
            diagnostics: Some(Default::default()),
            ..Default::default()
        })
    }
}

impl Operation {
    pub fn run(&self, snapshot: &[u8]) -> Value {
        self.run_with_tools(snapshot, None)
    }

    /// Only the desktop operator configuration may select a tool directory.
    pub fn run_with_tools(&self, snapshot: &[u8], tools: Option<&std::path::Path>) -> Value {
        if snapshot.len() > 3_200_000 || snapshot.first() != Some(&b'{') {
            return json!({"error":"Expected a bounded sketch snapshot"});
        }
        match request_with_tools(&self.0, snapshot, tools) {
            Ok(value) => value,
            Err(e) => {
                let log = self
                    .0
                    .diagnostics
                    .as_ref()
                    .and_then(|d| d.lock().ok())
                    .map(|d| d.clone());
                json!({"error":e.to_string(),"log":log})
            }
        }
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn panel(&self, command: u16) -> u32 {
        self.0.command.store(command, Ordering::Relaxed);
        self.0.sample.load(Ordering::Relaxed)
    }

    pub fn uart(&self, previous: u64) -> Option<(u64, Vec<u8>)> {
        let data = self.0.uart.try_lock().ok()?;
        (data.0 != previous).then(|| data.clone())
    }
}

// One owned handle per operation. The caller keeps it alive until the worker
// finishes. Cancellation and panel polling may run concurrently. No exceptions cross FFI.
#[unsafe(no_mangle)]
pub extern "C" fn lab_control() -> *mut Control {
    Box::into_raw(Box::new(Control {
        diagnostics: Some(Default::default()),
        ..Default::default()
    }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn lab_panel(handle: *const Control, command: u16) -> u32 {
    // SAFETY: same borrowed lifetime as lab_cancel. No UI-thread filesystem access.
    let control = unsafe { &*handle };
    control.command.store(command, Ordering::Relaxed);
    control.sample.load(Ordering::Relaxed)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn lab_uart(handle: *const Control, previous: u64, output: *mut u8) -> u64 {
    // SAFETY: UI owns the handle and lends a writable 4096-byte array.
    let control = unsafe { &*handle };
    if let Ok(snapshot) = control.uart.try_lock() {
        if snapshot.0 != previous {
            // SAFETY: poll_uart retains at most 4096 bytes, disjoint from Qt storage.
            unsafe { std::ptr::copy_nonoverlapping(snapshot.1.as_ptr(), output, snapshot.1.len()) };
        }
        return snapshot.0;
    }
    previous
}

#[unsafe(no_mangle)]
unsafe extern "C" fn lab_cancel(handle: *const Control) {
    // SAFETY: borrowed handle from lab_control, retained by the UI.
    unsafe { &*handle }.cancelled.store(true, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn lab_release(handle: *mut Control) {
    // SAFETY: sole owner, worker already joined.
    drop(unsafe { Box::from_raw(handle) });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn lab_run(handle: *const Control, data: *const u8, len: usize) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        if len > 3_200_000 {
            return json!({"error":"request too large"});
        }
        // SAFETY: C++ holds the handle and immutable byte array for this call.
        let (control, bytes) = unsafe { (&*handle, std::slice::from_raw_parts(data, len)) };
        match request(control, bytes) {
            Ok(value) => value,
            Err(e) => {
                let log = control
                    .diagnostics
                    .as_ref()
                    .and_then(|d| d.lock().ok())
                    .map(|d| d.clone());
                json!({"error":e.to_string(),"log":log})
            }
        }
    })
    .unwrap_or_else(|_| json!({"error":"worker panicked"}));
    // JSON escapes all NUL bytes.
    CString::new(result.to_string())
        .expect("serialized JSON")
        .into_raw()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn lab_free(data: *mut c_char) {
    // SAFETY: the UI returns exactly one untouched lab_run allocation.
    drop(unsafe { CString::from_raw(data) });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_targets_are_fixed_and_build_only() {
        for profile in &crate::boards::BOARDS[1..] {
            let board = profile.id;
            let mut data = json!({"board":board,"source":"","tabs":{},"simulate":false});
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_ok());
            data["circuit"] = json!({});
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
            data["circuit"] = Value::Null;
            data["simulate"] = json!(true);
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
        }
        for board in ["nano:cpu=atmega168", "--help", "arduino:avr:uno", ""] {
            let data = json!({"board":board,"source":"","tabs":{},"simulate":false});
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
        }
    }

    #[test]
    #[ignore = "three real Arduino builds in an explicitly provisioned private tool root"]
    fn compile_avr_targets() {
        for (board, macro_name, cpu, analog) in [
            ("nano", "NANO", "328P", 8),
            ("mega2560", "MEGA2560", "2560", 16),
            ("leonardo", "LEONARDO", "32U4", 12),
        ] {
            let source = format!(
                "#if !defined(ARDUINO_AVR_{macro_name}) || !defined(__AVR_ATmega{cpu}__) || NUM_ANALOG_INPUTS != {analog}\n#error Wrong target\n#endif\nvoid setup() {{ pinMode(LED_BUILTIN, OUTPUT); }}\nvoid loop() {{}}\n"
            );
            let data = json!({"board":board,"source":source,"tabs":{},"simulate":false});
            let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
            assert_eq!(result["board"], result["build_args"][7]);
            assert!(result["flash_bytes"].as_u64().unwrap() > 0);
            assert!(result.get("measurement").is_none());
        }
    }

    #[test]
    #[ignore = "15 approved offline Arduino compiler attempts required"]
    fn compile_avr_variants() {
        let mut failures = Vec::new();
        for (board, family, cpu, mhz, analog) in [
            ("nano-old", "NANO", "328P", 16, 8),
            ("nano168", "NANO", "168", 16, 8),
            ("mega1280", "MEGA", "1280", 16, 16),
            ("micro", "MICRO", "32U4", 16, 12),
            ("pro", "PRO", "328P", 16, 8),
            ("pro328-8", "PRO", "328P", 8, 8),
            ("pro168", "PRO", "168", 16, 8),
            ("pro168-8", "PRO", "168", 8, 8),
            ("mini", "MINI", "328P", 16, 8),
            ("mini168", "MINI", "168", 16, 8),
            ("diecimila", "DUEMILANOVE", "328P", 16, 6),
            ("diecimila168", "DUEMILANOVE", "168", 16, 6),
            ("lilypad", "LILYPAD", "328P", 8, 6),
            ("lilypad168", "LILYPAD", "168", 8, 6),
            ("fio", "FIO", "328P", 8, 8),
        ] {
            let source = format!(
                "#include <Arduino.h>\n#if !defined(ARDUINO_AVR_{family}) || !defined(__AVR_ATmega{cpu}__) || F_CPU != {mhz}000000L || NUM_ANALOG_INPUTS != {analog}\n#error Wrong target\n#endif\nvoid setup() {{ pinMode(LED_BUILTIN, OUTPUT); }}\nvoid loop() {{}}\n"
            );
            let data = json!({"board":board,"source":source,"tabs":{},"simulate":false});
            match request(&Control::default(), &serde_json::to_vec(&data).unwrap()) {
                Ok(result) => {
                    assert_eq!(result["board"], result["build_args"][7]);
                    assert!(result["flash_bytes"].as_u64().unwrap() > 0);
                    assert!(result.get("measurement").is_none());
                    eprintln!("{board} {} {}", result["run"], result["flash_bytes"]);
                }
                Err(error) => failures.push(format!("{board}: {error}")),
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    #[ignore = "one explicitly approved offline ESP32 build per selected profile"]
    fn compile_esp32() {
        let board = std::env::var("SIFLUX_TEST_ESP32").unwrap();
        let (family, chip) = match board.as_str() {
            "esp32" | "esp32cam" | "esp32doit-devkit-v1" => ("ESP32_DEV", "ESP32"),
            "esp32s2" => ("ESP32S2_DEV", "ESP32S2"),
            "esp32s3" => ("ESP32S3_DEV", "ESP32S3"),
            "esp32c3" => ("ESP32C3_DEV", "ESP32C3"),
            "esp32c6" => ("ESP32C6_DEV", "ESP32C6"),
            "nodemcu-32s" => ("NODEMCU_32S", "ESP32"),
            "lolin32" => ("LOLIN32", "ESP32"),
            _ => panic!("choose an ESP32 profile ID"),
        };
        let source = format!(
            "#include <Arduino.h>\n#if !defined(ARDUINO_{family}) || !defined(CONFIG_IDF_TARGET_{chip}) || !defined(ARDUINO_ARCH_ESP32)\n#error Wrong target\n#endif\nvoid setup() {{}}\nvoid loop() {{ delay(100); }}\n"
        );
        let data = json!({"board":board,"source":source,"tabs":{},"simulate":false});
        let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
        assert_eq!(result["board"], format!("esp32:esp32:{board}"));
        assert_eq!(result["board"], result["build_args"][7]);
        assert!(result.get("measurement").is_none() && result.get("hex_sha256").is_none());
        eprintln!("{board} {} {}", result["run"], result["flash_bytes"]);
    }

    #[test]
    fn esp32_rejects_recipe_inputs_before_tool_access() {
        for name in [
            "build_opt.h",
            "BUILD_OPT.h",
            "partitions.csv",
            "bootloader.bin",
        ] {
            let input = json!({"board":"esp32s3","source":"","tabs":{name:""},"simulate":false});
            assert!(Sketch::parse(&serde_json::to_vec(&input).unwrap()).is_err());
        }
    }

    #[test]
    fn reject_non_source_inputs_before_tool_access() {
        for (pin, simulate) in [(1, true), (14, true), (0, false)] {
            let data = json!({"source":"","tabs":{},"simulate":simulate,"probe":pin});
            assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
        }
        let unwired = br#"{"source":"","tabs":{},"simulate":true,"probe":2}"#;
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert!(
                request(&Control::default(), unwired)
                    .unwrap_err()
                    .to_string()
                    .contains("wired")
            );
        }
        for name in [
            "../x.h",
            "bad\\path.cpp",
            "/etc/.h",
            "a.ino",
            "sketch.yaml",
            "x.a.h",
            ".cpp",
        ] {
            let data = json!({"source":"","tabs":{name:""},"simulate":true});
            assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
        }
        assert!(Sketch::parse(br#"{"source":"","tabs":{},"simulate":true,"args":[]}"#).is_err());
        let data = json!({"source":"a".repeat(65537),"tabs":{},"simulate":false});
        assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
    }

    #[test]
    fn desktop_replay_preserves_first_failure() {
        let result = request(&Control::default(), b"1hz").unwrap();
        let pulse = &result["measurement"];
        assert_eq!(pulse["verdict"], "fail");
        assert_eq!(pulse["first_violation_cycle"], 32_183_295);
        assert_eq!(pulse["measured"]["period_cycles"], 16_000_006);
        assert_eq!(pulse["uart"], json!(b"PASS 2 Hz\r\n"));
        assert_eq!(
            request(&Control::default(), b"2hz").unwrap()["measurement"]["verdict"],
            "pass"
        );
    }
}
