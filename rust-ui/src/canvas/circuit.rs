//! The Circuit tab below the wiring: what every pin and part takes, calculated without a sketch.
//! It looks at the open project alone, and drops results as soon as the wiring changes.
use super::review::REMOVED;
use super::*;
use embedded_lab::desktop::analog::{Bench, Change, Check, Drive, Problem, Setting, Severity, Values, drives};
use std::sync::mpsc::{self, Receiver, TryRecvError};

mod plot;
mod table;

type Settings = BTreeMap<String, Setting>;
type Answer<T> = std::result::Result<T, String>;

/// A calculation away from the UI thread, one at a time.
struct Job<T> {
    running: Option<(u64, Receiver<Answer<T>>)>,
    /// Counts what has to be calculated. An older result is of no use.
    wanted: u64,
    done: Option<u64>,
    /// Stays until the next one is there, so that nothing flickers.
    result: Option<Answer<T>>,
}

impl<T> Default for Job<T> {
    fn default() -> Self {
        Self { running: None, wanted: 0, done: None, result: None }
    }
}

impl<T: Send + 'static> Job<T> {
    fn restart(&mut self) {
        self.wanted += 1;
    }

    /// Whether the result belongs to the circuit as it is now.
    fn fresh(&self) -> bool {
        self.done == Some(self.wanted)
    }

    fn value(&self) -> Option<&T> {
        self.result.as_ref()?.as_ref().ok()
    }

    /// Takes a finished result and starts the next calculation. Tells if there is a new result.
    fn poll<W>(&mut self, ctx: &Context, work: impl FnOnce() -> W) -> bool
    where
        W: FnOnce() -> Answer<T> + Send + 'static,
    {
        let mut arrived = false;
        if let Some((number, receiver)) = &self.running {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    Err("The calculation stopped. Change the circuit to retry.".into())
                }
            };
            if *number == self.wanted {
                (self.result, self.done) = (Some(result), Some(self.wanted));
                arrived = true;
            }
            self.running = None;
        }
        if !self.fresh() {
            let (send, receiver) = mpsc::channel();
            let (work, ctx) = (work(), ctx.clone());
            let worker = std::thread::Builder::new().name("siflux-circuit".into()).spawn(move || {
                let _ = send.send(work());
                ctx.request_repaint();
            });
            match worker {
                Ok(_) => self.running = Some((self.wanted, receiver)),
                Err(e) => (self.result, self.done) = (Some(Err(e.to_string())), Some(self.wanted)),
            }
        }
        arrived
    }
}

/// Where the tab draws: its tools beside the tabs, or everything below.
pub enum Place {
    Tools,
    Body,
}

#[derive(Default)]
pub(super) struct Circuit {
    /// States that differ from the usual ones: outputs HIGH, and parts as they start.
    chosen: Settings,
    values: Job<Values>,
    check: Job<Check>,
    /// The tab is in view, so the drawing shows these states and marks problems.
    pub open: bool,
    /// The row of a pin, a part or one color of it.
    picked: Option<String>,
    hovered: Option<String>,
    /// Scroll to the row of what was just selected in the drawing.
    reveal: bool,
    over_time: bool,
    plot: plot::Plot,
}

/// `D3` for `uno.D3`, and words for the pins together.
fn title(subject: &str) -> &str {
    if subject == "uno" { "All pins" } else { subject.strip_prefix("uno.").unwrap_or(subject) }
}

/// The part of a row, or None for the board and its pins.
fn part_of(subject: &str) -> Option<&str> {
    let id = subject.split_once('.').map_or(subject, |(id, _)| id);
    (id != "uno").then_some(id)
}

fn color(severity: Severity) -> Color32 {
    match severity {
        Severity::Error => REMOVED,
        Severity::Warning => AMBER,
        Severity::Note => MUTED,
    }
}

/// What a calculation depends on. Positions and visible pins do not matter.
pub(super) fn same_circuit(a: &Value, b: &Value) -> bool {
    ["parts", "properties", "controls", "wires", "esp_adc"].iter().all(|field| a[field] == b[field])
}

fn is_output(setting: Option<&Setting>) -> bool {
    matches!(setting, Some(Setting::Drive(Drive::Low | Drive::High)))
}

impl Circuit {
    /// The wiring or a value is different now.
    pub fn changed(&mut self) {
        self.values.restart();
        self.check.restart();
        self.hovered = None;
    }

    fn calculate(&mut self, ctx: &Context, graph: &Value) {
        let work = || (graph.to_string(), self.chosen.clone());
        self.check.poll(ctx, || {
            let (graph, chosen) = work();
            move || {
                let bench = Bench::new(graph.as_bytes())?;
                bench.check(&bench.fitting(chosen))
            }
        });
        let arrived = self.values.poll(ctx, || {
            let (graph, chosen) = work();
            move || {
                let bench = Bench::new(graph.as_bytes())?;
                bench.values(&bench.fitting(chosen))
            }
        });
        if arrived {
            if let Some(values) = self.values.value() {
                // An edit can take away a pin or change what a part can do.
                self.chosen.retain(|key, setting| values.states.get(key) == Some(setting));
            }
            self.plot.restart();
        }
        if self.open
            && self.over_time
            && self.values.fresh()
            && let Some(values) = self.values.value()
        {
            self.plot.calculate(ctx, graph, &values.states);
        }
    }

    /// Something was selected in the drawing, so its row takes the place of the one before.
    pub fn select(&mut self) {
        self.picked = None;
        self.reveal = true;
    }

    /// The same for a pin. Terminals of parts have no row of their own.
    pub fn show_pin(&mut self, pin: &str) {
        self.picked = Some(part_of(pin).unwrap_or(pin).to_owned());
        self.reveal = true;
    }

    fn choose(&mut self, key: &str, setting: Setting) {
        let old = self.chosen.insert(key.to_owned(), setting);
        let usual = self.values.value().and_then(|values| values.states.get(key));
        let was_output = is_output(old.as_ref().or(usual));
        self.values.restart();
        // All states are tried anyway. Only another use of a pin makes a difference.
        if matches!(setting, Setting::Drive(_)) && !(was_output && is_output(Some(&setting))) {
            self.check.restart();
        }
    }

    /// Errors and warnings over all states, and the color of the worst.
    pub fn problems(&self) -> Option<(usize, Color32)> {
        let found = &self.check.value()?.findings;
        let count = found.iter().filter(|finding| finding.severity > Severity::Note).count();
        (count > 0).then(|| (count, color(found[0].severity)))
    }

    /// How a part looks in the calculated state.
    pub fn state(&self, id: &str, component: &Value) -> Option<symbol::State> {
        let values = self.values.value().filter(|_| self.open)?;
        let mut state = symbol::State::default();
        match values.states.get(id) {
            Some(Setting::Closed(on)) => state.lit = *on,
            Some(Setting::Level(level)) => {
                state.setting = Level::of(component).map(|range| range.share(*level));
            }
            _ => (),
        }
        let active = |name: &str| {
            let amps = if self.over_time { self.plot.amps(name) } else { values.amps.get(name).copied() };
            amps.is_some_and(|amps| embedded_lab::desktop::part_active(component, amps))
        };
        let blown = if self.over_time {
            self.plot.blown(id)
        } else {
            values.findings.iter().any(|finding| finding.problem == Problem::FuseOpens && finding.subject == id)
        };
        state.lit |= active(id) || blown;
        state.colors = ["R", "G", "B"].map(|color| active(&format!("{id}.{color}")));
        Some(state)
    }

    /// Whether the row of this pin or part is under the pointer, or selected. The drawing marks
    /// selected parts already.
    fn marked(&self, name: &str) -> bool {
        self.hovered.as_deref().is_some_and(|row| row == name || part_of(row) == Some(name))
            || self.picked.as_deref().is_some_and(|row| row == name && part_of(row).is_none())
    }

    /// The frame of a part or a board pin in the drawing: its color, and whether it is in focus.
    pub fn frame(&self, name: &str) -> Option<(Color32, bool)> {
        if !self.open {
            return None;
        }
        let focus = self.marked(name);
        let found = self.check.value().into_iter().flat_map(|check| &check.findings);
        let worst = found
            .filter(|finding| finding.severity > Severity::Note)
            .filter(|finding| finding.subject == name || part_of(&finding.subject) == Some(name))
            .map(|finding| finding.severity)
            .max();
        match worst {
            Some(severity) => Some((color(severity), focus)),
            None => focus.then_some((rgb(0x8da8ba), true)),
        }
    }
}

impl Canvas {
    /// Whether this project has a circuit to calculate.
    pub fn has_circuit(&self) -> bool {
        self.info["graph"]["version"] == 2
    }

    /// Keeps the Circuit tab up to date. `open` means that it is in view.
    pub fn calculate(&mut self, ctx: &Context, open: bool) {
        self.circuit.open = open && self.has_circuit();
        if self.has_circuit() {
            self.circuit.calculate(ctx, &self.info["graph"]);
        }
    }

    /// The bottom panel is closed, so nothing marks the drawing or keeps its values up to date.
    pub fn hide_circuit(&mut self) {
        self.circuit.open = false;
    }

    /// How many errors and warnings the circuit has over all its states, and the color of the worst.
    pub fn problems(&self) -> Option<(usize, Color32)> {
        self.circuit.problems()
    }

    /// Draws the Circuit tab. Returns what to ask the assistant, if the person wants to.
    pub fn circuit_tab(
        &mut self,
        ui: &mut Ui,
        place: Place,
        g: &mut Value,
        locked: bool,
        ask: bool,
    ) -> Option<String> {
        match place {
            Place::Tools => {
                self.circuit_tools(ui);
                None
            }
            Place::Body => {
                ui.spacing_mut().item_spacing.y = 3.;
                self.circuit_states(ui, locked);
                if self.circuit.over_time {
                    self.circuit.plot.show(ui, &self.info);
                    None
                } else {
                    self.circuit_table(ui, g, locked, ask)
                }
            }
        }
    }

    fn circuit_tools(&mut self, ui: &mut Ui) {
        let circuit = &mut self.circuit;
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for (over_time, name, tip) in [
                (false, "Values", "Every pin and part, closest to its limit first"),
                (true, "Over time", "Voltages and currents after power-on or during a pulse"),
            ] {
                if ui.selectable_label(circuit.over_time == over_time, name).on_hover_text(tip).clicked() {
                    circuit.over_time = over_time;
                    circuit.hovered = None;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (long, short, tip) = circuit.note();
                let font = FontId::monospace(11.5);
                let width = ui.painter().layout_no_wrap(long.clone(), font.clone(), MUTED).size().x;
                let shown = if width <= ui.available_width() { long } else { short.to_owned() };
                ui.add(Label::new(RichText::new(shown).font(font).color(MUTED)).truncate()).on_hover_text(tip);
            });
        });
    }

    /// The states that the values are for, in one line.
    fn circuit_states(&mut self, ui: &mut Ui, locked: bool) {
        let Some(values) = self.circuit.values.value() else { return };
        let mut states: Vec<(String, Setting)> =
            values.states.iter().map(|(key, setting)| (key.clone(), *setting)).collect();
        if states.is_empty() {
            return;
        }
        // Pins first, by number.
        states.sort_by_key(|(key, _)| {
            let digits: String = key.chars().filter(char::is_ascii_digit).collect();
            (
                !key.starts_with("uno."),
                title(key).trim_end_matches(|c: char| c.is_ascii_digit()).to_owned(),
                digits.parse::<u32>().ok(),
            )
        });
        let board = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
        let mut change = None;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::hover());
        let mut bar = pane(ui, area, "circuit-states");
        for font in bar.style_mut().text_styles.values_mut() {
            font.size = 12.;
        }
        bar.spacing_mut().item_spacing.x = 5.;
        bar.spacing_mut().button_padding.x = 5.;
        bar.spacing_mut().slider_width = 78.;
        // The track of a slider.
        bar.visuals_mut().widgets.inactive.bg_fill = rgb(0x45474b);
        ScrollArea::horizontal().id_salt("circuit-states").show(&mut bar, |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    for (key, setting) in &states {
                        // The chosen state follows the hand at once, before the values arrive.
                        let setting = *self.circuit.chosen.get(key).unwrap_or(setting);
                        let new = match setting {
                            Setting::Drive(drive) => {
                                ui.monospace(title(key));
                                let pulse = self.circuit.over_time.then_some(&mut self.circuit.plot);
                                drive_menu(ui, board, key, drive, pulse).map(Setting::Drive)
                            }
                            Setting::Closed(on) => {
                                ui.monospace(key);
                                let kind = self.info["components"][key]["kind"].as_str().unwrap_or_default();
                                let mut chosen = None;
                                ui.scope(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.;
                                    for (value, name) in [false, true].into_iter().zip(control::states(kind)) {
                                        if ui.selectable_label(on == value, name).clicked() && on != value {
                                            chosen = Some(Setting::Closed(value));
                                        }
                                    }
                                });
                                chosen
                            }
                            Setting::Level(mut level) => {
                                let Some(range) = Level::of(&self.info["components"][key]) else { continue };
                                let tip = if range.name == "Wiper" { "Wiper, from 1 to 2" } else { range.name };
                                ui.monospace(key).on_hover_text(tip);
                                let slider = Slider::new(&mut level, range.min.into()..=range.max.into())
                                    .step_by(1.)
                                    .show_value(false);
                                let moved = ui.add(slider).on_hover_text(tip).changed();
                                ui.monospace(range.text(level));
                                moved.then_some(Setting::Level(level))
                            }
                        };
                        if let Some(new) = new {
                            change = Some((key.clone(), new));
                        }
                        ui.add_space(5.);
                    }
                });
            });
        });
        if let Some((key, setting)) = change {
            self.circuit.choose(&key, setting);
        }
    }

    /// Selects what a row stands for in the drawing too.
    fn pick(&mut self, subject: &str) {
        let parts = part_of(subject).filter(|id| self.diagram.parts.contains_key(*id));
        self.select(parts.map(str::to_owned).into_iter().collect());
        self.circuit.picked = Some(subject.to_owned());
        self.circuit.reveal = false;
    }

    fn repair(&mut self, g: &mut Value, change: Change) {
        match change {
            Change::Ohms { part, ohms } => self.edit(g, |_, next| {
                next["properties"][&part] = json!({"ohms":ohms});
            }),
            Change::Wire { from, to } => self.edit(g, |_, next| wire(next, &from, &to)),
            Change::Drive { pin, drive } => self.circuit.choose(&pin, Setting::Drive(drive)),
        }
    }
}

/// The use of a pin. In a plot it can pulse as well.
fn drive_menu(ui: &mut Ui, board: &str, pin: &str, drive: Drive, plot: Option<&mut plot::Plot>) -> Option<Drive> {
    let name = |drive: Drive| match drive {
        Drive::Low => "LOW",
        Drive::High => "HIGH",
        Drive::Floating => "Input",
        Drive::PullUp => "Pull-up",
        Drive::PullDown => "Pull-down",
        Drive::Pulse => "Pulse",
    };
    let options = drives(board, pin);
    let pulses = plot.as_ref().is_some_and(|plot| plot.pulses.contains(pin));
    let shown = if pulses { Drive::Pulse } else { drive };
    let mut chosen = None;
    ComboBox::from_id_salt(("drive", pin)).width(74.).selected_text(name(shown)).show_ui(ui, |ui| {
        let pulse = (plot.is_some() && options.contains(&Drive::High)).then_some(Drive::Pulse);
        for option in options.iter().copied().chain(pulse) {
            if ui.selectable_label(option == shown, name(option)).clicked() {
                chosen = Some(option);
            }
        }
    });
    let chosen = chosen.filter(|chosen| *chosen != shown)?;
    if let Some(plot) = plot {
        plot.set_pulse(pin, chosen == Drive::Pulse);
    }
    (chosen != Drive::Pulse && chosen != drive).then_some(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Polls until nothing is left to calculate.
    fn finish<T: Send + 'static>(job: &mut Job<T>, work: impl Fn() -> Answer<T> + Send + Clone + 'static) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !job.fresh() {
            assert!(std::time::Instant::now() < until);
            job.poll(&Context::default(), || work.clone());
            std::thread::yield_now();
        }
    }

    #[test]
    fn old_results_are_dropped_and_failures_are_told() {
        let mut job = Job::default();
        assert!(!job.fresh() && job.value().is_none());
        let (send, receiver) = mpsc::channel::<u8>();
        assert!(!job.poll(&Context::default(), || move || Ok(receiver.recv().unwrap())));
        // The circuit changes while the first calculation still runs.
        job.restart();
        send.send(1).unwrap();
        finish(&mut job, || Ok(2));
        assert_eq!(job.value(), Some(&2));
        // An old value stays in view until the next one is there.
        job.restart();
        assert!(job.value() == Some(&2) && !job.fresh());
        finish(&mut job, || Err("It went wrong.".into()));
        assert_eq!(job.result, Some(Err("It went wrong.".into())));
        job.restart();
        finish(&mut job, || panic!("on purpose"));
        assert!(job.result.as_ref().unwrap().as_ref().unwrap_err().contains("stopped"));
    }

    #[test]
    fn only_what_matters_starts_a_new_calculation() {
        let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","s":"Switch"},"layout":{"uno":[0,0],"s":[300,0]},
            "wires":[["uno.D2","s.A"],["s.B","uno.GND"]]});
        let mut canvas = Canvas::load(&graph).unwrap();
        let mut g = canvas.info["graph"].clone();
        let wanted = |canvas: &Canvas| (canvas.circuit.values.wanted, canvas.circuit.check.wanted);
        canvas.edit(&mut g, |_, next| next["layout"]["s"] = json!([400, 40]));
        assert!(g["layout"]["s"] == json!([400, 40]) && wanted(&canvas) == (0, 0));
        canvas.edit(&mut g, |_, next| next["wires"] = json!([]));
        assert_eq!(wanted(&canvas), (1, 1));
        canvas.execute(&mut g, Command::Undo);
        assert_eq!(wanted(&canvas), (2, 2));
        // All states of a part are tried anyway. A pin that becomes an output is another matter.
        canvas.circuit.choose("s", Setting::Closed(true));
        assert_eq!(wanted(&canvas), (3, 2));
        canvas.circuit.choose("uno.D2", Setting::Drive(Drive::Low));
        assert_eq!(wanted(&canvas), (4, 3));
        canvas.circuit.choose("uno.D2", Setting::Drive(Drive::High));
        assert_eq!(wanted(&canvas), (5, 3));
    }
}
