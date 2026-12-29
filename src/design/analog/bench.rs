//! Steady voltages and currents of a circuit that may still be unfinished, and a check of every
//! state it can reach. Supply rails hold their voltage whatever happens, so the parts between them
//! form independent blocks. Each block is solved on its own, and one that fails spoils no other.
//!
//! Submodules: `block` (per-block solver), `check` (full-circuit survey), `load` and `repair`.
use super::super::proposal::property;
use super::limits::{self, Limit};
use super::lines::{Line, lines};
use super::roles::{Role, roles};
use super::*;

mod block;
mod check;
mod load;
mod repair;
use check::{Survey, sort};
pub use load::Load;
use load::{Loads, Peak, raise};

/// How many states of one block are tried before only the telling ones are.
const EVERY_STATE: usize = 1024;
/// More than any part here survives, as in the check of relay loads.
const SHORT_AMPS: f64 = 10.;
/// Voltages this close to a limit are rounding.
const VOLT_MARGIN: f64 = 1e-3;
const BUDGET: Duration = Duration::from_secs(3);

type Settings = BTreeMap<String, Setting>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The circuit is unfinished here.
    Note,
    /// Above what is recommended.
    Warning,
    /// Above a maximum, or impossible to solve.
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Unwired,
    /// Nothing sets the voltage of an input.
    Floating,
    /// The pin decides how the board starts, and has the wrong level then.
    Start,
    Short,
    /// Two sources hold the same points, or the solver found no answer.
    Unsolved,
    PinCurrent,
    PinVoltage,
    ChipCurrent,
    SupplyCurrent,
    PartCurrent,
    PartPower,
    ReverseVoltage,
    /// Outside the supply voltage that a part works with.
    PartVoltage,
    FuseOpens,
}

/// A repair. It was tried in every state of its group of parts and causes no other problem there.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// A new value for a resistor.
    Ohms { part: String, ohms: u32 },
    /// A wire that is missing.
    Wire { from: String, to: String },
    /// Another use of a pin. Only the sketch can choose it, so the circuit file stays as it is.
    Drive { pin: String, drive: Drive },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub problem: Problem,
    pub severity: Severity,
    /// A part, a pin such as `uno.D3`, or a loose terminal such as `r.1`.
    pub subject: String,
    /// In amperes, volts or watts, as `unit` says.
    pub value: Option<f64>,
    pub limit: Option<f64>,
    pub unit: &'static str,
    /// Where the limit comes from.
    pub source: &'static str,
    /// The states that matter for it. Empty if it always happens.
    pub when: Settings,
    pub text: String,
    pub fix: String,
    pub change: Option<Change>,
}

/// Pins that share a voltage.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Net {
    pub pins: Vec<String>,
    /// None if nothing sets it, or if its block has no answer.
    pub volts: Option<f64>,
    /// The pin that counts as 0 V where board GND is out of reach.
    pub zero: Option<String>,
}

/// A circuit in one state.
#[derive(Clone, Debug, Serialize)]
pub struct Values {
    /// The wiring these values belong to, as `connectivity_sha256` of its description.
    pub identity: String,
    pub nets: Vec<Net>,
    /// Current through each part from its first to its second terminal, and out of each board pin.
    pub amps: BTreeMap<String, f64>,
    /// The state of every pin and part that has one, chosen or assumed.
    pub states: Settings,
    /// What every pin and part takes in this state, closest to its limit first.
    pub loads: Vec<Load>,
    pub findings: Vec<Finding>,
}

/// A circuit in all its states.
#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub identity: String,
    /// The most that every pin and part takes, closest to its limit first.
    pub loads: Vec<Load>,
    pub findings: Vec<Finding>,
    /// Every wired pin and every part, with those that belong together in one line.
    pub lines: Vec<Line>,
    /// How many states were solved.
    pub states: usize,
    /// Every combination was tried. Parts with a slider count with five positions of it.
    pub complete: bool,
}

/// Parts and nets that no other part influences.
#[derive(Clone)]
struct Block {
    graph: Design,
    /// Those of the block, after GND and the rails.
    nets: Vec<Vec<String>>,
    /// Where `nets` are among all nets.
    index: Vec<usize>,
    /// What can change, with the usual state first.
    states: Vec<(String, Vec<Setting>)>,
    /// The sketch does not run yet, and only the levels that decide how the board starts matter.
    starting: bool,
}

pub struct Bench {
    identity: String,
    graph: Design,
    /// GND first. Unwired terminals of wired parts have nets of their own.
    nets: Vec<Vec<String>>,
    blocks: Vec<Block>,
    roles: BTreeMap<String, Role>,
    /// What is wrong before anything is solved.
    unwired: Vec<Finding>,
    /// Supplies wired to each other or to GND. Nothing can be solved then.
    broken: bool,
}

struct Solved<'a> {
    /// The parts with the values that were solved, which a repair changes.
    graph: &'a Design,
    circuit: Circuit,
    sample: Sample,
    tripped: BTreeMap<String, f64>,
    /// Volts, and the node that counts as 0 V.
    volts: Vec<Option<(f64, usize)>>,
}

/// One thing that a state does wrong.
#[derive(Clone)]
struct Hit {
    severity: Severity,
    value: f64,
    limit: Option<f64>,
    unit: &'static str,
    source: &'static str,
    /// The words before "when", without a full stop.
    text: String,
    /// What a new resistor has to reach.
    target: Option<f64>,
}
/// A problem and its subject.
type Key = (Problem, String);
type Hits = BTreeMap<Key, Hit>;

/// Currents that add up over all blocks: out of pins, into pins, from 5V and from 3V3.
type Sums = [f64; 4];

/// Everything one solved state does wrong, what it takes from the supplies, and every load.
#[derive(Default)]
struct Judged {
    hits: Hits,
    sums: Sums,
    loads: Loads,
}

/// A value with its unit, such as `13.6 mA`.
pub fn quantity(value: f64, unit: &str) -> String {
    let size = value.abs();
    let (scale, prefix) = match size {
        s if s >= 1e3 => (1e-3, "k"),
        s if s >= 1. || s == 0. => (1., ""),
        s if s >= 1e-3 => (1e3, "m"),
        _ => (1e6, "µ"),
    };
    let scaled = value * scale;
    let digits = if scaled.abs() >= 100. { 0 } else { 2 - usize::from(scaled.abs() >= 10.) };
    let text = format!("{scaled:.digits$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    format!("{text} {prefix}{unit}")
}

/// The voltage of a net with a supply or GND on it.
fn rail_volts(net: &[String]) -> Option<f64> {
    net.iter().find_map(|pin| match pin.as_str() {
        "uno.GND" => Some(0.),
        "uno.5V" => Some(5.),
        "uno.3V3" => Some(3.3),
        _ => None,
    })
}

/// What is wrong with a voltage at a pin. `highest` and `beyond` are its [`limits::range`].
fn outside(kind: &str, pin: &str, volts: f64, highest: f64, beyond: &Limit) -> Option<Hit> {
    let (severity, over) = beyond.judge((volts - highest).max(-volts) - VOLT_MARGIN)?;
    Some(Hit {
        severity,
        value: volts,
        limit: Some(if volts < 0. { 0. - over } else { highest + over }),
        unit: "V",
        source: beyond.source,
        text: format!("{} gets {}", pin_name(kind, pin), quantity(volts, "V")),
        target: None,
    })
}

/// What is wrong with a voltage at a pin while the board starts.
fn wrong_start(kind: &str, pin: &str, volts: f64) -> Option<Hit> {
    let high = start_level(kind, pin.strip_prefix("uno.")?)?;
    if limits::reads_high(kind, volts) == Some(high) {
        return None;
    }
    let shown = (volts * 100.).round() / 100. + 0.;
    Some(Hit {
        severity: Severity::Warning,
        // How far it is from the right level.
        value: if high { 3.3 - volts } else { volts },
        limit: None,
        unit: "V",
        source: "ESP8266EX datasheet 7.1, section 2",
        text: format!("The board may not start with {} at {}", quantity(shown, "V"), pin_name(kind, pin)),
        target: None,
    })
}

fn unwired(subject: String, text: String, fix: String) -> Finding {
    Finding {
        problem: Problem::Unwired,
        severity: Severity::Note,
        subject,
        value: None,
        limit: None,
        unit: "",
        source: "",
        when: Settings::new(),
        text,
        fix,
        change: None,
    }
}

/// How a pin can be used in a calculation. Some have no output or no pull.
pub fn drives(board: &str, pin: &str) -> &'static [Drive] {
    use Drive::*;
    let gpio = pin.strip_prefix("uno.GPIO").and_then(|n| n.parse().ok());
    let direction = gpio.and_then(|n| esp_gpio_direction(wiring_board(board)?, n));
    if analog_only(board, pin) || direction == Some(EspGpioDirection::InputOnly) {
        &[Floating]
    } else {
        match (has_pull_up(board, pin), has_pull_down(board, pin)) {
            (true, true) => &[Low, High, Floating, PullUp, PullDown],
            (true, false) => &[Low, High, Floating, PullUp],
            (false, true) => &[Low, High, Floating, PullDown],
            (false, false) => &[Low, High, Floating],
        }
    }
}

/// How a person can set a part, if that changes a voltage. The distance only changes how long an
/// echo is.
fn control(graph: &Design, id: &str) -> Option<Start> {
    graph.control(id).filter(|_| !timed(component(&graph.parts[id]).0))
}

impl Bench {
    /// Reads a circuit file. Fails only if the file itself is wrong.
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_CIRCUIT {
            return Err(format!("Circuit exceeds {} MiB", MAX_CIRCUIT >> 20));
        }
        let mut graph: Design = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut report = graph.validate().map_err(|e| e.to_string())?;
        let mut nets: Vec<Vec<String>> =
            serde_json::from_value(report["nets"].take()).map_err(|e| e.to_string())?;
        let identity = report["connectivity_sha256"].as_str().ok_or("Missing graph identity")?.to_owned();
        let mut findings = vec![];
        let ground = nets.iter().position(|net| net.iter().any(|pin| pin == "uno.GND"));
        match ground {
            Some(at) => nets.swap(0, at),
            // The board has a GND, whether or not it is wired.
            None => nets.insert(0, vec!["uno.GND".into()]),
        }
        let mut broken = false;
        for net in &nets {
            let rails: Vec<_> = net.iter().filter(|pin| is_rail(pin)).map(|pin| &pin["uno.".len()..]).collect();
            if rails.len() > 1 {
                broken = true;
                let names = rails.join(" and ");
                let mut finding = unwired(
                    format!("uno.{}", rails.iter().find(|rail| **rail != "GND").unwrap_or(&"5V")),
                    format!("Short circuit: {names} are wired together."),
                    format!("Remove a wire between {names}."),
                );
                (finding.problem, finding.severity) = (Problem::Short, Severity::Error);
                findings.push(finding);
            }
        }
        let wired: BTreeSet<&str> = nets.iter().flatten().map(String::as_str).collect();
        let mut loose = vec![];
        for (id, part) in graph.parts.iter().filter(|(id, _)| *id != "uno") {
            let kind = component(part).0;
            let pins =
                || terminals(kind).into_iter().flatten().map(move |label| (*label, format!("{id}.{label}")));
            if !pins().any(|(_, pin)| wired.contains(pin.as_str())) {
                findings.push(unwired(
                    id.clone(),
                    format!("{id} is not wired."),
                    format!("Connect {id}, or delete it."),
                ));
                continue;
            }
            for (_, pin) in pins().filter(|(label, pin)| !optional(kind, label) && !wired.contains(pin.as_str())) {
                findings.push(unwired(
                    pin.clone(),
                    format!("{pin} is not connected."),
                    format!("Connect {pin} to complete {id}."),
                ));
                loose.push(vec![pin]);
            }
        }
        nets.extend(loose);
        let roles = roles(&graph, &nets);
        let mut bench = Self { identity, graph, nets, blocks: vec![], roles, unwired: findings, broken };
        if !broken {
            bench.blocks = bench.split();
        }
        Ok(bench)
    }

    /// Group the parts that share a net other than a rail.
    fn split(&self) -> Vec<Block> {
        let rail = |net: &[String]| net.iter().any(|pin| is_rail(pin));
        let ids: Vec<&String> = self.graph.parts.keys().filter(|id| *id != "uno").collect();
        let place: BTreeMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        // Nets come after parts. Only parts and nets with a part or a pin on them make a block.
        let mut group: Vec<usize> = (0..ids.len() + self.nets.len()).collect();
        let mut touched: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); ids.len()];
        for (n, net) in self.nets.iter().enumerate() {
            for &part in net.iter().filter_map(|pin| place.get(owner(pin))) {
                touched[part].insert(n);
                let (a, b) = (group[part], group[ids.len() + n]);
                if !rail(net) && a != b {
                    group.iter_mut().filter(|g| **g == b).for_each(|g| *g = a);
                }
            }
        }
        let mut members: BTreeMap<usize, (Vec<usize>, BTreeSet<usize>)> = BTreeMap::new();
        for (part, nets) in touched.iter().enumerate().filter(|(_, nets)| !nets.is_empty()) {
            let (parts, all) = members.entry(group[part]).or_default();
            parts.push(part);
            all.extend(nets);
        }
        for (n, net) in self.nets.iter().enumerate() {
            if !rail(net) {
                members.entry(group[ids.len() + n]).or_default().1.insert(n);
            }
        }
        members
            .into_values()
            .map(|(parts, nets)| {
                let keep: BTreeSet<&str> = parts.iter().map(|&part| ids[part].as_str()).chain(["uno"]).collect();
                let index: Vec<usize> = std::iter::once(0).chain(nets.into_iter().filter(|n| *n != 0)).collect();
                // A rail lists only the pins of this block, so that no other part appears in it.
                let nets = index
                    .iter()
                    .map(|&n| self.nets[n].iter().filter(|pin| keep.contains(owner(pin))).cloned().collect())
                    .collect();
                let graph = self.graph.only(&keep);
                let mut block = Block { graph, nets, index, states: vec![], starting: false };
                block.states = self.states(&block);
                block
            })
            .collect()
    }

    fn states(&self, block: &Block) -> Vec<(String, Vec<Setting>)> {
        let pins = block.nets.iter().flatten().filter_map(|pin| {
            let options = match self.roles.get(pin)? {
                Role::Output => vec![Drive::Low, Drive::High],
                Role::Input(pull) => vec![*pull],
            };
            Some((pin.clone(), options.into_iter().map(Setting::Drive).collect()))
        });
        let parts = block.graph.parts.keys().filter_map(|id| {
            let options = match control(&block.graph, id)? {
                Start::On(on) => vec![Setting::Closed(on), Setting::Closed(!on)],
                Start::Level { start, min, max } => {
                    let (low, span) = (f64::from(min), f64::from(max) - f64::from(min));
                    let mut levels = vec![f64::from(start)];
                    for level in [0., 1., 0.5, 0.25, 0.75].map(|share| low + span * share) {
                        if !levels.contains(&level) {
                            levels.push(level);
                        }
                    }
                    levels.into_iter().map(Setting::Level).collect()
                }
            };
            Some((id.clone(), options))
        });
        pins.chain(parts).collect()
    }

    /// Values in one state, given by name as in [`Self::settings`]. A part without states, such as a
    /// resistor, takes a number as its value instead. That way several values can be compared.
    pub fn case(&self, names: &BTreeMap<String, String>) -> Result<Values, String> {
        let mut graph = self.graph.clone();
        let mut states = names.clone();
        for (id, text) in names {
            let Some((kind, value)) = self.graph.parts.get(id).map(|kind| component(kind)) else { continue };
            if control(&self.graph, id).is_some() || matches!(value, None | Some(Property::Color(_))) {
                continue;
            }
            let value = property(kind, text.trim())
                .map_err(|_| format!("{id} cannot have the value \"{text}\". Use a whole number, as in parts."))?;
            graph = graph.with(id, value);
            states.remove(id);
        }
        if states.len() == names.len() {
            return self.values(&self.settings(names)?);
        }
        let changed = Self::new(&serde_json::to_vec(&graph).map_err(|e| e.to_string())?)?;
        changed.values(&changed.settings(&states)?)
    }

    /// Reads states by name: low, high, input, pullup or pulldown for a pin, and for a part on, off
    /// or a level within its range.
    pub fn settings(&self, names: &BTreeMap<String, String>) -> Result<Settings, String> {
        let read = |(key, name): (&String, &String)| {
            let word = name.trim().to_ascii_lowercase();
            let (setting, expected) = if self.roles.contains_key(key) {
                let drive = match word.as_str() {
                    "low" => Some(Drive::Low),
                    "high" => Some(Drive::High),
                    "input" => Some(Drive::Floating),
                    "pullup" => Some(Drive::PullUp),
                    "pulldown" => Some(Drive::PullDown),
                    _ => None,
                };
                (drive.map(Setting::Drive), "low, high, input, pullup or pulldown".to_owned())
            } else {
                match control(&self.graph, key) {
                    Some(Start::On(_)) => match word.as_str() {
                        "on" => (Some(Setting::Closed(true)), String::new()),
                        "off" => (Some(Setting::Closed(false)), String::new()),
                        _ => (None, "on or off".to_owned()),
                    },
                    Some(Start::Level { min, max, .. }) => {
                        let level = word.parse().ok().filter(|level: &f64| level.is_finite());
                        (level.map(Setting::Level), format!("a number from {min} to {max}"))
                    }
                    None => {
                        let hint = if self.graph.parts.contains_key(key) {
                            "It follows from the circuit, so leave it out."
                        } else {
                            "Use wired pins such as uno.D3, and switches, sensors or sliders."
                        };
                        return Err(format!("{key} has no state to choose. {hint}"));
                    }
                }
            };
            let setting = setting.ok_or_else(|| format!("{key} cannot be \"{name}\". Use {expected}."))?;
            Ok((key.clone(), setting))
        };
        let settings = names.iter().map(read).collect::<Result<Settings, String>>()?;
        self.accept(&settings)?;
        Ok(settings)
    }

    /// Refuses states of pins and parts that are not there or cannot be in them.
    fn accept(&self, chosen: &Settings) -> Result<(), String> {
        for (key, setting) in chosen {
            let allowed = match setting {
                Setting::Drive(Drive::Pulse) => {
                    return Err(format!("{key} can only pulse in a run over time. Choose low or high."));
                }
                Setting::Drive(drive) => {
                    self.roles.contains_key(key) && drives(&self.graph.parts["uno"], key).contains(drive)
                }
                Setting::Closed(_) => matches!(control(&self.graph, key), Some(Start::On(_))),
                Setting::Level(level) => matches!(control(&self.graph, key), Some(Start::Level { min, max, .. })
                    if (f64::from(min)..=f64::from(max)).contains(level)),
            };
            if !allowed {
                return Err(format!(
                    "{key} cannot be in that state. Choose a wired pin or part, and a level within its range."
                ));
            }
        }
        Ok(())
    }

    /// Those of the chosen states that this circuit still has, for example after an edit.
    pub fn fitting(&self, mut chosen: Settings) -> Settings {
        chosen.retain(|key, setting| self.accept(&Settings::from([(key.clone(), *setting)])).is_ok());
        chosen
    }

    /// Voltages and currents in one state. Outputs count as HIGH and parts as they start, unless
    /// `chosen` says otherwise.
    pub fn values(&self, chosen: &Settings) -> Result<Values, String> {
        self.accept(chosen)?;
        let deadline = Instant::now() + BUDGET;
        let mut nets: Vec<_> =
            self.nets.iter().map(|pins| Net { pins: pins.clone(), volts: None, zero: None }).collect();
        let mut values = Values {
            identity: self.identity.clone(),
            nets: vec![],
            amps: BTreeMap::new(),
            states: Settings::new(),
            loads: vec![],
            findings: self.unwired.clone(),
        };
        if !self.broken {
            for net in &mut nets {
                net.volts = rail_volts(&net.pins);
            }
            values.findings.extend(self.at_rails(false));
        }
        let mut sums = Sums::default();
        for block in &self.blocks {
            let settings: Settings = block
                .states
                .iter()
                .map(|(key, options)| {
                    let usual = if owner(key) == "uno" { options.last() } else { options.first() };
                    let usual = usual.expect("every state has an option");
                    (key.clone(), *chosen.get(key).unwrap_or(usual))
                })
                .collect();
            match block.solve(&settings, deadline) {
                Ok(solved) => {
                    for (node, &n) in block.index.iter().enumerate() {
                        if let Some((volts, zero)) = solved.volts[node]
                            && nets[n].volts.is_none()
                        {
                            nets[n].volts = Some(volts);
                            nets[n].zero = (zero != 0).then(|| block.nets[zero][0].clone());
                        }
                    }
                    for (part, amps) in solved.circuit.parts.iter().zip(&solved.sample.amps) {
                        match part.model {
                            // A rail appears in every block that uses it.
                            Model::Source(..) if owner(&part.name) == "uno" => {
                                *values.amps.entry(part.name.clone()).or_default() -= amps;
                            }
                            _ if owner(&part.name) == "uno" => {
                                values.amps.insert(part.name.clone(), -amps);
                            }
                            _ => {
                                values.amps.insert(part.name.clone(), *amps);
                            }
                        }
                    }
                    let judged = block.judge(&solved, &settings, &self.roles);
                    for (sum, used) in sums.iter_mut().zip(judged.sums) {
                        *sum += used;
                    }
                    for (key, hit) in &judged.hits {
                        values.findings.push(self.finding(key, hit, Settings::new(), None));
                    }
                    values.loads.extend(judged.loads.into_values());
                }
                Err(error) => values.findings.push(self.unsolved(block, error)),
            }
            values.states.extend(settings);
        }
        let (findings, loads) = self.totals(sums);
        values.findings.extend(findings);
        values.loads.extend(loads);
        values.loads.sort_by(Load::order);
        values.nets = nets;
        sort(&mut values.findings);
        Ok(values)
    }
}

#[cfg(test)]
mod tests;
