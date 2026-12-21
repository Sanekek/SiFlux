//! Trusted desktop builds only. No new CLI or MCP operations.
//! The UI freezes the full snapshot before asking the operator to trust it.
pub mod capture;
#[cfg(target_os = "linux")]
pub mod ports;
pub use crate::design::{
    ESP_ADC2_FIRMWARE_RESTRICTED, EspAdc, EspAdcCapability, EspAdcFirmware, EspGpioDirection, analog, analog_only,
    describe, esp_adc, esp_adc_capability, esp_adc_pin, esp_gpio_direction, low_voltage, part_offset, project,
    wiring_board, wiring_kind,
};
pub use crate::live::esp32::qemu::{EspUartMode, board_uart_mode as esp_uart_mode};
#[cfg(target_os = "linux")]
pub use crate::live::history::{HistoryEntry, run_history};
#[cfg(target_os = "linux")]
pub use crate::live::interactive::{Simulator, simulator};
#[cfg(target_os = "linux")]
pub fn supports_upload(board: &str) -> bool {
    crate::live::firmware::upload_spec(board).is_some()
        || crate::boards::BOARDS.iter().any(|b| b.id == board && matches!(b.pins, crate::boards::Pins::Esp32(_)))
}
#[cfg(target_os = "linux")]
pub use crate::live::needs_observer_update;
use crate::{Result, Trace, live, process::Control, score, summary};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::atomic::Ordering};

#[derive(Default, Deserialize, serde::Serialize)]
pub(crate) struct Panel {
    pub inputs: BTreeMap<String, Contact>,
    pub outputs: BTreeMap<String, u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adc: Option<analog::adc::Plan>,
}

#[derive(Deserialize, serde::Serialize)]
pub(crate) struct Contact {
    pub pin: u8,
    pub toggle: bool,
    pub pull: bool,
    #[serde(default)]
    pub active_high: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sketch {
    #[serde(default)]
    pub board: crate::boards::Board,
    pub source: String,
    pub tabs: BTreeMap<String, String>,
    #[serde(default)]
    pub libraries: Vec<crate::library::Source>,
    pub simulate: bool,
    #[serde(default)]
    pub live: bool,
    pub probe: Option<u8>,
    pub circuit: Option<Value>,
    #[serde(skip)]
    pub panel: Option<Panel>,
}

// Probe 0 historically means observe without a pulse.
pub const PULSE_D0: u8 = u8::MAX;
pub(crate) fn probe_pin(n: u8) -> u8 {
    if n == PULSE_D0 { 0 } else { n }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Sample {
    pub ready: bool,
    pub levels: u128,
    pub outputs: u128,
    /// Last row of the most recently queued solver block, not a firmware conversion.
    pub adc_mv: Option<[u16; 16]>,
}

pub use crate::live::{check_pin, supports_run_check};

impl Sketch {
    pub(crate) fn needs_avr(&self, p: &Panel) -> bool {
        self.board != crate::boards::UNO
            || self.probe.is_some()
            || p.inputs.values().any(|c| c.active_high)
            || p.inputs.values().map(|c| c.pin).chain(p.outputs.values().copied()).any(|n| !(2..=13).contains(&n))
    }
    pub(crate) fn parse(input: &[u8]) -> Result<Self> {
        let sketch: Sketch = serde_json::from_slice(input)?;
        let count = crate::design::gpio_count(sketch.board.id);
        let esp = crate::design::esp_gpio(sketch.board.id);
        if let Some(graph) = &sketch.circuit {
            let profile = if graph["version"] == 1 {
                Some("uno")
            } else {
                graph["parts"]["uno"].as_str().and_then(wiring_board)
            };
            if profile != Some(sketch.board.id) {
                return Err("Wiring must match the selected board.".into());
            }
        }
        if sketch.simulate && !supports_run_check(sketch.board.id) {
            return Err("Run & Check is unavailable for this board. Use Build.".into());
        }
        if sketch.live && (!sketch.simulate || sketch.probe.is_some()) {
            return Err("live simulation requires simulation without pin sampling".into());
        }
        if sketch.live && sketch.circuit.is_none() && wiring_kind(sketch.board.id).is_none() {
            return Err("Live simulation is unavailable for this board.".into());
        }
        if let Some(pin) = sketch.probe
            && (!sketch.simulate
                || pin != 0
                    && !match esp {
                        Some((valid, _)) => probe_pin(pin) < 64 && valid & (1 << probe_pin(pin)) != 0,
                        None => probe_pin(pin) < count.unwrap_or_default(),
                    }
                || sketch.circuit.as_ref().is_some_and(|c| c["version"] != 2))
        {
            return Err("pin sampling requires a plain sketch or custom simulation".into());
        }
        for name in sketch.tabs.keys() {
            // The ESP32 platform consumes this file as a compiler response file.
            if matches!(sketch.board.pins, crate::boards::Pins::Esp32(_))
                && name.eq_ignore_ascii_case("build_opt.h")
            {
                return Err("ESP32 reserves build_opt.h for compiler flags. Rename this header.".into());
            }
            let Some((base, "h" | "cpp")) = name.split_once('.') else {
                return Err("only .h and .cpp tabs are supported".into());
            };
            if !valid_base(base) {
                return Err("invalid tab name".into());
            }
        }
        for file in sketch.tabs.values().chain([&sketch.source]) {
            if file.contains('\0') {
                return Err("use UTF-8 files without NUL".into());
            }
        }
        crate::library::check_all(&sketch.libraries)?;
        Ok(sketch)
    }
}

pub fn valid_base(base: &str) -> bool {
    base.len() <= 63
        && base.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && base.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn measurement(trace: &Trace, uart: &[u8], backend: &str) -> Value {
    let report = score(trace);
    let mut data = summary(&report);
    data["backend"] = json!(backend);
    display_measurement(trace, uart, data)
}

pub(crate) fn display_measurement(trace: &Trace, uart: &[u8], mut data: Value) -> Value {
    data["uart"] = json!(uart);
    data["truncated"] = json!(trace.truncated);
    data["end_exclusive"] = json!(trace.end_exclusive);
    // The display never receives an unbounded event vector. Score every edge
    // first, then send a contiguous window around the first offending period.
    let index =
        data["first_violation_cycle"].as_u64().map(|t| trace.events.partition_point(|e| e.cycle < t)).unwrap_or(0);
    let start = index.saturating_sub(128);
    let end = trace.events.len().min(start + 256);
    data["events"] = json!(&trace.events[start..end]);
    data["omitted"] = json!(trace.events.len() - (end - start));
    data
}

fn validated_panel(data: &Value) -> Result<Panel> {
    let mut checked = crate::design::describe(&serde_json::to_vec(data)?)?;
    if checked["ready"] != true {
        return Err(checked["issue"].to_string().into());
    }
    Ok(serde_json::from_value(checked["interactive"].take())?)
}

#[cfg(test)]
fn request(control: &Control, input: &[u8]) -> Result<Value> {
    request_with_tools(control, input, None, None)
}

fn request_with_tools(
    control: &Control,
    input: &[u8],
    tools: Option<&std::path::Path>,
    name: Option<&str>,
) -> Result<Value> {
    let lock = || match tools {
        Some(path) => live::desktop_tools(path)
            .map(|mut t| {
                t.history_name = name.filter(|n| valid_base(n)).map(str::to_owned);
                t
            })
            .map_err(|e| format!("Check Tools → Simulator setup. {e}")),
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
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("desktop builds await host qualification, use replay".into());
    }
    let (sketch, kit) = prepared(input)?;
    if let Some(graph) = kit {
        let obs = lock()?.button(
            control,
            &live::new_id("button")?,
            &graph,
            sketch.source.as_bytes(),
            &sketch.tabs,
            &sketch.libraries,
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

/// Replay the bundled trace without a worker or any access to tools.
pub fn replay(slow: bool) -> Result<Value> {
    let (trace, uart): (&[u8], &[u8]) = if slow {
        (
            include_bytes!("../evidence/m1a/simavr/1hz/trace.json"),
            include_bytes!("../evidence/m1a/simavr/1hz/uart.bin"),
        )
    } else {
        (include_bytes!("../evidence/m1a/simavr/2hz/trace.json"), &[])
    };
    Ok(measurement(&serde_json::from_slice(trace)?, uart, "Replay · simavr 1.7"))
}

/// Fixed profiles shared by the desktop frontends.
pub fn boards() -> Value {
    json!(crate::boards::BOARDS)
}

/// Board picker metadata. The short ID remains the only build request input.
#[derive(Clone, Copy)]
pub struct BoardProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub processor: &'static str,
    pub family: &'static str,
}

pub fn board_profiles() -> impl Iterator<Item = BoardProfile> {
    crate::boards::BOARDS.iter().map(|b| BoardProfile {
        id: b.id,
        name: b.name,
        processor: b.processor,
        family: match b.pins {
            crate::boards::Pins::Esp32(_) => "ESP32",
            _ => "Arduino AVR",
        },
    })
}

pub fn board_labels() -> Vec<(String, String)> {
    board_profiles().map(|b| (b.id.into(), format!("{} {}", b.name, b.processor).trim_end().into())).collect()
}

/// True for an ESP input-only pin (valid GPIO with no output driver).
pub fn input_only_gpio(board: &str, pin: u8) -> bool {
    esp_gpio_direction(board, pin) == Some(EspGpioDirection::InputOnly)
}

/// Check a frozen snapshot without loading tools or touching the filesystem.
pub fn validate(input: &[u8]) -> Result<()> {
    simulator_requirement(input).map(|_| ())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    Esp,
    Avr,
    None,
    Digital,
    Analog,
}

/// Bound on a frozen build snapshot. Project libraries make real snapshots
/// tens of megabytes; past this size the project is almost certainly wrong.
pub const MAX_SNAPSHOT: usize = 512 << 20;
/// Longest part ID the circuit validator accepts.
pub const MAX_PART_ID: usize = crate::design::MAX_ID;
/// Bound on circuit JSON read from disk.
pub const MAX_CIRCUIT: usize = crate::design::MAX_CIRCUIT;

/// Validate once and report which interactive protocol the snapshot needs.
pub fn simulator_requirement(input: &[u8]) -> Result<Requirement> {
    if input.len() > MAX_SNAPSHOT {
        return Err(format!(
            "This build is over {} MiB. Remove large files from the sketch or its libraries.",
            MAX_SNAPSHOT >> 20
        )
        .into());
    }
    let sketch = prepared(input)?.0;
    Ok(match sketch.panel {
        Some(_) if matches!(sketch.board.pins, crate::boards::Pins::Esp32(_)) => Requirement::Esp,
        Some(ref p) if sketch.needs_avr(p) => Requirement::Avr,
        None => Requirement::None,
        Some(panel) if panel.adc.is_some() => Requirement::Analog,
        Some(_) => Requirement::Digital,
    })
}

fn prepared(input: &[u8]) -> Result<(Sketch, Option<crate::circuit::Graph>)> {
    let mut sketch = Sketch::parse(input)?;
    if sketch.simulate {
        match &sketch.circuit {
            Some(data) if data["version"] == 2 => sketch.panel = Some(validated_panel(data)?),
            Some(data) => {
                let mut graph = crate::circuit::Graph::deserialize(data)?;
                graph.normalize()?;
                return Ok((sketch, Some(graph)));
            }
            None if sketch.probe.is_some() || sketch.live => sketch.panel = Some(Panel::default()),
            None => (),
        }
    }
    if let Some(pin @ 1..) = sketch.probe
        && !sketch.panel.as_ref().is_some_and(|p| p.inputs.values().any(|c| c.pin == probe_pin(pin)))
    {
        return Err("choose a wired digital contact for the pin test".into());
    }
    Ok((sketch, None))
}

pub const UART_MESSAGE_LIMIT: usize = u8::MAX as usize;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UartStatus {
    Unavailable,
    Ready,
    Sending,
}

#[derive(Default)]
pub(crate) enum UartInput {
    #[default]
    Closed,
    Ready,
    Queued(Vec<u8>),
    Pending,
}

/// One worker per operator-approved snapshot. Only the worker calls run.
/// The event loop can cancel and exchange panel state without FFI or blocking.
pub struct Operation(Control, Option<String>);

impl Default for Operation {
    fn default() -> Self {
        Self(Control { diagnostics: Some(Default::default()), ..Default::default() }, None)
    }
}

impl Operation {
    pub fn for_project(name: &str) -> Self {
        Self(Self::default().0, Some(name.to_owned()))
    }

    pub fn run(&self, snapshot: &[u8]) -> Value {
        self.run_with_tools(snapshot, None)
    }

    /// Only the desktop operator configuration may select a tool directory.
    pub fn run_with_tools(&self, snapshot: &[u8], tools: Option<&std::path::Path>) -> Value {
        #[cfg(target_os = "linux")]
        let _ = self.take_firmware();
        if snapshot.len() > MAX_SNAPSHOT || snapshot.first() != Some(&b'{') {
            return json!({"error":"Expected a bounded sketch snapshot"});
        }
        let result = request_with_tools(&self.0, snapshot, tools, self.1.as_deref());
        if let Ok(mut input) = self.0.uart_input.lock() {
            *input = UartInput::Closed;
        }
        match result {
            Ok(value) => value,
            Err(e) => {
                let log = self.0.diagnostics.as_ref().and_then(|d| d.lock().ok()).map(|d| d.clone());
                json!({"error":e.to_string(),"log":log})
            }
        }
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn build_progress(&self) -> (u8, String) {
        self.0.build_progress.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn panel(&self, command: u128) -> Sample {
        let Ok(mut panel) = self.0.panel.lock() else { return Sample::default() };
        panel.0 = command;
        panel.1
    }

    pub fn adc_controls(&self, values: &BTreeMap<String, u16>) {
        if values.keys().all(|id| id.len() <= crate::design::MAX_ID)
            && let Ok(mut controls) = self.0.adc.try_lock()
        {
            controls.clone_from(values);
        }
    }

    fn running(&self) -> bool {
        !self.0.cancelled.load(Ordering::Relaxed) && self.0.panel.lock().is_ok_and(|panel| panel.0 & 3 == 0)
    }

    pub fn uart_status(&self) -> UartStatus {
        if !self.running() {
            return UartStatus::Unavailable;
        }
        match self.0.uart_input.try_lock().as_deref() {
            Ok(UartInput::Closed) => UartStatus::Unavailable,
            Ok(UartInput::Ready) => UartStatus::Ready,
            _ => UartStatus::Sending,
        }
    }

    /// Queue one message for this virtual target only. Acceptance does not
    /// guarantee the sketch will read it before the simulation ends.
    pub fn send_uart(&self, bytes: &[u8]) -> bool {
        if !(1..=UART_MESSAGE_LIMIT).contains(&bytes.len()) || !self.running() {
            return false;
        }
        if let Ok(mut slot) = self.0.uart_input.try_lock()
            && matches!(*slot, UartInput::Ready)
        {
            *slot = UartInput::Queued(bytes.to_vec());
            return true;
        }
        false
    }

    pub fn uart(&self, previous: u64) -> Option<(u64, Vec<u8>)> {
        let data = self.0.uart.try_lock().ok()?;
        (data.0 != previous).then(|| data.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_messages_require_a_ready_running_receiver() {
        let op = Operation::default();
        assert_eq!(op.uart_status(), UartStatus::Unavailable);
        assert!(!op.send_uart(b"offline"));
        *op.0.uart_input.lock().unwrap() = UartInput::Ready;
        op.panel(2);
        assert!(!op.send_uart(b"paused"));
        op.panel(0);
        assert!(!op.send_uart(b""));
        assert!(!op.send_uart(&[1; 256]));
        assert_eq!(op.uart_status(), UartStatus::Ready);
        assert!(op.send_uart(&[2; 255]));
        assert_eq!(op.uart_status(), UartStatus::Sending);
        assert!(!op.send_uart(b"second"));
        *op.0.uart_input.lock().unwrap() = UartInput::Ready;
        op.cancel();
        assert!(!op.send_uart(b"cancelled"));
    }

    #[test]
    #[ignore = "requires an approved offline Uno build with the ADC-capable worker"]
    fn live_adc_fixture() {
        use std::time::{Duration, Instant};
        let graph: Value = serde_json::from_slice(include_bytes!("../fixtures/analog.json")).unwrap();
        let args =
            json!({"source":include_str!("../fixtures/analog.ino"),"tabs":{},"simulate":true,"circuit":graph});
        let operation = Operation::default();
        std::thread::scope(|scope| {
            let task = scope.spawn(|| operation.run(args.to_string().as_bytes()));
            let deadline = Instant::now() + Duration::from_secs(60);
            let mut previous = 0;
            let mut passed = 0;
            for (wiper, expected, high) in [(500, "511", false), (1000, "1023", true), (0, "0", false)] {
                operation.adc_controls(&BTreeMap::from([("RV1".into(), wiper)]));
                while Instant::now() < deadline && !task.is_finished() {
                    let state = operation.panel(0);
                    if let Some((count, tail)) = operation.uart(previous) {
                        previous = count;
                        if String::from_utf8_lossy(&tail).lines().rev().take(2).any(|v| v == expected)
                            && state.outputs & (1 << 7) != 0
                            && (state.levels & (1 << 7) != 0) == high
                        {
                            eprintln!("wiper {wiper} ADC {expected} GPIO D7 high {high}");
                            passed += 1;
                            break;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            operation.panel(1);
            let result = task.join().unwrap();
            assert!(result["error"].is_null(), "{result}");
            assert_eq!(
                passed,
                3,
                "{:?}",
                operation.uart(0).map(|(_, s)| String::from_utf8_lossy(&s)
                    .chars()
                    .rev()
                    .take(80)
                    .collect::<String>())
            );
        });
    }

    #[test]
    #[ignore = "requires approved offline Uno fixtures and ADC worker"]
    fn live_adc_fixture_rejects_conflicts() {
        let graph: Value = serde_json::from_slice(include_bytes!("../fixtures/analog.json")).unwrap();
        for (code, expected) in [
            ("pinMode(A0,OUTPUT);", "high-impedance"),
            ("pinMode(A0,INPUT_PULLUP);", "high-impedance"),
            ("analogRead(A5);", "connected ADC"),
            ("analogReference(INTERNAL); analogRead(A0);", "DEFAULT"),
        ] {
            let source = format!("void setup() {{ {code} }} void loop() {{}}");
            let args = json!({"source":source,"tabs":{},"simulate":true,"circuit":graph});
            let op = Operation::default();
            let result = std::thread::scope(|scope| {
                let task = scope.spawn(|| op.run(args.to_string().as_bytes()));
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
                while !task.is_finished() && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                if !task.is_finished() {
                    op.cancel();
                }
                task.join().unwrap()
            });
            assert!(
                result["error"].is_string() && result["log"].as_str().unwrap_or_default().contains(expected),
                "{result}"
            );
        }
    }

    #[test]
    #[ignore = "requires approved offline Uno ADC and digital regression fixtures"]
    fn live_adc_fixture_channels_and_gpio() {
        let mut graph = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[]});
        for i in 0..6 {
            let id = format!("b{i}");
            graph["parts"][&id] = json!("Battery");
            graph["properties"][&id] = json!({"millivolts":500+i*800});
            graph["layout"][&id] = json!([0, 0]);
            graph["wires"]
                .as_array_mut()
                .unwrap()
                .extend([json!([format!("{id}.+"), format!("uno.A{i}")]), json!([format!("{id}.-"), "uno.GND"])]);
        }
        let source =
            "void setup(){Serial.begin(9600);for(int i=0;i<6;i++)Serial.println(analogRead(A0+i));} void loop(){}";
        let args = json!({"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph});
        let result = Operation::default().run(args.to_string().as_bytes());
        let expected: String = (0..6).map(|i| format!("{}\r\n", (500 + i * 800) * 1023 / 5000)).collect();
        assert_eq!(result["probe"]["uart"], json!(expected.as_bytes()), "{result}");
        let digital: Value = serde_json::from_slice(include_bytes!("../fixtures/multi.json")).unwrap();
        let args = json!({"source":include_str!("../fixtures/multi.ino"),"tabs":{},"simulate":true,"probe":3,"circuit":digital});
        let result = Operation::default().run(args.to_string().as_bytes());
        assert_eq!(result["probe"]["uart"], json!(b"RGB 000\r\nRGB 010\r\nRGB 000\r\n"), "{result}");
    }

    #[test]
    fn desktop_targets_enforce_simulation_capabilities() {
        for profile in &crate::boards::BOARDS[1..] {
            let board = profile.id;
            let mut data = json!({"board":board,"source":"","tabs":{},"simulate":false});
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_ok());
            data["circuit"] = json!({});
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
            data["circuit"] = Value::Null;
            data["simulate"] = json!(true);
            assert!(validate(&serde_json::to_vec(&data).unwrap()).is_ok(), "{board}");
            data["probe"] = json!(0);
            assert_eq!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_ok(), wiring_kind(board).is_some());
        }
        for board in ["nano:cpu=atmega168", "--help", "arduino:avr:uno", ""] {
            let data = json!({"board":board,"source":"","tabs":{},"simulate":false});
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err());
        }
    }

    #[test]
    #[ignore = "five real Arduino builds and simavr runs in an explicitly provisioned private tool root"]
    fn check_atmega328p_sketches() {
        check_profiles("328P", &["nano", "nano-old", "pro", "mini", "diecimila"], 16_000_000);
    }

    #[test]
    #[ignore = "three approved Arduino builds and simavr runs with the clock-aware observer"]
    fn check_atmega328p_8mhz() {
        check_profiles("328P", &["pro328-8", "lilypad", "fio"], 8_000_000);
    }

    #[test]
    #[ignore = "six approved ATmega168 builds and simavr runs"]
    fn check_atmega168() {
        check_profiles("168", &["nano168", "pro168", "mini168", "diecimila168"], 16_000_000);
        check_profiles("168", &["pro168-8", "lilypad168"], 8_000_000);
    }

    #[test]
    #[ignore = "two approved Mega builds and simavr runs"]
    fn check_mega_sketches() {
        check_profiles("2560", &["mega2560"], 16_000_000);
        check_profiles("1280", &["mega1280"], 16_000_000);
    }

    #[test]
    #[ignore = "two approved ATmega32U4 builds and simavr runs"]
    fn check_atmega32u4() {
        check_profiles("32U4", &["leonardo", "micro"], 16_000_000);
    }

    fn check_profiles(cpu: &str, ids: &[&str], hz: u64) {
        let (pin, uart) = match cpu {
            "1280" | "2560" => ("B7", 0),
            "32U4" => ("C7", 1),
            _ => ("B5", 0),
        };
        let mut fixture = include_str!("../fixtures/2hz.ino").replace("B5", pin);
        if cpu == "32U4" {
            fixture = fixture
                .replace("DDRB", "DDRC")
                .replace("PORTB", "PORTC")
                .replace("int main() {", "int main() {\n  Serial1.begin(9600);\n  Serial1.write('U');");
        }
        let source = format!(
            "#include <Arduino.h>\n#if !defined(__AVR_ATmega{cpu}__) || F_CPU != {hz}L || LED_BUILTIN != 13\n#error Wrong target\n#endif\n{}",
            fixture
        );
        for id in ids {
            let profile = crate::boards::BOARDS.iter().find(|b| b.id == *id).unwrap();
            let data = json!({"board":profile.id,"source":source,"tabs":{},"simulate":true});
            let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
            assert_eq!(result["board"], profile.fqbn);
            assert_eq!(result["measurement"]["verdict"], "pass", "{result}");
            let path = std::path::PathBuf::from(std::env::var_os("M1A_HOME").unwrap())
                .join("runs")
                .join(result["run"].as_str().unwrap())
                .join("manifest.json");
            let manifest: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            let mcu = format!("atmega{}", cpu.to_ascii_lowercase());
            assert_eq!(manifest["observation"]["direction"], format!("DDR{pin}"));
            assert_eq!(manifest["observation"]["level"], format!("PIN{pin} at instruction boundaries"));
            assert_eq!(result["measurement"]["pin"], format!("D13/P{pin}"));
            assert_eq!(manifest["observation"]["uart"], format!("UART{uart} output IRQ at UDR write"));
            if cpu == "32U4" {
                assert_eq!(result["measurement"]["uart_port"], "Serial1");
                assert_eq!(result["measurement"]["uart"], json!(b"U"));
            }
            assert_eq!(manifest["mcu"], mcu);
            assert_eq!(manifest["flags"]["mcu"], mcu);
            assert_eq!(result["measurement"]["backend"], format!("simavr 1.7 ({mcu})"));
            assert_eq!(result["measurement"]["clock_hz"], hz);
            assert_eq!(result["measurement"]["end_exclusive"], 4 * hz);
            assert_eq!(manifest["flags"]["F_CPU"], format!("{hz}L"));
            assert_eq!(manifest["observation"]["score_from_cycle"], hz / 2);
            assert_eq!(manifest["summary"]["measured"], result["measurement"]["measured"]);
            assert_eq!(manifest["board"], profile.fqbn);
            assert_eq!(manifest["build_args"], result["build_args"]);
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
    #[ignore = "three approved offline Arduino builds in a provisioned private tool root"]
    fn compile_with_project_library() {
        let source = "#include <Blinker.h>\nvoid setup() { blinker_begin(); }\nvoid loop() {}\n";
        let library = |body: &str| {
            json!([{"dir":"Blinker","files":{
                "library.properties":"name=Blinker\nversion=0.1.0\narchitectures=*\n",
                "src/Blinker.h":"#pragma once\nvoid blinker_begin();\n",
                "src/Blinker.cpp":format!("#include <Arduino.h>\n#include \"Blinker.h\"\nvoid blinker_begin() {{ {body} }}\n"),
                "examples/Basic/Basic.ino":"#error examples are never compiled\n"
            }}])
        };
        let build = |libraries: Value| {
            let data = json!({"board":"uno","source":source,"tabs":{},"libraries":libraries,"simulate":false});
            request(&Control::default(), &serde_json::to_vec(&data).unwrap())
        };
        let plain = build(library("pinMode(LED_BUILTIN, OUTPUT);")).unwrap();
        assert!(plain["flash_bytes"].as_u64().unwrap() > 0);
        assert!(plain["source_sha256"]["libraries/Blinker"].is_string());
        let edited = build(library("pinMode(LED_BUILTIN, OUTPUT); digitalWrite(LED_BUILTIN, HIGH);")).unwrap();
        assert_ne!(plain["flash_sha256"], edited["flash_sha256"], "library edits reach the firmware");
        assert_ne!(plain["source_sha256"]["libraries/Blinker"], edited["source_sha256"]["libraries/Blinker"]);
        assert!(build(json!([])).is_err(), "without the project library the header is not found");
    }

    #[test]
    fn library_snapshots_are_validated_before_tool_access() {
        for libraries in [
            json!([{"dir":"../x","files":{"x.h":""}}]),
            json!([{"dir":"L","files":{"src/a:b.h":""}}]),
            json!([{"dir":"L","files":{"library.properties":"precompiled=true\n","src/a.h":""}}]),
            json!([{"dir":"L","files":{"src/a.png":""}}]),
            json!([{"dir":"L","files":{"x.h":""},"extra":1}]),
        ] {
            let data = json!({"board":"uno","source":"","tabs":{},"libraries":libraries,"simulate":false});
            assert!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).is_err(), "{libraries}");
        }
        let ok = json!([{"dir":"L","files":{"src/a.h":"#pragma once\n"}}]);
        let data = json!({"board":"uno","source":"","tabs":{},"libraries":ok,"simulate":false});
        assert_eq!(Sketch::parse(&serde_json::to_vec(&data).unwrap()).unwrap().libraries.len(), 1);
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
        for name in ["build_opt.h", "BUILD_OPT.h", "partitions.csv", "bootloader.bin"] {
            let input = json!({"board":"esp32s3","source":"","tabs":{name:""},"simulate":false});
            assert!(Sketch::parse(&serde_json::to_vec(&input).unwrap()).is_err());
        }
    }

    #[test]
    fn reject_non_source_inputs_before_tool_access() {
        for (pin, simulate) in [(20, true), (70, true), (0, false)] {
            let data = json!({"source":"","tabs":{},"simulate":simulate,"probe":pin});
            assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
        }
        let unwired = br#"{"source":"","tabs":{},"simulate":true,"probe":2}"#;
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert!(request(&Control::default(), unwired).unwrap_err().to_string().contains("wired"));
        }
        for name in ["../x.h", "bad\\path.cpp", "/etc/.h", "a.ino", "sketch.yaml", "x.a.h", ".cpp"] {
            let data = json!({"source":"","tabs":{name:""},"simulate":true});
            assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
        }
        assert!(Sketch::parse(br#"{"source":"","tabs":{},"simulate":true,"args":[]}"#).is_err());
        let data = json!({"source":"a".repeat(300_000),"tabs":{},"simulate":false});
        assert!(Sketch::parse(data.to_string().as_bytes()).is_ok(), "large sketches are accepted");
        let tabs: BTreeMap<_, _> = (0..20).map(|n| (format!("tab{n}.h"), String::new())).collect();
        let data = json!({"source":"","tabs":tabs,"simulate":false});
        assert!(Sketch::parse(data.to_string().as_bytes()).is_ok(), "any number of tabs");
        let data = json!({"source":"a\0","tabs":{},"simulate":false});
        assert!(Sketch::parse(data.to_string().as_bytes()).is_err());
    }

    #[test]
    fn desktop_replay_preserves_first_failure() {
        let pulse = replay(true).unwrap();
        assert_eq!(pulse["verdict"], "fail");
        assert_eq!(pulse["first_violation_cycle"], 32_183_295);
        assert_eq!(pulse["measured"]["period_cycles"], 16_000_006);
        assert_eq!(pulse["uart"], json!(b"PASS 2 Hz\r\n"));
        assert_eq!(replay(false).unwrap()["verdict"], "pass");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod input_mode_tests {
    use super::*;

    #[test]
    fn analog_aliases_cannot_be_wired_twice() {
        for (id, a, d) in [("mega1280", 15, 69), ("micro", 11, 12), ("leonardo", 6, 4), ("nano", 5, 19)] {
            let g = json!({"version":2,"parts":{"uno":wiring_kind(id)},"layout":{"uno":[0,0]},
                "wires":[[format!("uno.A{a}"),"uno.GND"],[format!("uno.D{d}"),"uno.5V"]]});
            let error = describe(g.to_string().as_bytes()).unwrap_err().to_string();
            assert!(error.contains(&format!("A{a} and D{d} share one pin")), "{error}");
        }
        let g =
            json!({"version":2,"parts":{"uno":"AVR nano"},"layout":{"uno":[0,0]},"wires":[["uno.A6","uno.GND"]]});
        let drives = BTreeMap::from([("uno.A6".into(), analog::Setting::Drive(analog::Drive::High))]);
        assert!(analog::analyze(g.to_string().as_bytes(), &drives, analog::Analysis::Dc).is_err());
    }

    fn esp_divider(board: &str) -> (Value, u8, u8) {
        let pin = |unit, channel| crate::design::esp_adc_pin(board, crate::design::EspAdc { unit, channel });
        let a = pin(1, 0).unwrap();
        let b = if matches!(board, "esp32c3" | "esp32c6") { pin(1, 3) } else { pin(2, 0) }.unwrap();
        (
            json!({"version":2,"parts":{"uno":wiring_kind(board).unwrap(),"w":"Potentiometer","b":"Battery"},
            "layout":{"uno":[0,0],"w":[200,0],"b":[200,100]},"properties":{"b":{"millivolts":825}},
            "esp_adc":[a,b],"wires":[["uno.3V3","w.2"],["w.1","uno.GND"],["w.W",format!("uno.GPIO{a}")],
            ["b.+",format!("uno.GPIO{b}")],["b.-","uno.GND"]]}),
            a,
            b,
        )
    }

    #[test]
    #[ignore = "requires approved offline ESP builds and ADC panel"]
    fn firmware_esp_adc() -> Result<()> {
        let selected = std::env::var("SIFLUX_TEST_BOARD").ok();
        let tools = live::esp_wiring_tools()?;
        let mut tested = 0;
        for board in crate::boards::BOARDS.iter().filter(|b| crate::design::esp_gpio(b.id).is_some()) {
            if selected.as_ref().is_some_and(|id| id != board.id) {
                continue;
            }
            let (graph, a, b) = esp_divider(board.id);
            let source = format!(
                "void setup(){{Serial.begin(115200);int x=analogRead({a});int y=analogRead({b});Serial.printf(\"ADC=%d,%d!\\n\",x,y);}} void loop(){{delay(10);}}"
            );
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
            )?)?;
            let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
            let result = tools.desktop(&control, &sketch);
            eprintln!("{} {}", board.id, control.diagnostics.unwrap().into_inner().unwrap());
            let result = result?;
            let uart: Vec<u8> = serde_json::from_value(result["probe"]["uart"].clone())?;
            let uart = String::from_utf8_lossy(&uart);
            eprintln!("{} {} {uart}", board.id, result["run"]);
            assert!(uart.contains(if board.id == "esp32s2" { "ADC=4096,2048!" } else { "ADC=2048,1024!" }));
            tested += 1;
        }
        assert_eq!(tested, if selected.is_some() { 1 } else { 9 });
        Ok(())
    }

    #[test]
    fn esp_adc_selection_and_bounds() -> Result<()> {
        let mut count = 0;
        for board in crate::boards::BOARDS.iter().filter(|b| crate::design::esp_gpio(b.id).is_some()) {
            let (mut graph, a, b) = esp_divider(board.id);
            let plan = validated_panel(&graph)?.adc.unwrap();
            assert_eq!(plan.gpios, [a.min(b), a.max(b)]);
            let mut feed = analog::adc::Feed::new(&graph, &plan)?;
            for (setting, expected) in [(0, 0), (500, 1650), (1000, 3300)] {
                let block = feed.block(&plan, &BTreeMap::from([("w".into(), setting)]))?;
                for row in block.as_chunks::<32>().0 {
                    let mv = |i: usize| u16::from_le_bytes([row[i * 2], row[i * 2 + 1]]);
                    assert_eq!(mv(usize::from(a > b)), expected);
                    assert_eq!(mv(usize::from(b > a)), 825);
                }
            }
            graph["properties"]["b"]["millivolts"] = json!(3400);
            assert!(
                analog::adc::Feed::new(&graph, &plan)?
                    .block(&plan, &BTreeMap::new())
                    .unwrap_err()
                    .contains("outside")
            );
            graph["wires"].as_array_mut().unwrap().push(json!(["w.W", "uno.GPIO13"]));
            assert!(validated_panel(&graph).is_err());
            count += 1;
        }
        assert_eq!(count, 9);
        let (mut graph, _, _) = esp_divider("esp32c3");
        for bad in [json!([5]), json!([99]), json!([6]), json!([1]), json!([-1])] {
            graph["esp_adc"] = bad;
            assert!(validated_panel(&graph).is_err());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires approved ESP ADC panel and offline firmware fixtures"]
    fn esp_adc_failures() -> Result<()> {
        let tools = live::esp_wiring_tools()?;
        let (graph, _, _) = esp_divider("esp32s3");
        for (body, reason) in [
            ("pinMode(1,OUTPUT);", "ADC input configured as output"),
            ("analogRead(2);", "ADC1 channel 1 is not connected"),
        ] {
            let source = format!("void setup(){{{body}}} void loop(){{delay(1);}}");
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":"esp32s3","source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
            )?)?;
            let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
            let result = tools.desktop(&control, &sketch);
            let log = control.diagnostics.unwrap().into_inner().unwrap();
            eprintln!("{log}");
            assert!(result.is_err() && log.contains(reason), "{result:?}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires approved live ESP ADC fixture"]
    fn esp_adc_live_sweep() -> Result<()> {
        let tools = live::esp_wiring_tools()?;
        let (graph, _, _) = esp_divider("esp32s3");
        let source = r#"void setup(){Serial.begin(115200);pinMode(13,OUTPUT);}
int previousReading = -1;
void loop() {
    int v = analogRead(1);
    if (v != previousReading) {
        Serial.printf("raw=%d!", v);
        previousReading = v;
    }
    digitalWrite(13, v > 3000);
    delay(1);
}"#;
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":"esp32s3","source":source,"tabs":{},"simulate":true,"circuit":graph}),
        )?)?;
        let op = Operation::default();
        std::thread::scope(|scope| -> Result<()> {
            let task = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
            let start = std::time::Instant::now();
            let mut passed = 0;
            for (setting, mv) in [(500, 1650), (1000, 3300), (0, 0)] {
                op.adc_controls(&BTreeMap::from([("w".into(), setting)]));
                while !task.is_finished() && start.elapsed().as_secs() < 45 {
                    let sample = op.panel(0);
                    if sample.ready
                        && sample.adc_mv.is_some_and(|v| v[0] == mv)
                        && sample.outputs & (1 << 13) != 0
                        && (sample.levels & (1 << 13) != 0) == (setting == 1000)
                    {
                        passed += 1;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            op.panel(1);
            let result = task.join().unwrap();
            assert!(result.is_ok(), "{result:?} {:?}", op.0.diagnostics);
            let result = result?;
            let (_, tail) = op.uart(0).ok_or("Missing firmware output")?;
            let uart = String::from_utf8_lossy(&tail);
            eprintln!("{} {uart}", result["run"]);
            assert_eq!(passed, 3);
            assert!(uart.contains("raw=2048!raw=4095!raw=0!"));
            Ok(())
        })
    }

    fn adc_graph(board: &crate::boards::Board) -> (Value, usize, u32) {
        use crate::boards::Pins;
        let count = match board.pins {
            Pins::Standard => 6,
            Pins::Eight => 8,
            Pins::Mega => 16,
            Pins::Leonardo | Pins::Micro => 12,
            Pins::Esp32(_) => unreachable!(),
        };
        let reference = if matches!(board.id, "pro328-8" | "pro168-8" | "fio") { 3300 } else { 5000 };
        let mut graph =
            json!({"version":2,"parts":{"uno":wiring_kind(board.id).unwrap()},"layout":{"uno":[0,0]},"wires":[]});
        for n in 0..count {
            let id = format!("b{n}");
            graph["parts"][&id] = json!("Battery");
            graph["properties"][&id] = json!({"millivolts":200*(n+1)});
            graph["layout"][&id] = json!([0, 0]);
            graph["wires"]
                .as_array_mut()
                .unwrap()
                .extend([json!([format!("{id}.+"), format!("uno.A{n}")]), json!([format!("{id}.-"), "uno.GND"])]);
        }
        (graph, count, reference)
    }

    #[test]
    fn avr_adc_plans() {
        for board in crate::boards::BOARDS.iter().filter(|b| crate::design::gpio_count(b.id).is_some()) {
            let (mut g, count, reference) = adc_graph(board);
            let plan = validated_panel(&g).unwrap().adc.unwrap();
            assert_eq!(plan.reference_mv as u32, reference);
            assert_eq!(plan.mask as u32, (1 << count) - 1);
            let block = analog::adc::Feed::new(&g, &plan).unwrap().block(&plan, &BTreeMap::new()).unwrap();
            for n in 0..count {
                assert_eq!(u16::from_le_bytes([block[2 * n], block[2 * n + 1]]), 200 * (n as u16 + 1));
            }
            g["properties"]["b0"]["millivolts"] = json!(reference + 1);
            assert!(
                analog::adc::Feed::new(&g, &plan)
                    .unwrap()
                    .block(&plan, &BTreeMap::new())
                    .unwrap_err()
                    .contains("A0")
            );
            g["wires"][0][1] = json!(format!("uno.A{count}"));
            assert!(validated_panel(&g).is_err());
        }
    }

    #[test]
    #[ignore = "requires approved AVR CLI builds and simavr analog worker"]
    fn firmware_avr_adc() -> Result<()> {
        let selected = std::env::var("SIFLUX_TEST_BOARD").ok();
        let tools = live::wiring_test_tools()?;
        let mut tested = 0;
        for board in crate::boards::BOARDS.iter().filter(|b| crate::design::gpio_count(b.id).is_some()) {
            if selected.as_ref().is_some_and(|id| id != board.id) {
                continue;
            }
            let (graph, count, reference) = adc_graph(board);
            let serial = if matches!(board.id, "leonardo" | "micro") { "Serial1" } else { "Serial" };
            let source = format!(
                "void setup(){{{serial}.begin(9600);for(int i=0;i<{count};i++){serial}.println(analogRead(A0+i));}} void loop(){{}}"
            );
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
            )?)?;
            let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
            let result = tools.desktop(&control, &sketch);
            eprintln!("{} {}", board.id, control.diagnostics.unwrap().into_inner().unwrap());
            let result = result?;
            let expected: String =
                (1..=count as u32).map(|i| format!("{}\r\n", 200 * i * 1023 / reference)).collect();
            assert_eq!(
                result["probe"]["uart"],
                json!(expected.as_bytes()),
                "{} {:?}",
                board.id,
                result["probe"]["uart"]
            );
            eprintln!("{} verified {count} inputs at {reference} mV {}", board.id, result["run"]);
            tested += 1;
        }
        assert_eq!(tested, if selected.is_some() { 1 } else { 19 });
        Ok(())
    }

    #[test]
    #[ignore = "requires approved AVR ADC examples and failure fixtures"]
    fn firmware_adc_examples() -> Result<()> {
        let tools = live::wiring_test_tools()?;
        for (board, code, reason) in [
            ("mega2560", "pinMode(69, OUTPUT);", "high-impedance"),
            ("micro", "pinMode(12, INPUT_PULLUP);", "high-impedance"),
            ("pro168-8", "analogReference(INTERNAL);analogRead(A0);", "DEFAULT"),
            ("nano", "analogRead(A7);", "connected ADC"),
        ] {
            let pin = match board {
                "mega2560" => 15,
                "micro" => 11,
                _ => 0,
            };
            let graph = json!({"version":2,"parts":{"uno":wiring_kind(board)},"layout":{"uno":[0,0]},"wires":[[format!("uno.A{pin}"),"uno.GND"]]});
            let source = format!("void setup(){{{code}}} void loop(){{}}");
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":board,"source":source,"tabs":{},"simulate":true,"probe":0,"circuit":graph}),
            )?)?;
            let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
            let result = tools.desktop(&control, &sketch);
            let log = control.diagnostics.unwrap().into_inner().unwrap();
            eprintln!("{board} {log}");
            assert!(result.is_err() && log.contains(reason), "{result:?} {log}");
        }
        for (board, id) in [("mega2560", "LDR1"), ("leonardo", "RV1"), ("fio", "RV1")] {
            let (source, bytes) = if id == "LDR1" {
                (include_str!("../fixtures/avr-light.ino"), include_str!("../fixtures/avr-light.json"))
            } else {
                (include_str!("../fixtures/analog.ino"), include_str!("../fixtures/analog.json"))
            };
            let mut graph: Value =
                serde_json::from_str(&bytes.replace("uno.5V", if board == "fio" { "uno.3V3" } else { "uno.5V" }))?;
            graph["parts"]["uno"] = json!(wiring_kind(board));
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":board,"source":source,"tabs":{},"simulate":true,"circuit":graph}),
            )?)?;
            let op = Operation::default();
            std::thread::scope(|scope| -> Result<()> {
                let task = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
                let start = std::time::Instant::now();
                let mut passed = 0;
                for position in [500, 1000, 0] {
                    op.adc_controls(&BTreeMap::from([(id.into(), position)]));
                    while !task.is_finished() && start.elapsed().as_secs() < 30 {
                        let sample = op.panel(0);
                        let expected = match (id, position) {
                            (_, 500) => 511,
                            ("LDR1", 1000) => 1012,
                            ("LDR1", 0) => 10,
                            (_, 1000) => 1023,
                            _ => 0,
                        };
                        if let Some((_, tail)) = op.uart(0)
                            && String::from_utf8_lossy(&tail).lines().last() == Some(expected.to_string().as_str())
                            && let Some(mv) = sample.adc_mv
                            && u32::from(mv[if id == "LDR1" { 15 } else { 0 }]) * 1023
                                / if board == "fio" { 3300 } else { 5000 }
                                == expected
                            && (id == "LDR1"
                                || (sample.outputs & 128 != 0 && (sample.levels & 128 != 0) == (position == 1000)))
                        {
                            eprintln!("{board} {position} {expected}");
                            passed += 1;
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                op.panel(1);
                let result = task.join().unwrap()?;
                assert_eq!(passed, 3, "{board} {}", result["run"]);
                Ok(())
            })?;
        }
        Ok(())
    }

    fn mixed(board: &str, external: bool) -> Value {
        let esp = crate::design::esp_gpio(board).is_some();
        let prefix = if esp { "GPIO" } else { "D" };
        let rail = if esp || matches!(board, "pro328-8" | "pro168-8" | "fio") { "uno.3V3" } else { "uno.5V" };
        let mut graph = json!({"version":2,"parts":{"uno":wiring_kind(board),"up":"Switch","down":"Pushbutton","buzz":"Buzzer"},
            "layout":{"uno":[0,0],"up":[300,0],"down":[300,100],"buzz":[300,200]},
            "wires":[["up.A",format!("uno.{prefix}4")],["up.B","uno.GND"],
                     ["down.A",rail],["down.B",format!("uno.{prefix}5")],
                     ["buzz.+",format!("uno.{prefix}13")],["buzz.-","uno.GND"]]});
        if external {
            graph["parts"]["r"] = json!("Resistor");
            graph["layout"]["r"] = json!([300, 300]);
            graph["properties"]["r"] = json!({"ohms":10000});
            graph["wires"].as_array_mut().unwrap().extend([json!(["r.2", "down.B"]), json!(["r.1", "uno.GND"])]);
        }
        graph
    }

    #[test]
    fn contact_polarity_and_required_resistors() {
        for board in crate::boards::BOARDS {
            let esp = crate::design::esp_gpio(board.id).is_some();
            let mut graph = mixed(board.id, true);
            let plan = validated_panel(&graph).unwrap();
            assert!(plan.inputs["down"].active_high && plan.inputs["down"].pull);
            assert!(!plan.inputs["up"].active_high && !plan.inputs["up"].pull);
            graph["wires"][7][1] = graph["wires"][2][1].clone();
            assert!(validated_panel(&graph).is_err());
            let mut graph = mixed(board.id, false);
            assert_eq!(validated_panel(&graph).is_ok(), esp);
            if matches!(board.pins, crate::boards::Pins::Esp32(0)) {
                graph["wires"][3][1] = json!("uno.GPIO34");
                assert!(validated_panel(&graph).err().unwrap().to_string().contains("external pull"));
            }
        }
    }

    #[test]
    #[ignore = "requires approved offline Arduino CLI and updated local GPIO workers"]
    fn firmware_input_modes() -> Result<()> {
        let selected = std::env::var("SIFLUX_TEST_BOARD").ok();
        let mut tested = 0;
        for board in crate::boards::BOARDS {
            if selected.as_ref().is_some_and(|id| id != board.id) {
                continue;
            }
            let esp = crate::design::esp_gpio(board.id).is_some();
            let tools = if esp { live::esp_wiring_tools()? } else { live::wiring_test_tools()? };
            let prefix = if esp { "GPIO" } else { "D" };
            let mode = if esp { "INPUT_PULLDOWN" } else { "INPUT" };
            let mut cases = vec![("INPUT_PULLUP", mode, None)];
            if matches!(board.id, "uno" | "esp32") {
                cases.extend([
                    ("INPUT", mode, Some("Floating input")),
                    (
                        "INPUT_PULLUP",
                        "INPUT_PULLUP",
                        Some(if esp { "Incompatible pull direction" } else { "Opposing pulls" }),
                    ),
                ]);
            }
            for (up, down, expected) in cases {
                let source = format!(
                    "void setup() {{pinMode(4,{up});pinMode(5,{down});pinMode(13,OUTPUT);}}\nvoid loop() {{digitalWrite(13,digitalRead(4) && digitalRead(5));delay(1);}}"
                );
                let (sketch, _) = prepared(&serde_json::to_vec(
                    &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":5,"circuit":mixed(board.id,!esp)}),
                )?)?;
                let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
                let result = tools.desktop(&control, &sketch);
                let log = control.diagnostics.unwrap().into_inner().unwrap();
                eprintln!("{} {up} {down} {log}", board.id);
                if let Some(reason) = expected {
                    assert!(result.is_err() && log.contains(reason), "{result:?}");
                    continue;
                }
                let value = result?;
                let pins = &value["probe"]["pins"];
                eprintln!(
                    "{} {} {} {}",
                    value["run"],
                    pins[format!("{prefix}4")],
                    pins[format!("{prefix}5")],
                    pins[format!("{prefix}13")]
                );
                for pin in [4, 5, 13] {
                    let states = pins[format!("{prefix}{pin}")]["samples"].as_array().unwrap();
                    let levels =
                        states.iter().filter(|s| s[1] == (pin == 13)).map(|s| s[2] == true).collect::<Vec<_>>();
                    if pin == 4 {
                        assert_eq!(levels.last(), Some(&true));
                    } else {
                        assert!(levels.ends_with(&[false, true, false]), "{states:?}");
                    }
                }
            }
            tested += 1;
        }
        assert!(tested > 0);
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod esp_wiring_tests {
    use super::*;
    use std::time::{Duration, Instant};
    fn esp_circuit(board: &str, input: u8, output: u8) -> Value {
        json!({"version":2,"parts":{"uno":wiring_kind(board),"sw":"Pushbutton","led":"LED","r":"Resistor","pull":"Resistor"},
        "layout":{"uno":[0,0],"sw":[300,0],"led":[300,100],"r":[300,200],"pull":[300,300]},
        "properties":{"pull":{"ohms":10000}},
        "wires":[["sw.A",format!("uno.GPIO{input}")],["sw.B","uno.GND"],["pull.1","sw.A"],["pull.2","uno.3V3"],
                 ["r.1",format!("uno.GPIO{output}")],["r.2","led.A"],["led.K","uno.GND"]]})
    }

    #[test]
    fn esp_snapshots_validate_banks_rails_contacts_and_board_identity() {
        for board in crate::boards::BOARDS {
            let Some((valid, outputs)) = crate::design::esp_gpio(board.id) else { continue };
            let input = 63 - valid.leading_zeros() as u8;
            let graph = esp_circuit(board.id, input, 0);
            let mut request =
                json!({"board":board.id,"source":"","tabs":{},"simulate":true,"probe":input,"circuit":graph});
            let check = |v: &Value| simulator_requirement(v.to_string().as_bytes());
            assert_eq!(check(&request).unwrap(), Requirement::Esp);
            request["probe"] = json!(PULSE_D0);
            assert!(check(&request).is_err());
            request["probe"] = json!(0);
            request["circuit"] = esp_circuit(board.id, 0, input);
            assert_eq!(check(&request).is_ok(), outputs & (1 << input) != 0);
            request["circuit"] = esp_circuit(board.id, 0, 4);
            request["probe"] = json!(PULSE_D0);
            assert_eq!(check(&request).unwrap(), Requirement::Esp);
            request["circuit"]["wires"][3][1] = json!("uno.5V");
            assert!(check(&request).is_err());
            request["circuit"] = esp_circuit(board.id, 0, 4);
            request["circuit"]["wires"].as_array_mut().unwrap().drain(2..4);
            for key in ["layout", "parts", "properties"] {
                request["circuit"][key].as_object_mut().unwrap().remove("pull");
            }
            assert_eq!(check(&request).unwrap(), Requirement::Esp);
            request["circuit"] = graph;
            request["board"] = json!("uno");
            assert!(check(&request).is_err());
        }
        for (id, bad) in
            [("esp32", 24), ("esp32", 31), ("esp32s2", 22), ("esp32s3", 25), ("esp32c3", 22), ("esp32c6", 31)]
        {
            assert!(validated_panel(&esp_circuit(id, bad, 4)).is_err());
        }
    }

    #[test]
    #[ignore = "approved offline ESP Arduino and QEMU contact and conflict checks"]
    fn esp_wiring() -> Result<()> {
        let tools = live::esp_wiring_tools()?;
        let selected = std::env::var("SIFLUX_TEST_ESP32").ok();
        if selected.as_ref().is_some_and(|id| crate::design::esp_gpio(id).is_none()) {
            return Err("Unknown ESP profile".into());
        }
        for board in crate::boards::BOARDS {
            if selected.as_ref().is_some_and(|id| id != board.id) {
                continue;
            }
            let crate::boards::Pins::Esp32(chip) = board.pins else { continue };
            let (input, output) = match chip {
                0 => (34, 33),
                2 => (39, 40),
                9 => (41, 42),
                5 => (4, 5),
                13 => (18, 19),
                _ => return Err("Unexpected ESP chip".into()),
            };
            let graph = esp_circuit(board.id, input, output);
            for mode in ["INPUT", "OUTPUT"] {
                // Use an output-capable input for the direction conflict.
                let contact = if mode == "OUTPUT" { 4 } else { input };
                let circuit =
                    if mode == "OUTPUT" { esp_circuit(board.id, contact, output) } else { graph.clone() };
                let source = format!(
                    "void setup() {{ pinMode({contact},{mode}); pinMode({output},OUTPUT); Serial.begin(115200); Serial.println(\"ESP contact\"); }}\nvoid loop() {{ digitalWrite({output},!digitalRead({contact})); delay(1); }}"
                );
                let (sketch, _) = prepared(&serde_json::to_vec(
                    &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":contact,"circuit":circuit}),
                )?)?;
                let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
                let result = tools.desktop(&control, &sketch);
                let log = control.diagnostics.unwrap().into_inner().unwrap();
                eprintln!("{} {mode} {log}", board.id);
                if mode == "OUTPUT" {
                    assert!(result.is_err() && log.contains("Driver conflict on GPIO4"), "{result:?}");
                    continue;
                }
                let value = result?;
                let probe = &value["probe"];
                let uart: Vec<u8> = serde_json::from_value(probe["uart"].clone())?;
                eprintln!("{} {}", value["run"], String::from_utf8_lossy(&uart));
                assert!(String::from_utf8_lossy(&uart).contains("ESP contact"));
                assert_eq!(
                    probe["pins"].as_object().unwrap().len(),
                    crate::design::esp_gpio(board.id).unwrap().0.count_ones() as usize
                );
                for (pin, driven) in [(input, false), (output, true)] {
                    let states = probe["pins"][format!("GPIO{pin}")]["samples"].as_array().unwrap();
                    eprintln!("GPIO{pin} {states:?}");
                    let levels =
                        states.iter().filter(|v| v[1] == driven).map(|v| v[2] == true).collect::<Vec<_>>();
                    assert!(levels.ends_with(&[!driven, driven, !driven]), "{states:?}");
                }
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "approved offline ESP live panel, pause, resume and GPIO0"]
    fn esp_live_panel() -> Result<()> {
        let tools = live::esp_wiring_tools()?;
        let source = "void setup(){pinMode(0,INPUT);pinMode(42,OUTPUT);}
void loop(){digitalWrite(42,!digitalRead(0));delay(1);}";
        let (sketch, _) = prepared(&serde_json::to_vec(
            &json!({"board":"esp32s3","source":source,"tabs":{},"simulate":true,"circuit":esp_circuit("esp32s3",0,42)}),
        )?)?;
        let op = Operation::default();
        std::thread::scope(|scope| {
            let job = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
            let deadline = Instant::now() + Duration::from_secs(150);
            let mut passed = 0;
            for (command, lit) in [(0, false), (4, true), (6, true), (2, true), (0, false)] {
                if command & 2 != 0 {
                    op.panel(command);
                    std::thread::sleep(Duration::from_millis(180));
                }
                while Instant::now() < deadline && !job.is_finished() {
                    let state = op.panel(command);
                    if state.ready
                        && state.outputs & (1 << 42) != 0
                        && (state.levels & (1 << 42) != 0) == lit
                        && (state.levels & 1 == 0) == lit
                    {
                        passed += 1;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
            op.panel(1);
            let result = job.join().unwrap();
            assert!(result.is_ok(), "{result:?} {:?}", op.0.diagnostics);
            assert_eq!(passed, 5);
        });
        Ok(())
    }

    #[test]
    fn live_plain_sketch_validation_and_requirements() {
        for board in crate::boards::BOARDS {
            let live_req = json!({"board":board.id,"source":"void setup(){} void loop(){}","tabs":{},"simulate":true,"live":true});
            let req = simulator_requirement(&serde_json::to_vec(&live_req).unwrap()).unwrap();
            if matches!(board.pins, crate::boards::Pins::Esp32(_)) {
                assert_eq!(req, Requirement::Esp, "{}", board.id);
            } else if board.id == "uno" {
                assert_eq!(req, Requirement::Digital);
            } else {
                assert_eq!(req, Requirement::Avr, "{}", board.id);
            }
        }
        // Reject live without simulate or combined with probe.
        for bad in [
            json!({"board":"esp32","source":"","tabs":{},"simulate":false,"live":true}),
            json!({"board":"esp32","source":"","tabs":{},"simulate":true,"live":true,"probe":0}),
        ] {
            assert!(Sketch::parse(&serde_json::to_vec(&bad).unwrap()).is_err(), "{bad}");
        }
    }

    #[test]
    #[ignore = "approved offline ESP live bidirectional UART RX/TX and interactive QEMU checks"]
    fn esp_live_bidirectional_uart() -> Result<()> {
        let tools = live::esp_wiring_tools()?;
        let selected = std::env::var("SIFLUX_TEST_BOARD").ok();
        let cases: &[(&str, bool)] =
            &[("esp32", false), ("esp32s3", true), ("esp32c3", false), ("esp32c6", false), ("esp32s2", false)];
        for &(board_id, with_circuit) in cases {
            if selected.as_ref().is_some_and(|id| id != board_id) {
                continue;
            }
            let mode = esp_uart_mode(board_id).unwrap();
            let c6_init = if mode == EspUartMode::BidirectionalFifoFull { "Serial.setRxFIFOFull(1);" } else { "" };
            let (source, circuit) = if with_circuit {
                let src = format!(
                    "void setup(){{pinMode(42,OUTPUT);digitalWrite(42,LOW);Serial.begin(115200);{c6_init}Serial.println(\"READY\");}}
void loop(){{if(Serial.available()){{String line=Serial.readStringUntil('\\n');line.trim();if(line==\"LED1\")digitalWrite(42,HIGH);else if(line==\"LED0\")digitalWrite(42,LOW);Serial.print(\"ECHO:\");Serial.println(line);}}delay(10);}}"
                );
                (src, Some(esp_circuit(board_id, 0, 42)))
            } else {
                let src = format!(
                    "void setup(){{Serial.begin(115200);{c6_init}Serial.println(\"READY\");}}
void loop(){{if(Serial.available()){{String line=Serial.readStringUntil('\\n');line.trim();Serial.print(\"ECHO:\");Serial.println(line);}}delay(10);}}"
                );
                (src, None)
            };
            let request = json!({
                "board": board_id,
                "source": source,
                "tabs": {},
                "simulate": true,
                "live": circuit.is_none(),
                "circuit": circuit,
            });
            let (sketch, _) = prepared(&serde_json::to_vec(&request)?)?;
            let op = Operation::default();
            std::thread::scope(|scope| -> Result<()> {
                let job = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
                let deadline = Instant::now() + Duration::from_secs(120);
                let mut seen_total = 0u64;
                let mut stream = String::new();
                let wait_for = |op: &Operation,
                                seen_total: &mut u64,
                                stream: &mut String,
                                needle: &str,
                                expect_gpio42: Option<bool>|
                 -> Result<()> {
                    while Instant::now() < deadline && !job.is_finished() {
                        let sample = op.panel(0);
                        if let Some((total, tail)) = op.uart(*seen_total) {
                            *seen_total = total;
                            *stream = String::from_utf8_lossy(&tail).into_owned();
                        }
                        let gpio_ok = expect_gpio42.is_none_or(|high| {
                            sample.ready
                                && sample.outputs & (1 << 42) != 0
                                && (sample.levels & (1 << 42) != 0) == high
                        });
                        if sample.ready && stream.contains(needle) && gpio_ok {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(15));
                    }
                    Err(format!("{board_id} timed out waiting for {needle:?}, stream={stream:?}").into())
                };
                wait_for(&op, &mut seen_total, &mut stream, "READY", None)?;
                if mode == EspUartMode::TxOnly {
                    assert_eq!(op.uart_status(), UartStatus::Unavailable);
                    assert!(!op.send_uart(b"blocked\n"));
                } else {
                    while Instant::now() < deadline && op.uart_status() != UartStatus::Ready {
                        let _ = op.panel(0);
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    assert_eq!(op.uart_status(), UartStatus::Ready, "{board_id} receiver not ready");
                    if with_circuit {
                        assert!(op.send_uart(b"LED1\n"));
                        wait_for(&op, &mut seen_total, &mut stream, "ECHO:LED1", Some(true))?;
                        assert!(op.send_uart(b"LED0\n"));
                        wait_for(&op, &mut seen_total, &mut stream, "ECHO:LED0", Some(false))?;
                    } else {
                        assert!(op.send_uart(b"hello\n"));
                        wait_for(&op, &mut seen_total, &mut stream, "ECHO:hello", None)?;
                        // Pause blocks sending, resume restores bidirectional I/O.
                        let _ = op.panel(2);
                        assert_eq!(op.uart_status(), UartStatus::Unavailable);
                        assert!(!op.send_uart(b"paused\n"));
                        let _ = op.panel(0);
                        while Instant::now() < deadline && op.uart_status() != UartStatus::Ready {
                            let _ = op.panel(0);
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        assert!(op.send_uart("µ42\n".as_bytes()));
                        wait_for(&op, &mut seen_total, &mut stream, "ECHO:µ42", None)?;
                    }
                }
                op.panel(1);
                let result = job.join().unwrap().map_err(std::io::Error::other)?;
                assert_eq!(result["interactive"]["icount_sleep"], json!(true));
                assert_eq!(result["interactive"]["uart_rx"], json!(mode != EspUartMode::TxOnly));
                eprintln!("{board_id} PASS run={} total_uart={seen_total}", result["run"]);
                Ok(())
            })?;
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod wiring_tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    #[ignore = "approved offline AVR wiring and conflict fixtures"]
    fn check_wiring() -> Result<()> {
        let tools = live::wiring_test_tools()?;
        for board in crate::boards::BOARDS {
            let Some(count) = crate::design::gpio_count(board.id) else { continue };
            let input = count - 1;
            let output = count - 2;
            let graph = json!({"version":2,"parts":{"uno":crate::design::wiring_kind(board.id),"sw":"Pushbutton","led":"LED","r":"Resistor"},
            "layout":{"uno":[0,0],"sw":[200,0],"led":[200,100],"r":[200,200]},
            "wires":[["sw.A",format!("uno.D{input}")],["sw.B","uno.GND"],["r.1",format!("uno.D{output}")],["r.2","led.A"],["led.K","uno.GND"]]});
            let serial = if matches!(board.pins, crate::boards::Pins::Micro | crate::boards::Pins::Leonardo) {
                "Serial1"
            } else {
                "Serial"
            };
            for mode in ["INPUT_PULLUP", "OUTPUT"] {
                let source = format!(
                    "void setup() {{ pinMode({input},{mode}); pinMode({output},OUTPUT); {serial}.begin(9600); {serial}.write('W'); }}\nvoid loop() {{ digitalWrite({output},!digitalRead({input})); }}"
                );
                let (sketch, _) = prepared(&serde_json::to_vec(
                    &json!({"board":board.id,"source":source,"tabs":{},"simulate":true,"probe":input,"circuit":graph}),
                )?)?;
                let control = Control { diagnostics: Some(Default::default()), ..Default::default() };
                let result = tools.desktop(&control, &sketch);
                let log = control.diagnostics.unwrap().into_inner().unwrap();
                eprintln!("{} {mode} {log}", board.id);
                if mode == "OUTPUT" {
                    assert!(result.is_err() && log.contains("Driver conflict"), "{result:?}");
                    continue;
                }
                let value = result?;
                let probe = &value["probe"];
                eprintln!(
                    "{} {} {}",
                    value["run"],
                    probe["pins"][format!("D{input}")],
                    probe["pins"][format!("D{output}")]
                );
                assert_eq!(probe["uart"], json!([87]));
                assert_eq!(probe["pins"].as_object().unwrap().len(), count as usize);
                for (pin, driven) in [(input, false), (output, true)] {
                    let states = probe["pins"][format!("D{pin}")]["samples"].as_array().unwrap();
                    let levels =
                        states.iter().filter(|v| v[1] == driven).map(|v| v[2] == true).collect::<Vec<_>>();
                    assert!(levels.ends_with(&[!driven, driven, !driven]), "{states:?}");
                }
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "approved live Mega GPIO and UART conflict fixtures"]
    fn live_mega_panel() -> Result<()> {
        let tools = live::wiring_test_tools()?;
        let graph = json!({"version":2,"parts":{"uno":"AVR mega2560","a":"Switch","b":"Pushbutton","buzz":"Buzzer"},
        "layout":{"uno":[0,0],"a":[200,0],"b":[200,200],"buzz":[200,400]},
        "wires":[["a.A","uno.D0"],["a.B","uno.GND"],["b.A","uno.D69"],["b.B","uno.GND"],["buzz.+","uno.D1"],["buzz.-","uno.GND"]]});
        for (setup, error) in [
            ("pinMode(0,INPUT_PULLUP);", None),
            ("", Some("Floating input")),
            ("Serial.begin(9600);", Some("UART enabled")),
        ] {
            let source = format!(
                "void setup() {{ {setup} pinMode(69,INPUT_PULLUP); pinMode(1,OUTPUT); }}\nvoid loop() {{ digitalWrite(1,!digitalRead(0) && !digitalRead(69)); }}"
            );
            let (sketch, _) = prepared(&serde_json::to_vec(
                &json!({"board":"mega2560","source":source,"tabs":{},"simulate":true,"circuit":graph}),
            )?)?;
            let op = Operation::default();
            if let Some(reason) = error {
                assert!(tools.desktop(&op.0, &sketch).is_err());
                assert!(op.0.diagnostics.as_ref().unwrap().lock().unwrap().contains(reason));
                continue;
            }
            std::thread::scope(|scope| {
                let job = scope.spawn(|| tools.desktop(&op.0, &sketch).map_err(|e| e.to_string()));
                let deadline = Instant::now() + Duration::from_secs(45);
                let mut passed = 0;
                for closed in [0, 1, 1 | (1u128 << 69), 1 << 69, 0] {
                    while Instant::now() < deadline && !job.is_finished() {
                        let state = op.panel(closed << 2);
                        let mask = 1 | (1 << 69);
                        if state.ready
                            && state.outputs & 2 == 2
                            && state.levels & mask == mask ^ closed
                            && (state.levels & 2 != 0) == (closed == mask)
                        {
                            passed += 1;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(15));
                    }
                }
                op.panel(1);
                let result = job.join().unwrap();
                assert!(result.is_ok(), "{result:?} {:?}", op.0.diagnostics);
                assert_eq!(passed, 5);
            });
        }
        Ok(())
    }
}
