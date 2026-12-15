//! Trusted desktop builds only. No new CLI or MCP operations.
//! The UI freezes the full snapshot before asking the operator to trust it.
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
        return live::lock_root()?.desktop(control, &sketch);
    }
    if sketch.simulate
        && let Some(data) = &sketch.circuit
    {
        if data["version"] == 2 {
            sketch.panel = Some(validated_panel(data)?);
            return live::lock_root()?.desktop(control, &sketch);
        }
        let mut graph: crate::circuit::Graph = serde_json::from_value(data.clone())?;
        graph.normalize()?;
        let obs = live::lock_root()?.button(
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
    live::lock_root()?.desktop(control, &sketch)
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
