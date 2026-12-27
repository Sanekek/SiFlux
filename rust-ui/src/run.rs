use crate::{
    Result,
    canvas::Place,
    project::{Project, Snapshot, store::chats::Build},
    theme::*,
};
use eframe::egui::*;
use embedded_lab::desktop::{
    Board, Operation,
    debug::{Command, Position, State},
    replay,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(crate) mod analyzer;
mod axis;
pub(crate) mod build_view;
mod composer;
mod controls;
pub mod history;
mod plotter;
pub(crate) mod report;
mod serial;

/// The tab of the logic analyzer.
pub const ANALYZER: usize = 3;
/// The tab of the serial plotter.
pub const PLOTTER: usize = 4;
/// Height of the message line below the serial output and the plot.
pub const COMPOSER: f32 = 39.;

/// The place of the calculated circuit among the tabs.
pub const CIRCUIT: usize = 5;
/// The width its tools need.
const CIRCUIT_TOOLS: f32 = 235.;

/// The Circuit tab, which the wiring draws.
pub struct CircuitTab<'a> {
    /// How many there are, and the color of the worst.
    pub problems: Option<(usize, Color32)>,
    pub draw: &'a mut dyn FnMut(&mut Ui, Place),
}

/// How many runs there were.
static RUNS: AtomicU64 = AtomicU64::new(0);

struct Worker {
    op: Arc<Operation>,
    interactive: bool,
    debug: Option<DebugRun>,
    handle: JoinHandle<Value>,
}

/// A run that can stop at lines.
#[derive(Default)]
struct DebugRun {
    /// What the desktop shows of it.
    state: Arc<State>,
    /// Whether the sketch was stopped or asked to pause, to notice a press of Pause or Resume.
    paused: bool,
    /// When the person asked for something that the sketch has not answered.
    asked: Option<Instant>,
}

impl DebugRun {
    fn ask(&mut self, op: &Operation, command: Command) {
        op.debug(command);
        self.asked = Some(Instant::now());
    }

    /// Take over what the sketch says.
    fn update(&mut self, op: &Operation, paused: &mut bool) {
        if *paused != self.paused {
            self.paused = *paused;
            self.ask(op, if *paused { Command::Pause } else { Command::Continue });
        }
        let state = op.debug_state();
        // Most steps end at once. Keep showing the last stop until then, so that nothing flickers.
        let stepping = self.state.stop.is_some()
            && state.stop.is_none()
            && self.asked.is_some_and(|at| at.elapsed() < Duration::from_millis(150));
        if state.version != self.state.version && !stepping {
            *paused = state.stop.is_some();
            *self = Self { state, paused: *paused, asked: None };
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(mut physical) = self.physical.take() {
            physical.disconnect();
        }
        if let Some(worker) = self.worker.take() {
            worker.op.cancel();
            drop(worker.op);
            let _ = worker.handle.join();
        }
    }
}
#[derive(Default)]
pub struct Contacts {
    /// Slider positions of analog controls and distance sensors.
    pub adc: std::collections::BTreeMap<String, u16>,
    /// What servos and distance sensors made of their pulses.
    pub readings: std::collections::BTreeMap<String, embedded_lab::desktop::Reading>,
    /// What the displays show.
    pub pictures: std::collections::BTreeMap<String, embedded_lab::desktop::display::Picture>,
    pub paused: bool,
    pub restart: bool,
    closed: u128,
    held: u128,
    held_adc: Option<String>,
    pub stop: bool,
    /// The run is for an assistant, so it only ends and does not start again.
    pub fixed: bool,
    placed: bool,
    /// Where everything stood at first: the closed contacts and the sliders.
    start: (u128, std::collections::BTreeMap<String, u16>),
}
impl Contacts {
    /// Put every part where the circuit says a run starts. Later calls change nothing.
    pub fn place(&mut self, info: &Value) {
        if std::mem::replace(&mut self.placed, true) {
            return;
        }
        let plan = &info["interactive"];
        for input in plan["inputs"].as_object().into_iter().flat_map(|inputs| inputs.values()) {
            if let (Some(pin @ 0..=69), true) = (input["pin"].as_u64(), input["closed"] == true) {
                self.closed |= 1 << pin;
            }
        }
        for group in [&plan["adc"]["controls"], &plan["devices"]] {
            for id in group.as_object().into_iter().flat_map(|controls| controls.keys()) {
                let component = &info["components"][id];
                if !component["control"].is_null() {
                    self.adc.insert(id.clone(), crate::canvas::start_position(component));
                }
            }
        }
        self.start = (self.closed, self.adc.clone());
    }
    /// Whether anything stands elsewhere than at first.
    fn moved(&self) -> bool {
        self.closed != self.start.0 || self.adc != self.start.1
    }
    pub fn press(&mut self, input: &Value, shift: bool) {
        if let Some(pin @ 0..=69) = input["pin"].as_u64() {
            let mask = 1 << pin;
            if shift || input["toggle"] == true {
                self.closed ^= mask
            } else {
                self.held = mask;
                self.closed |= mask
            }
        }
    }
    pub fn press_adc(&mut self, id: &str, toggle: bool) {
        let value = self.adc.entry(id.into()).or_default();
        if toggle {
            *value = if *value == 0 { 1000 } else { 0 };
        } else {
            *value = 1000;
            self.held_adc = Some(id.into());
        }
    }
    pub fn closed(&self, pin: u64) -> bool {
        self.closed & (1 << pin) != 0
    }
    pub fn release(&mut self) {
        if let Some(id) = self.held_adc.take() {
            self.adc.insert(id, 0);
        }
        self.closed &= !self.held;
        self.held = 0;
    }
    fn command(&self) -> u128 {
        if self.stop || self.restart { 1 } else { (self.closed << 2) | ((self.paused as u128) << 1) }
    }
}
/// Where Run and the Serial monitor point. Mirrors the toolbar destination picker.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Destination {
    #[default]
    Simulator,
    /// A physical board on the selected USB port, if any.
    Board(Option<String>),
}

#[derive(Default)]
pub struct Monitor {
    pub destination: Destination,
    pub firmware: Option<Arc<embedded_lab::desktop::ports::upload::Firmware>>,
    /// The files of a build for an added board, the best one first.
    pub program: Arc<Vec<embedded_lab::desktop::ProgramFile>>,
    pub(crate) physical: Option<crate::device::serial::Physical>,
    pub connect_requested: bool,
    pub(crate) analyzer: analyzer::Analyzer,
    pub contacts: Contacts,
    worker: Option<Worker>,
    pub sample: embedded_lab::desktop::Sample,
    pub result: Value,
    pub data: String,
    pub show: bool,
    pub tab: usize,
    pub live_plain: bool,
    pub source: Option<(Project, Board)>,
    uart: (u64, Vec<u8>),
    build: build_view::BuildView,
    pub jump: Option<(String, usize)>,
    serial: serial::SerialView,
    composer: composer::Composer,
    plotter: plotter::Plotter,
    pub baud: u32,
    pub zoom: bool,
    preview: bool,
    /// The person ended the last run.
    cancelled: bool,
    /// What the sketch used that the simulator does not model.
    pub unmodeled: Vec<String>,
    /// The last run was more than a build.
    simulated: bool,
    signals: report::Signals,
    /// The user pressed or moved something during the run.
    touched: bool,
    /// No other run has the same.
    number: u64,
    /// Since when the sketch runs, and how long it did.
    runs: Option<Instant>,
    ran: Duration,
    /// When a run that an assistant started ends, from when the sketch runs.
    limit: Option<Duration>,
}
impl Monitor {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn build_progress(&self) -> (u8, String) {
        self.worker.as_ref().map(|w| w.op.build_progress()).unwrap_or_default()
    }
    /// How the build of this run went, once that is known.
    pub fn build_outcome(&self) -> Option<Build> {
        if self.busy() {
            // The last stage is the simulation, so the build itself was fine.
            return (self.build_progress().0 == 100).then(|| Build::Built(String::new()));
        }
        self.build.report.as_ref()?.outcome(self.cancelled)
    }
    pub fn build_elapsed(&self) -> Option<Duration> {
        self.build.started.map(|t| t.elapsed())
    }
    /// A run for an assistant. It ends after this time and opens no panel. Returns its number.
    pub fn start_for_assistant(&mut self, snapshot: Snapshot, length: Duration, ctx: Context) -> Result<u64> {
        let show = self.show;
        self.start(snapshot, ctx)?;
        self.show = show;
        self.limit = Some(length);
        self.contacts.fixed = true;
        Ok(self.number)
    }
    /// The number of the last run.
    pub fn number(&self) -> u64 {
        self.number
    }
    /// The user ended the last run.
    pub fn was_cancelled(&self) -> bool {
        self.cancelled
    }
    pub fn start(&mut self, snapshot: Snapshot, ctx: Context) -> Result<()> {
        if self.busy() {
            return Err("An operation is already active".into());
        }
        let op = Arc::new(Operation::for_project(&snapshot.project.name));
        let debug = snapshot.debug.map(|launch| {
            op.set_breakpoints(launch.breakpoints);
            launch.first.into_iter().for_each(|command| op.debug(command));
            DebugRun::default()
        });
        let task = op.clone();
        let identity = analyzer::fingerprint(&snapshot.bytes);
        let mut contacts = Contacts::default();
        if let Some(info) = snapshot.project.check()? {
            contacts.place(&info);
            // The sketch may read its inputs before this window draws again.
            op.panel(contacts.command());
            op.adc_controls(&contacts.adc);
        }
        let tools = crate::setup::tools().map_err(|e| e.to_string());
        let handle = thread::Builder::new().name("siflux-build".into()).spawn(move || {
            let result = match tools {
                Ok(path) => task.run_with_tools(&snapshot.bytes, Some(&path)),
                Err(e) => json!({"error":e}),
            };
            ctx.request_repaint();
            result
        })?;
        let interactive = snapshot.requirement != embedded_lab::desktop::Requirement::None;
        let live_plain = snapshot.live && snapshot.project.graph.is_none();
        let open = match self.tab {
            tab @ (2 | PLOTTER) if interactive || live_plain => Some(tab),
            _ => live_plain.then_some(2),
        };
        self.reset_run();
        self.contacts = contacts;
        self.analyzer.identity = identity;
        self.live_plain = live_plain;
        self.simulated = snapshot.simulate;
        if let Some(tab) = open {
            self.tab = tab;
        }
        self.worker = Some(Worker { op, handle, interactive, debug });
        self.source = Some((snapshot.project, snapshot.board));
        self.build.started = Some(Instant::now());
        self.show = true;
        self.data = "Building…".into();
        Ok(())
    }
    fn reset_run(&mut self) {
        let (baud, zoom, options) = (self.baud, self.zoom, self.serial.options);
        let build_history = self.build.preserve_history();
        let destination = std::mem::take(&mut self.destination);
        let physical = self.physical.take().filter(crate::device::serial::Physical::is_active);
        let mut plotter = std::mem::take(&mut self.plotter);
        let composer = std::mem::take(&mut self.composer);
        let mut analyzer = std::mem::take(&mut self.analyzer);
        analyzer.restart();
        if physical.is_none() {
            plotter.restart();
        }
        *self = Self::default();
        self.plotter = plotter;
        self.composer = composer;
        self.analyzer = analyzer;
        self.baud = baud;
        self.zoom = zoom;
        self.serial.options = options;
        self.build.restore_history(build_history);
        self.destination = destination;
        self.physical = physical;
        self.number = RUNS.fetch_add(1, Ordering::Relaxed) + 1;
    }
    pub(crate) fn set_physical(&mut self, session: crate::device::serial::Physical) {
        self.baud = session.baud;
        self.serial.restart();
        self.plotter.restart();
        self.physical = Some(session);
    }
    pub(crate) fn disconnect_physical(&mut self) {
        if let Some(physical) = &mut self.physical {
            physical.disconnect();
        }
    }
    pub(crate) fn physical_active(&self) -> bool {
        self.physical.as_ref().is_some_and(crate::device::serial::Physical::is_active)
    }
    pub(crate) fn release_physical(&mut self) -> bool {
        let was_active = self.physical_active();
        self.disconnect_physical();
        was_active
    }
    pub fn cancel(&mut self) {
        if let Some(worker) = &mut self.worker {
            worker.op.cancel();
            self.cancelled = true;
            if let Some(debug) = &mut worker.debug {
                debug.asked = Some(Instant::now());
            }
        }
    }
    /// Look like a run with the debugger, for tests that say themselves what the sketch does.
    #[cfg(test)]
    pub fn pretend_to_debug(&mut self) {
        let op = Arc::<Operation>::default();
        let task = op.clone();
        // The run lasts until the monitor lets go of it.
        let handle = thread::spawn(move || {
            while Arc::strong_count(&task) > 1 {
                thread::sleep(Duration::from_millis(5));
            }
            Value::Null
        });
        self.worker = Some(Worker { op, handle, interactive: true, debug: Some(DebugRun::default()) });
        self.sample.ready = true;
    }
    /// Look like a finished run with this result.
    #[cfg(test)]
    pub fn pretend_result(&mut self, project: &Project, board: Board, result: Value) {
        if let Some(Worker { op, handle, .. }) = self.worker.take() {
            drop(op);
            handle.join().unwrap();
        }
        self.source = Some((project.clone(), board));
        self.finish(result);
    }
    fn debug_run(&mut self) -> Option<(&Operation, &mut DebugRun)> {
        let worker = self.worker.as_mut()?;
        Some((&worker.op, worker.debug.as_mut()?))
    }
    /// Whether this run can stop at lines.
    pub fn debugging(&self) -> bool {
        self.debug_state().is_some()
    }
    pub fn debug_state(&self) -> Option<Arc<State>> {
        Some(self.worker.as_ref()?.debug.as_ref()?.state.clone())
    }
    pub fn debug(&mut self, command: Command) {
        if let Some((op, run)) = self.debug_run() {
            run.ask(op, command);
        }
    }
    pub fn set_breakpoints(&mut self, breakpoints: BTreeSet<Position>) {
        if let Some((op, run)) = self.debug_run() {
            op.set_breakpoints(breakpoints);
            run.asked = Some(Instant::now());
        }
    }
    pub fn replay(&mut self, slow: bool) -> Result<()> {
        if self.busy() {
            return Err("Stop the active operation first".into());
        }
        let m = replay(slow)?;
        self.reset_run();
        self.finish(json!({"measurement":m}));
        self.show = true;
        Ok(())
    }
    fn finish(&mut self, mut value: Value) {
        self.sample = Default::default();
        self.analyzer.failed = value["error"].is_string();
        if value["measurement"].is_object() {
            self.analyzer.measurement(&value["measurement"]);
        }
        // Only a failure opens the output by itself. The user may have closed it during the run.
        self.show |= self.analyzer.failed && !self.cancelled && self.limit.is_none();
        if value["error"].is_string() {
            self.tab = 0;
        } else if value["measurement"].is_object() {
            self.tab = 1;
        }
        if let Some(bytes) = value["measurement"]["uart"].as_array() {
            self.uart.1 = bytes.iter().filter_map(|v| v.as_u64().map(|n| n as u8)).collect();
            self.uart.0 = bytes.len() as u64;
        }
        if self.physical.is_none() {
            self.plotter.feed(self.uart.0, &self.uart.1, vec![]);
        }
        if let Some(m) = value.as_object_mut() {
            m.remove("build_args");
        }
        self.data = if let Some(e) = value["error"].as_str() {
            format!("{e}\n{}", value["log"].as_str().unwrap_or_default())
        } else {
            format!("{value:#}")
        };
        let main_tab = self.source.as_ref().map(|(p, _)| p.main()).unwrap_or_default();
        self.build.update(&value, &main_tab, &self.data);
        self.result = value;
    }
    pub fn poll(&mut self, ctx: &Context) {
        if let Some(physical) = &mut self.physical {
            if physical.poll() {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            let ends = std::mem::take(&mut physical.lines);
            self.plotter.feed(physical.data.0, &physical.data.1, ends);
        }
        if let Some(w) = &mut self.worker {
            if ctx.input(|i| !i.pointer.primary_down() || !i.focused) {
                self.contacts.release();
            }
            if w.interactive {
                if !self.contacts.adc.is_empty() {
                    w.op.adc_controls(&self.contacts.adc);
                }
                self.touched |= self.contacts.moved();
                self.sample = w.op.panel(self.contacts.command());
                if let Some(readings) = w.op.readings() {
                    self.contacts.readings = readings;
                }
                if let Some(pictures) = w.op.pictures() {
                    self.contacts.pictures = pictures;
                }
            }
            if let Some(run) = &mut w.debug {
                run.update(&w.op, &mut self.contacts.paused);
            }
            if let Some(data) = w.op.uart(self.uart.0) {
                self.uart = data
            }
            if let Some(batch) = w.op.take_capture() {
                self.signals.follow(&batch);
                self.analyzer.append(batch);
            }
            if self.sample.ready {
                self.runs.get_or_insert_with(Instant::now);
            }
            if self.runs.zip(self.limit).is_some_and(|(since, limit)| since.elapsed() >= limit) {
                self.contacts.stop = true;
            }
            if let Some(built) = w.op.take_built() {
                let main_tab = self.source.as_ref().map(|(p, _)| p.main()).unwrap_or_default();
                self.build.built(&built, &main_tab);
            }
            self.unmodeled = w.op.unmodeled();
            let ends = w.op.line_ends();
            if self.physical.is_none() {
                self.plotter.feed(self.uart.0, &self.uart.1, ends);
            }
            if w.handle.is_finished() {
                if let Some(done) = self.worker.take() {
                    let result = done.handle.join().unwrap_or_else(|_| json!({"error":"Build worker panicked"}));
                    if let Some(batch) = done.op.take_capture() {
                        self.signals.follow(&batch);
                        self.analyzer.append(batch);
                    }
                    self.ran = self.runs.take().map(|since| since.elapsed()).unwrap_or_default();
                    if result["firmware"].is_object() && result.get("error").is_none() {
                        self.firmware = done.op.take_firmware().map(Arc::new);
                    }
                    self.program = done.op.take_program().into();
                    self.finish(result)
                }
            } else if let Some(run) = &w.debug
                && run.state.stop.is_some()
            {
                // Nothing happens until the person asks for it.
                if run.asked.is_some() {
                    ctx.request_repaint_after(Duration::from_millis(10));
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }
    }
    /// Pass on what the person asked for in this frame, also while a stopped sketch causes no others.
    pub fn answer(&mut self, ctx: &Context) {
        let (paused, ends) = (self.contacts.paused, self.contacts.command() & 1 != 0);
        if let Some((_, run)) = self.debug_run() {
            if ends {
                run.asked = Some(Instant::now());
            }
            if run.asked.is_some() || run.paused != paused {
                ctx.request_repaint();
            }
        }
    }
    fn limits(&self) -> String {
        format!("Not simulated: {}. A board may behave differently.", self.unmodeled.join("; "))
    }
    /// What the last build said about lines of the project: tab, line and column from 1, and whether
    /// it is an error.
    pub fn found(&self) -> impl Iterator<Item = (&str, usize, usize, bool, &str)> {
        let report = self.build.report.iter().filter(|_| !self.preview && !self.busy());
        report.flat_map(|report| &report.diagnostics).filter_map(|d| {
            let error = d.severity == build_view::Severity::Error;
            Some((d.file.as_deref()?, d.line?, d.column.unwrap_or(1), error, d.message.as_str()))
        })
    }
    pub fn initial(wiring: bool) -> Self {
        let mut out = Self::default();
        out.show = true;
        out.baud = 9600;
        out.data = if wiring {
            "Drag a part from the library. Click two pins to wire them. Esc cancels.\nThe switch above opens the code. Circuit shows voltages, currents and limits without a sketch. Run starts supported digital circuits."
        } else {
            "Build          Compile for the selected board.\nRun            Run a live interactive simulation with the Serial monitor.\nRun & Check    Check AVR D13 or supported ESP GPIO13 registers over four virtual seconds."
        }.into();
        out
    }
    pub fn preview_serial(text: String) -> Self {
        let mut out = Self::default();
        out.show = true;
        out.tab = 2;
        out.baud = 115200;
        out.uart = (text.len() as u64, text.into_bytes());
        out.data = "Dev preview · sample serial stream".into();
        out.preview = true;
        out
    }
    /// A plot of lines that ended at these times in seconds.
    pub fn preview_plot(lines: impl Iterator<Item = (f64, String)>) -> Self {
        let mut out = Self::default();
        let (mut text, mut ends) = (String::new(), vec![]);
        for (at, line) in lines {
            text += &line;
            text.push('\n');
            ends.push((text.len() as u64, (at * 1e6) as u64));
        }
        out.plotter.feed(text.len() as u64, text.as_bytes(), ends);
        out.show = true;
        out.tab = PLOTTER;
        out.preview = true;
        out
    }
    /// A finished run with these signals.
    pub fn preview_signals(capture: embedded_lab::desktop::capture::Capture) -> Self {
        let mut out = Self::default();
        out.analyzer.append(capture);
        out.show = true;
        out.tab = ANALYZER;
        out.preview = true;
        out
    }
    pub fn preview_build(log: String) -> Self {
        let mut out = Self::default();
        out.show = true;
        out.tab = 0;
        out.data = log;
        out.result = json!({"error": "Build failed"});
        out.build.update(&out.result, "blink.ino", &out.data);
        out.preview = true;
        out
    }
    /// Whether Escape leaves the message field or removes a measurement instead of stopping the run.
    pub fn takes_escape(&self) -> bool {
        let typing = matches!(self.tab, 2 | PLOTTER) && self.composer.typing;
        let measuring = match self.tab {
            PLOTTER => self.plotter.takes_escape(),
            ANALYZER => self.analyzer.takes_escape(),
            _ => false,
        };
        self.show && (typing || measuring)
    }
    /// Returns whether the logic analyzer on screen waited for a change.
    pub fn stop_waiting(&mut self) -> bool {
        self.show && self.tab == ANALYZER && self.analyzer.stop_waiting()
    }
    pub fn open_analyzer(&mut self) {
        (self.show, self.tab) = (true, ANALYZER);
        self.analyzer.focus();
    }
    pub fn open_plotter(&mut self) {
        (self.show, self.tab) = (true, PLOTTER);
        self.plotter.focus();
    }
    /// Show the serial stream, as the plot if that is open.
    pub(crate) fn open_serial(&mut self) {
        self.show = true;
        if self.tab != PLOTTER {
            self.tab = 2;
        }
    }
    /// The plotter or the logic analyzer, below what the person should know about the run.
    fn plot(&mut self, ui: &mut Ui) {
        let notice = |ui: &mut Ui, label: &str| {
            Frame::NONE
                .inner_margin(Margin { left: 16, right: 16, top: 6, bottom: 0 })
                .show(ui, |ui| ui.add(Label::new(RichText::new(label).size(11.5).color(AMBER)).wrap()));
        };
        if !self.unmodeled.is_empty() {
            notice(ui, &self.limits());
        }
        if self.tab == ANALYZER {
            let live = self.busy();
            self.analyzer.show(ui, live);
            return;
        }
        if let Some(error) = self.physical.as_ref().and_then(|physical| physical.tx_error.as_ref()) {
            notice(ui, error);
        }
        let offline = matches!(self.destination, Destination::Board(_)) && !self.physical_active();
        self.connect_requested |= self.plotter.show(ui, offline);
    }
    pub fn inspector(&mut self, ui: &mut Ui, stale: bool) {
        if stale {
            ui.label("Previous snapshot");
        }
        trace(ui, &self.result["measurement"], &mut self.zoom);
    }
    pub fn output(&mut self, ui: &mut Ui, stale: bool, wiring: bool) {
        self.output_with(ui, stale, wiring, false, None, |_| {});
    }
    pub fn output_with(
        &mut self,
        ui: &mut Ui,
        stale: bool,
        wiring: bool,
        suppress_busy: bool,
        mut circuit: Option<CircuitTab>,
        top_banner: impl FnOnce(&mut Ui),
    ) {
        if self.tab == CIRCUIT && circuit.is_none() {
            self.tab = 0;
        }
        ui.set_min_size(ui.max_rect().size());
        let r = ui.max_rect();
        let (border, area) = r.split_top_bottom_at_y(r.top() + 2.);
        ui.painter().rect_filled(border, 0., BORDER);
        let mut inner = pane(ui, area, "console");
        let ui = &mut inner;
        let measured = self.result["measurement"].is_object();
        let analyzer = self.analyzer.available();
        let measured_pin =
            if self.result["measurement"]["pin"] == "GPIO13" { "GPIO13 trace" } else { "D13 trace" };
        let problems = circuit.as_ref().and_then(|circuit| circuit.problems);
        let tabs: Vec<_> = [
            (0, "Build output", "Build", true),
            (2, "Serial monitor", "Serial", true),
            (PLOTTER, "Plotter", "Plot", true),
            (CIRCUIT, "Circuit", "Circuit", circuit.is_some()),
            (1, measured_pin, "Trace", measured),
            (ANALYZER, "Logic analyzer", "Logic", analyzer),
        ]
        .into_iter()
        .filter(|(.., shown)| *shown)
        .map(|(id, full, short, _)| {
            // The number of problems stands behind the name.
            let count = problems.filter(|_| id == CIRCUIT).map(|(count, _)| count.to_string().len());
            let letters = full.chars().count() + count.unwrap_or_default();
            (id, full, short, 35.5 + 7.8 * letters as f32 + if count.is_some() { 10. } else { 0. })
        })
        .collect();
        let full: f32 = tabs.iter().map(|(.., width)| width).sum();
        // Short names leave the tools of the Circuit tab beside the tabs, not on a line of their own.
        let tools = if circuit.is_some() { CIRCUIT_TOOLS } else { 0. };
        let compact = area.width() < (full + tools).max(360.);
        let mut left = 0.;
        for &(id, full, short, width) in &tabs {
            let width = if compact { (area.width() / tabs.len() as f32).min(89.) } else { width };
            if tab(ui, left, if compact { short } else { full }, width, self.tab == id).clicked() {
                self.tab = id;
                match id {
                    PLOTTER => self.plotter.focus(),
                    ANALYZER => self.analyzer.focus(),
                    _ => {}
                }
            }
            if id == CIRCUIT
                && let Some((count, color)) = problems
            {
                let at = pos2(area.left() + left + 80., area.top() + 20.5);
                let p = ui.painter().with_clip_rect(area.with_max_x(area.left() + left + width));
                text(&p, at, Align2::LEFT_CENTER, &count.to_string(), 13., color);
            }
            left += width;
        }
        let controls_need = if self.tab == 0 {
            264.
        } else if self.tab == CIRCUIT {
            CIRCUIT_TOOLS
        } else if self.tab == PLOTTER {
            plotter::Plotter::CONTROLS + 18.
        } else if self.tab == ANALYZER {
            analyzer::Analyzer::CONTROLS + 18.
        } else if self.physical.is_some() {
            460.
        } else if matches!(self.destination, Destination::Board(_)) {
            410.
        } else {
            320.
        };
        let has_controls = matches!(self.tab, 0 | 2 | CIRCUIT)
            || self.tab == PLOTTER && !self.plotter.is_empty()
            || self.tab == ANALYZER && analyzer;
        let second_line = has_controls && area.width() - left < controls_need;
        if has_controls {
            let (ctrl_left, top, h) =
                if second_line { (8., area.top() + 39., 32.) } else { (left + 6., area.top(), 39.) };
            if second_line {
                let bar = Rect::from_min_max(pos2(area.left(), top), pos2(area.right(), top + h));
                ui.painter().rect_filled(bar, 0., rgb(0x18191b));
                ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, SEP);
            }
            let controls =
                Rect::from_min_max(pos2(area.left() + ctrl_left, top), pos2(area.right() - 12., top + h));
            if let Some(circuit) = circuit.as_mut().filter(|_| self.tab == CIRCUIT) {
                (circuit.draw)(&mut pane(ui, controls, "circuit-controls"), Place::Tools);
            } else if self.tab == 0 {
                self.build.controls(&mut pane(ui, controls, "build-controls"));
            } else if self.tab == PLOTTER {
                let live = self.busy() || self.physical_active();
                self.plotter.controls(&mut pane(ui, controls, "plotter-controls"), live);
            } else if self.tab == ANALYZER {
                let live = self.busy();
                self.analyzer.controls(&mut pane(ui, controls, "analyzer-controls"), live);
            } else {
                self.serial_controls(&mut pane(ui, controls, "serial-controls"));
            }
        }
        let mut rect = Rect::from_min_max(r.min + vec2(0., if second_line { 73. } else { 41. }), r.max);
        if matches!(self.tab, 2 | PLOTTER) {
            let (above, line) = rect.split_top_bottom_at_y((rect.bottom() - COMPOSER).max(rect.top()));
            self.composer(&mut pane(ui, line, "composer"));
            rect = above;
        }
        if matches!(self.tab, PLOTTER | ANALYZER) {
            ui.painter().rect_filled(rect, 0., PAPER);
            self.plot(&mut pane(ui, rect, "plotter"));
            return;
        }
        ui.painter().rect_filled(rect, 0., rgb(0x161719));
        if let Some(circuit) = circuit.as_mut().filter(|_| self.tab == CIRCUIT) {
            (circuit.draw)(&mut pane(ui, rect, "circuit"), Place::Body);
            return;
        }
        let mut inside = rect.shrink2(vec2(16., if self.tab >= 2 { 7. } else { 12. }));
        if self.tab == 2 {
            // The message line follows at once.
            inside.max.y = rect.bottom();
        }
        let mut body = pane(ui, inside, "output-body");
        if wiring && self.tab == 0 {
            scroll_style(&mut body);
        }
        let ui = &mut body;
        if !self.unmodeled.is_empty() {
            ui.add(Label::new(RichText::new(self.limits()).size(11.5).color(AMBER)).wrap());
        }
        match self.tab {
            1 => trace(ui, &self.result["measurement"], &mut self.zoom),
            2 => self.serial(ui, wiring),
            _ => {
                let busy = self.busy();
                let progress = self.build_progress();
                let preview = self.preview;
                let sketch_name = self.source.as_ref().map(|(p, _)| p.main()).unwrap_or_default();
                let mut cancel = false;
                self.build.show(
                    ui,
                    busy,
                    progress,
                    suppress_busy,
                    stale,
                    wiring,
                    preview,
                    &sketch_name,
                    top_banner,
                    &mut self.jump,
                    &mut cancel,
                );
                if cancel {
                    self.cancel();
                }
            }
        }
    }
}
fn trace(ui: &mut Ui, m: &Value, zoom: &mut bool) {
    let Some(events) = m["events"].as_array() else {
        ui.weak("Run a D13 check or replay a saved trace.");
        return;
    };
    let compact = ui.available_width() < 275.;
    let summary = |ui: &mut Ui| {
        let pin = if m["pin"] == "GPIO13" { "GPIO13" } else { "D13" };
        let verdict = m["verdict"].as_str().unwrap_or("unscored");
        let reason = m["reason"].as_str().unwrap_or_default().replace('_', " ");
        let color = if verdict == "pass" { TEAL } else { Color32::LIGHT_RED };
        let title = format!("{pin}  ·  {}", verdict.to_uppercase());
        if compact && verdict == "pass" {
            ui.colored_label(color, title).on_hover_text(reason);
        } else {
            ui.colored_label(color, format!("{title}  ·  {reason}"));
        }
        ui.weak(m["backend"].as_str().unwrap_or_default());
        if m["omitted"] != 0 || m["truncated"] == true {
            ui.colored_label(AMBER, format!("Incomplete · {} events omitted", m["omitted"].as_u64().unwrap_or(0)));
        }
        ui.checkbox(zoom, "Measured interval");
    };
    if compact {
        ui.vertical(summary);
    } else {
        ui.horizontal_wrapped(summary);
    }
    let esp = m["pin"] == "GPIO13";
    if esp {
        ui.label(format!(
            "Experimental GPIO output and enable registers only. No pin routing. UART0 bytes omitted: {}",
            m["uart_omitted"]
        ));
    }
    if m["uart_port"] == "Serial1" {
        ui.label("D13 is PC7. Serial replay captures Serial1 (UART1). USB Serial is unavailable.");
    }
    let unit = if esp { "ticks" } else { "cycles" };
    let interval = &m["measured"];
    if let Some(hz) = m["clock_hz"].as_u64().filter(|&v| v > 0) {
        if let (Some(period), Some(high)) =
            (interval["period_cycles"].as_u64().filter(|&v| v > 0), interval["high_cycles"].as_u64())
        {
            ui.label(format!(
                "{:.3} Hz · {:.2}% duty",
                hz as f64 / period as f64,
                100. * high as f64 / period as f64
            ))
            .on_hover_text(format!("Period {period} {unit} · HIGH {high} {unit} · Clock {hz} Hz"));
        } else {
            ui.label(format!("Clock {hz} Hz"));
        }
    }
    if let Some(t) = m["first_violation_cycle"].as_u64() {
        ui.colored_label(Color32::LIGHT_RED, format!("First violation at {t} {unit}"));
    }
    let (r, p) =
        ui.allocate_painter(vec2(ui.available_width(), ui.available_height().clamp(36., 128.)), Sense::hover());
    let first = events.first().and_then(|e| e["cycle"].as_u64()).unwrap_or_default();
    let last = if m["omitted"] == 0 {
        m["end_exclusive"].as_u64()
    } else {
        events.last().and_then(|e| e["cycle"].as_u64())
    }
    .unwrap_or_default();
    let (lo, hi) = if *zoom {
        (interval["rise"].as_u64().unwrap_or(first), interval["next_rise"].as_u64().unwrap_or(last))
    } else {
        (first, last)
    };
    let x =
        |v: u64| r.rect.left() + r.rect.width() * (v as f32 - lo as f32) / (hi.saturating_sub(lo).max(1) as f32);
    let mut prev = None;
    for e in events {
        let Some(c) = e["cycle"].as_u64() else {
            continue;
        };
        let pt = pos2(x(c), if e["high"] == true { r.rect.top() + 7. } else { r.rect.bottom() - 7. });
        if let Some(old) = prev {
            p.add(Shape::line(vec![old, pos2(pt.x, old.y), pt], Stroke::new(2_f32, TEAL)));
        }
        prev = Some(pt);
    }
    if let Some(end) = prev {
        p.line_segment([end, pos2(x(last), end.y)], Stroke::new(2_f32, TEAL));
    }
    if let Some(c) = m["first_violation_cycle"].as_u64() {
        p.vline(x(c), r.rect.y_range(), Stroke::new(2_f32, Color32::LIGHT_RED));
    }
    let bounds = r.rect;
    r.on_hover_ui(|ui| {
        if let Some(pt) = ui.input(|i| i.pointer.hover_pos()) {
            ui.label(format!(
                "Cycle {}",
                lo + ((pt.x - bounds.left()) / bounds.width() * hi.saturating_sub(lo) as f32) as u64
            ));
        }
    });
}

#[test]
fn simulated_contact_commands() {
    let mut contacts = Contacts::default();
    let momentary = json!({"pin":2,"toggle":false});
    let toggle = json!({"pin":3,"toggle":true});
    contacts.press(&toggle, false);
    contacts.press(&momentary, false);
    assert_eq!(contacts.command(), 48);
    contacts.release();
    assert_eq!(contacts.command(), 32);
    contacts.press(&momentary, true);
    contacts.release();
    contacts.paused = true;
    assert_eq!(contacts.command(), 50);
    contacts.press(&toggle, false);
    contacts.press(&momentary, true);
    assert_eq!(contacts.command(), 2);
    contacts.restart = true;
    assert_eq!(contacts.command(), 1);
}

#[test]
fn contacts_know_whether_they_were_moved() {
    let info = json!({"interactive":{"inputs":{"a":{"pin":4,"closed":true}},"adc":{"controls":{}},"devices":{}}});
    let mut contacts = Contacts::default();
    contacts.place(&info);
    assert!(contacts.closed(4) && !contacts.moved());
    contacts.press(&json!({"pin":5}), false);
    assert!(contacts.moved());
    contacts.release();
    assert!(!contacts.moved());
    contacts.press_adc("pot", false);
    assert!(contacts.moved());
}

#[test]
fn high_and_uart_pins_do_not_overlap_panel_controls() {
    let mut contacts = Contacts::default();
    for pin in [0, 1, 69] {
        contacts.press(&json!({"pin":pin,"toggle":true}), false);
        assert!(contacts.closed(pin));
    }
    assert_eq!(contacts.command(), (1u128 << 71) | 12);
    contacts.paused = true;
    assert_eq!(contacts.command(), (1u128 << 71) | 14);
    contacts.stop = true;
    assert_eq!(contacts.command(), 1);
}

#[test]
fn only_a_failure_opens_the_closed_output() {
    let mut monitor = Monitor::initial(true);
    for (cancelled, result, opens) in [
        (false, json!({"measurement":{}}), false),
        (true, json!({"error":"cancelled"}), false),
        (false, json!({"error":"Build failed"}), true),
    ] {
        (monitor.show, monitor.cancelled) = (false, cancelled);
        monitor.finish(result);
        assert_eq!(monitor.show, opens, "{}", monitor.data);
    }
}
