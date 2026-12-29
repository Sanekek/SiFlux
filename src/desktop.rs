//! Trusted desktop builds only. No new CLI or MCP operations.
//! The UI freezes the full snapshot before asking the operator to trust it.
pub mod capture;
/// USB boards. Discovery, the serial monitor and uploads work on Linux, Windows and macOS.
pub mod ports;
pub mod serial;
use crate::boards;
pub use crate::boards::{Board, Choice, Family, Setting, added};
pub use crate::design::{
    Address, ESP_ADC2_FIRMWARE_RESTRICTED, EspAdc, EspAdcCapability, EspAdcFirmware, EspGpioDirection, Grid,
    Handle, MAX_EDITS, Place, Rows, SIDE, Start, UNCHANGED, analog, analog_only, analog_range, apply_patch,
    board_pin, check_reply_syntax, describe, esp_adc, esp_adc_capability, esp_adc_pin, esp_gpio_direction,
    flash_pin, handle, i2c_address, i2c_pins, load, low_voltage, own_pin_numbers, part_active, part_offset,
    part_terminals, part_value, pin_name, pin_note, printed_name, project, simulated_serial, unit, wiring_board,
    wiring_family, wiring_kind, wiring_pin,
};
pub use crate::live::debug;
pub use crate::live::display;
pub use crate::live::esp32::qemu::{
    EspUartMode, SIM_FOLDER as ESP32_SIM_FOLDER, board_uart_mode as esp_uart_mode,
    sim_installed as esp32_sim_installed,
};
pub use crate::live::history::{HistoryEntry, run_history};
pub fn family(board: &str) -> Option<Family> {
    boards::find(board).map(Board::family)
}
/// Whether the simulator of a board can stop at breakpoints.
pub fn can_debug(board: &str) -> bool {
    match family(board) {
        Some(Family::Avr) => true,
        Some(Family::Esp32 | Family::Esp8266 | Family::Added) | None => false,
    }
}
/// Says why this computer cannot build for a board.
pub fn check_build(board: &str) -> Result<()> {
    family(board).map_or(Ok(()), check_host)
}
pub use crate::live::{AVRDUDE, PROGRAMS, ProgramFile, check_host, packages, tool};
use crate::{
    Result, Trace, live,
    process::{self, Control},
    score, summary,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::Ordering,
};

#[derive(Default, Deserialize, serde::Serialize)]
pub(crate) struct Panel {
    pub inputs: BTreeMap<String, Contact>,
    pub outputs: BTreeMap<String, u8>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub devices: BTreeMap<String, Device>,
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
    /// A sensor or divider drives the pin, so a pull-up does not matter.
    #[serde(default)]
    pub driven: bool,
    /// The contact is closed when the run starts.
    #[serde(default)]
    pub closed: bool,
}

/// A part whose pins a run follows cycle by cycle, by terminal.
#[derive(Deserialize, serde::Serialize)]
#[serde(untagged)]
pub(crate) enum Device {
    DistanceSensor {
        #[serde(rename = "TRIG")]
        trigger: u8,
        #[serde(rename = "ECHO")]
        echo: u8,
        /// Centimeters to the object when the run starts.
        start: i16,
    },
    Servo {
        #[serde(rename = "SIG")]
        signal: u8,
    },
    LedMatrix {
        #[serde(rename = "CLK")]
        clock: u8,
        #[serde(rename = "CS")]
        select: u8,
        #[serde(rename = "DIN")]
        data: u8,
        grid: crate::design::Grid,
    },
    I2c {
        #[serde(rename = "SDA")]
        data: u8,
        #[serde(rename = "SCL")]
        clock: u8,
        #[serde(flatten)]
        display: I2cDisplay,
    },
}

/// A display on the I2C bus, with its address.
#[derive(Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum I2cDisplay {
    Oled(Address),
    Lcd(Address),
}

impl Device {
    /// The pins that the sketch drives, with their terminals. Those of the I2C controller show nothing of
    /// what it sends.
    pub fn outputs(&self) -> Vec<(&'static str, u8)> {
        match *self {
            Self::DistanceSensor { trigger, .. } => vec![("TRIG", trigger)],
            Self::Servo { signal } => vec![("SIG", signal)],
            Self::LedMatrix { clock, select, data, .. } => vec![("CLK", clock), ("CS", select), ("DIN", data)],
            Self::I2c { .. } => vec![],
        }
    }

    /// The pin that the part drives.
    pub fn input(&self) -> Option<(&'static str, u8)> {
        match *self {
            Self::DistanceSensor { echo, .. } => Some(("ECHO", echo)),
            Self::Servo { .. } | Self::LedMatrix { .. } | Self::I2c { .. } => None,
        }
    }
}

/// What a servo or distance sensor made of the pulses on its pin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub signal: Signal,
    /// Where the arm of a servo stands.
    pub degrees: f32,
}

/// The last pulse, with its length in microseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Signal {
    #[default]
    None,
    Good(f32),
    /// The part cannot use it.
    Bad(f32),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sketch {
    #[serde(default)]
    pub board: Board,
    pub source: String,
    pub tabs: BTreeMap<String, String>,
    #[serde(default)]
    pub libraries: Vec<crate::library::Source>,
    pub simulate: bool,
    #[serde(default)]
    pub live: bool,
    /// Build with debug information, so that the live simulation can stop at lines.
    #[serde(default)]
    pub debug: bool,
    pub circuit: Option<Value>,
    #[serde(skip)]
    pub panel: Option<Panel>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Sample {
    pub ready: bool,
    pub levels: u128,
    pub outputs: u128,
    /// Last row of the most recently queued solver block, not a firmware conversion.
    pub adc_mv: Option<[u16; 16]>,
}

pub use crate::language;

/// Gives folders of this computer other names in what tools and sketches print. The first that fits counts.
pub fn rename_folders(text: &str, folders: &[(&std::path::Path, &str)]) -> String {
    process::redact(text, folders, cfg!(windows))
}
pub use crate::live::{can_check, can_simulate, check_pin, check_simulate};

impl Sketch {
    pub(crate) fn parse(input: &[u8]) -> Result<Self> {
        let mut sketch: Sketch = serde_json::from_slice(input)?;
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
        if sketch.simulate && !can_simulate(sketch.board.id) {
            return Err(crate::live::NO_SIMULATOR.into());
        }
        if sketch.live && !sketch.simulate {
            return Err("A live run needs the simulator. Set simulate to true.".into());
        }
        if sketch.debug && !sketch.live {
            return Err("The debugger needs a live simulation. Use Run.".into());
        }
        if sketch.debug && !can_debug(sketch.board.id) {
            return Err(
                "The debugger works with AVR boards for now. Remove the breakpoints to run this sketch.".into()
            );
        }
        if sketch.debug && sketch.circuit.as_ref().is_some_and(|c| c["version"] == 1) {
            return Err("The fixed button kit cannot stop at lines. Remove the breakpoints to run it.".into());
        }
        // Some file systems do not tell these apart: `K`, `k` and the Kelvin sign, or `s` and the long one.
        let same = |name: &str| name.to_uppercase().to_lowercase();
        let mut names = BTreeSet::from(["blink.ino".to_owned()]);
        for name in sketch.tabs.keys() {
            // Many cores read compiler flags from a header beside the sketch.
            let flags = match sketch.board.family() {
                Family::Avr => false,
                Family::Esp32 => same(name) == "build_opt.h",
                // It has the name of the sketch. People who know it from the ESP32 use the other one.
                Family::Esp8266 | Family::Added => {
                    same(name) == "build_opt.h" || !name.contains('/') && same(name).ends_with(".ino.globals.h")
                }
            };
            if flags {
                return Err(
                    format!("SiFlux does not use the compiler flags in {name}. Rename or remove it.").into()
                );
            }
            if !is_source(name) {
                return Err(format!("{name} is not a file that Arduino builds").into());
            }
            crate::library::check_path(name)?;
            // The main sketch has a name of its own here.
            if !names.insert(same(name)) {
                return Err(format!("Rename {name}. Another file of the build has this name.").into());
            }
        }
        for file in sketch.tabs.values().chain([&sketch.source]) {
            if file.contains('\0') {
                return Err("use UTF-8 files without NUL".into());
            }
        }
        crate::library::check_all(&sketch.libraries)?;
        if sketch.simulate {
            sketch.board = sketch.board.simulated();
        }
        Ok(sketch)
    }
}

/// Names that Arduino allows for a sketch and its folder.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 63 && crate::library::valid_dir(name)
}

/// Text beside a sketch that SiFlux opens and saves, but that no build uses.
const DOCUMENTS: &[&str] = &[
    "md", "txt", "json", "csv", "html", "css", "js", "xml", "yaml", "yml", "toml", "ini", "cfg", "py", "sh",
    "inc", "cc", "cxx", "hxx",
];
/// Files of a project folder that hold something else than text the user edits.
pub const CIRCUIT_FILE: &str = "circuit.json";
pub const SETTINGS_FILE: &str = "siflux.json";

/// Files that the Arduino builder compiles or includes: beside the sketch and below its `src` folder.
pub fn is_source(path: &str) -> bool {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let Some((stem, kind)) = name.rsplit_once('.') else { return false };
    let code = matches!(kind, "c" | "cpp" | "S" | "h" | "hh" | "hpp" | "tpp" | "ipp");
    !stem.is_empty()
        && match folder {
            "" => code || kind == "ino",
            _ => code && (folder == "src" || folder.starts_with("src/")),
        }
}

/// Text documents supported at the project root (not compiled by the Arduino builder).
pub fn is_document(name: &str) -> bool {
    let kind = name.rsplit_once('.').map(|(_, kind)| kind.to_ascii_lowercase());
    let known = match &kind {
        Some(kind) => DOCUMENTS.contains(&kind.as_str()),
        None => matches!(name, "README" | "LICENSE" | "Makefile"),
    };
    known
        && !name.contains('/')
        && !name.starts_with('.')
        && !name.eq_ignore_ascii_case(CIRCUIT_FILE)
        && !name.eq_ignore_ascii_case(SETTINGS_FILE)
}

/// Windows gives these names to devices, whatever follows a dot.
pub fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or(stem.strip_prefix("LPT"))
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
}

/// Why a project cannot have a file with this name, in a few words. Nothing if it can.
pub fn file_refusal(name: &str) -> Option<String> {
    let works = |name: &str| is_source(name) || is_document(name);
    if works(name) {
        return None;
    }
    if name.split_once('/').is_some_and(|(top, _)| top != "src") {
        return Some("Folders must be inside src/".into());
    }
    if name.ends_with(' ') {
        return Some("Remove the space at the end".into());
    }
    let file = name.rsplit('/').next().unwrap_or_default();
    if file.starts_with('.') {
        return Some("Names can’t start with a dot".into());
    }
    if name.eq_ignore_ascii_case(CIRCUIT_FILE) || name.eq_ignore_ascii_case(SETTINGS_FILE) {
        return Some(format!("SiFlux needs {name} itself"));
    }
    let kind = file.rsplit_once('.').map_or("", |(_, kind)| kind);
    let small = kind.to_ascii_lowercase();
    Some(if kind.is_empty() {
        "Add an ending, like .h or .cpp".into()
    } else if works(&format!("a.{kind}")) {
        format!("Put .{kind} files outside src/")
    } else if works(&format!("a.{small}")) {
        format!("Use .{small}, not .{kind}")
    } else {
        format!("SiFlux can’t edit .{kind} files")
    })
}

/// Full path and extension validation shared by manual file creation and assistant file creation.
pub fn check_project_file(name: &str) -> Result<()> {
    if let Some(problem) = file_refusal(name) {
        return Err(format!("{name}: {problem}").into());
    }
    crate::library::check_path(name)?;
    if name.split('/').any(is_device) {
        return Err(format!("{name}: Windows keeps this name for a device").into());
    }
    Ok(())
}

/// Rejects file-vs-directory path prefix collisions (case-insensitively), such as `src/a.h` and `src/a.h/b.h`.
pub fn check_file_paths<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let mut sorted: Vec<(String, &'a str)> =
        names.into_iter().map(|name| (name.to_ascii_lowercase(), name)).collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for pair in sorted.windows(2) {
        let ((lower_a, a), (lower_b, b)) = (&pair[0], &pair[1]);
        if lower_b.strip_prefix(lower_a.as_str()).is_some_and(|rest| rest.starts_with('/')) {
            return Err(format!("{a} and {b} cannot both exist as a file and a folder.").into());
        }
    }
    Ok(())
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
                t.history_name = name.filter(|n| valid_name(n)).map(str::to_owned);
                t
            })
            .map_err(|e| format!("Check Tools → Compiler setup. {e}")),
        None => live::lock_root().map_err(|e| e.to_string()),
    };
    if input == b"boards" {
        return Ok(json!({"profiles":boards()}));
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
    let (sketch, kit) = prepared(input)?;
    if sketch.simulate {
        check_simulate(sketch.board.id)?;
    }
    live::check_host(sketch.board.family())?;
    crate::platform::check_tool_support()?;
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

/// Replay the bundled trace without a simulator or any access to tools.
pub fn replay(slow: bool) -> Result<Value> {
    let (trace, uart): (&[u8], &[u8]) = if slow {
        (include_bytes!("../tests/recorded/1hz.json"), b"PASS 2 Hz\r\n")
    } else {
        (include_bytes!("../tests/recorded/2hz.json"), b"")
    };
    Ok(measurement(&serde_json::from_slice(trace)?, uart, "Replay · SiFlux AVR"))
}

/// Every board, as JSON.
pub fn boards() -> Value {
    all_boards().map(|b| json!({"id":b.id,"name":b.name,"processor":b.processor})).collect()
}

/// Every board, with standard settings.
pub use boards::all as all_boards;
pub use boards::find as find_board;

/// True for an ESP input-only pin (valid GPIO with no output driver).
pub fn input_only_gpio(board: &str, pin: u8) -> bool {
    esp_gpio_direction(board, pin) == Some(EspGpioDirection::InputOnly)
}

/// Check a frozen snapshot without loading tools or touching the filesystem.
pub fn validate(input: &[u8]) -> Result<()> {
    simulator_requirement(input).map(|_| ())
}

/// Interactive simulator a snapshot needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    None,
    Avr,
    Esp,
}

/// Bound on a frozen build snapshot. Project libraries make real snapshots
/// tens of megabytes; past this size the project is almost certainly wrong.
pub const MAX_SNAPSHOT: usize = 512 << 20;
/// Longest part ID the circuit validator accepts.
pub const MAX_PART_ID: usize = crate::design::MAX_ID;
/// Bound on circuit JSON read from disk.
pub const MAX_CIRCUIT: usize = crate::design::MAX_CIRCUIT;

/// Validate once and report which interactive simulator the snapshot needs.
pub fn simulator_requirement(input: &[u8]) -> Result<Requirement> {
    if input.len() > MAX_SNAPSHOT {
        return Err(format!(
            "This build is over {} MiB. Remove large files from the sketch or its libraries.",
            MAX_SNAPSHOT >> 20
        )
        .into());
    }
    let sketch = prepared(input)?.0;
    Ok(match (sketch.panel, sketch.board.family()) {
        // Boards without a simulator never have a panel.
        (None, _) | (_, Family::Esp8266 | Family::Added) => Requirement::None,
        (Some(_), Family::Avr) => Requirement::Avr,
        (Some(_), Family::Esp32) => Requirement::Esp,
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
            None if sketch.live => sketch.panel = Some(Panel::default()),
            None if !can_check(sketch.board.id, false) => {
                return Err("The check of a sketch without wiring watches GPIO13, which is not pin 13 of this board. Add wiring, or use Run.".into());
            }
            None => (),
        }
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

/// One thread per operator-approved snapshot. Only that thread calls run.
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
        let _ = self.take_firmware();
        let _ = self.take_program();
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
                // The last stage of the progress is the simulation, so the build itself was fine.
                json!({"error":e.to_string(),"log":log,"stopped":self.build_progress().0 == 100})
            }
        }
    }

    /// The files that a build for an added board made, once.
    pub fn take_program(&self) -> Vec<ProgramFile> {
        self.0.program.lock().map(|mut files| std::mem::take(&mut *files)).unwrap_or_default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
        self.0.debug.wake();
    }

    pub fn build_progress(&self) -> (u8, String) {
        self.0.build_progress.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// The result of the build, once, as soon as the simulation begins. What `run` returns has it too.
    pub fn take_built(&self) -> Option<Value> {
        self.0.built.lock().ok()?.take()
    }

    pub fn panel(&self, command: u128) -> Sample {
        let Ok(mut panel) = self.0.panel.lock() else { return Sample::default() };
        let changed = std::mem::replace(&mut panel.0, command) != command;
        let sample = panel.1;
        drop(panel);
        if changed {
            self.0.debug.wake();
        }
        sample
    }

    /// Stop at these lines from now on. This works before and during the run.
    pub fn set_breakpoints(&self, breakpoints: BTreeSet<debug::Position>) {
        self.0.debug.set_breakpoints(breakpoints);
    }

    /// Control a sketch that was built for the debugger. A step before the run stops it at the
    /// first line of setup().
    pub fn debug(&self, command: debug::Command) {
        self.0.debug.command(command);
    }

    pub fn debug_state(&self) -> std::sync::Arc<debug::State> {
        self.0.debug.state()
    }

    /// What the servos and distance sensors last received. `None` while the simulator writes it.
    pub fn readings(&self) -> Option<BTreeMap<String, Reading>> {
        self.0.readings.try_lock().ok().map(|readings| readings.clone())
    }

    /// What the displays show. `None` while the simulator writes it.
    pub fn pictures(&self) -> Option<BTreeMap<String, display::Picture>> {
        self.0.pictures.try_lock().ok().map(|pictures| pictures.clone())
    }

    /// Where the sliders stand, in tenths above the lowest level of each part. The simulator only
    /// copies them, so this waits for it rather than lose a change.
    pub fn adc_controls(&self, values: &BTreeMap<String, u16>) {
        if values.keys().all(|id| id.len() <= crate::design::MAX_ID)
            && let Ok(mut controls) = self.0.adc.lock()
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

    /// What the sketch used so far that the simulator does not model.
    pub fn unmodeled(&self) -> Vec<String> {
        self.0.unmodeled.try_lock().map(|list| list.clone()).unwrap_or_default()
    }

    pub fn uart(&self, previous: u64) -> Option<(u64, Vec<u8>)> {
        let data = self.0.uart.try_lock().ok()?;
        (data.0 != previous).then(|| data.clone())
    }

    /// When the lines since the last call ended. Ask after `uart`, so that no line comes without one.
    pub fn line_ends(&self) -> Vec<serial::LineEnd> {
        self.0.line_ends.lock().map(|mut ends| ends.take()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
