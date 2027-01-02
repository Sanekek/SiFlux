//! The Circuit tab below the wiring: what every pin and part takes, calculated without a sketch.
//! It looks at the open project alone, and drops results as soon as the wiring changes.
use super::review::REMOVED;
use super::*;
use embedded_lab::desktop::analog::{Bench, Change, Check, Drive, Problem, Setting, Severity, Values, drives};
use std::sync::mpsc::{self, Receiver, TryRecvError};

mod plot;
mod rows;
mod switch;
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
    /// Everything in the row under the pointer.
    hovered: Vec<String>,
    /// Scroll to the row of what was just selected in the drawing.
    reveal: bool,
    over_time: bool,
    plot: plot::Plot,
}

/// `D3` for `uno.D3`, or what the board prints there, and words for the pins together.
fn title<'a>(info: &'a Value, subject: &'a str) -> &'a str {
    if subject == "uno" {
        return "All pins";
    }
    subject.strip_prefix("uno.").map_or(subject, |label| printed(info, label))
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
        self.hovered.clear();
    }

    /// Polls background electrical analysis. Returns true when a fresh `Check` result just arrived.
    fn calculate(&mut self, ctx: &Context, graph: &Value) -> bool {
        let work = || (graph.to_string(), self.chosen.clone());
        let check_arrived = self.check.poll(ctx, || {
            let (graph, chosen) = work();
            move || {
                let bench = Bench::new(graph.as_bytes())?;
                bench.check(&bench.fitting(chosen))
            }
        });
        if self.open {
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
            if self.over_time
                && self.values.fresh()
                && let Some(values) = self.values.value()
            {
                self.plot.calculate(ctx, graph, &values.states);
            }
        }
        check_arrived
    }

    pub fn fresh_check(&self) -> Option<&Check> {
        self.check.fresh().then(|| self.check.value()).flatten()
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
        if matches!(setting, Setting::Drive(_)) && self.over_time {
            let pulse = setting == Setting::Drive(Drive::Pulse);
            self.plot.set_pulse(key, pulse);
            // The table keeps the state from before the pulse.
            if pulse {
                return;
            }
        }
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
        self.hovered.iter().any(|row| row == name || part_of(row) == Some(name))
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

    /// Keeps electrical checks (and the Circuit tab when open) up to date.
    pub fn calculate(&mut self, ctx: &Context, open: bool) {
        self.circuit.open = open && self.has_circuit();
        if self.has_circuit() && self.circuit.calculate(ctx, &self.info["graph"]) {
            self.checks.refresh(&self.info, &self.diagram, self.circuit.fresh_check());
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
                if self.circuit.over_time {
                    self.circuit_plot(ui, g, locked);
                    None
                } else {
                    self.circuit_table(ui, g, locked, ask)
                }
            }
        }
    }

    fn circuit_tools(&mut self, ui: &mut Ui) {
        let circuit = &mut self.circuit;
        // From the right edge inwards.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            for (over_time, name, tip) in [
                (true, "Over time", "Voltages and currents after power-on or during a pulse"),
                (false, "Values", table::ABOUT),
            ] {
                if underline_tab(ui, circuit.over_time == over_time, name).on_hover_text(tip).clicked() {
                    circuit.over_time = over_time;
                    circuit.hovered.clear();
                }
            }
            if let Some((note, tip)) = circuit.note() {
                ui.add_space(4.);
                let note = RichText::new(note).font(FontId::monospace(11.5)).color(MUTED);
                ui.add(Label::new(note).truncate()).on_hover_text(tip);
            }
        });
    }

    /// The plot, with a switch for each pin and part beside it. In a narrow panel they are above it.
    fn circuit_plot(&mut self, ui: &mut Ui, g: &mut Value, locked: bool) {
        let area = ui.max_rect();
        let (switches, plot) = if area.width() >= 480. {
            area.split_left_right_at_x(area.left() + (area.width() * 0.4).min(300.))
        } else {
            area.split_top_bottom_at_y(area.top() + (area.height() * 0.4).min(80.))
        };
        self.circuit_switches(&mut pane(ui, switches, "circuit-switches"), g, locked);
        if plot.left() > area.left() {
            ui.painter().vline(plot.left(), area.y_range(), SEP);
        } else {
            ui.painter().hline(area.x_range(), plot.top(), SEP);
        }
        let mut inner = pane(ui, plot.shrink2(vec2(10., 6.)), "circuit-plot");
        inner.spacing_mut().item_spacing.y = 3.;
        self.circuit.plot.show(&mut inner, &self.info);
    }

    /// Selects a row and its part in the drawing, or nothing.
    fn pick(&mut self, row: Option<(String, Option<String>)>) {
        let part = row.as_ref().and_then(|(_, part)| part_of(part.as_deref()?));
        let part = part.filter(|id| self.diagram.parts.contains_key(*id)).map(str::to_owned);
        self.select(part.into_iter().collect());
        self.circuit.picked = row.map(|(key, _)| key);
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
