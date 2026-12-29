//! Steady voltages and currents of a circuit that may still be unfinished, and a check of every
//! state it can reach. Supply rails hold their voltage whatever happens, so the parts between them
//! form independent blocks. Each block is solved on its own, and one that fails spoils no other.
//!
//! Sections: public report and finding types (`Severity`, `Problem`, `Finding`, `Net`, `Values`,
//! `Check`, `Bench`); limit and drive helpers (`quantity`, `outside`, `wrong_start`, `drives`);
//! per-block solver (`impl Block`); full-circuit bench survey and checks (`impl Bench`, `Survey`).
use super::super::proposal::property;
use super::limits::{self, Limit};
use super::lines::{Line, lines};
use super::roles::{Role, roles};
use super::*;

mod load;
mod repair;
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

impl Block {
    /// The same block with pins used as chosen. An output is still tried LOW and HIGH.
    fn with(&self, chosen: &Settings) -> Self {
        let mut states = self.states.clone();
        for (key, options) in &mut states {
            match chosen.get(key) {
                Some(Setting::Drive(Drive::Low | Drive::High)) => {
                    *options = [Drive::Low, Drive::High].map(Setting::Drive).to_vec();
                }
                Some(setting @ Setting::Drive(_)) => *options = vec![*setting],
                _ => (),
            }
        }
        Self { states, ..self.clone() }
    }

    /// The same block while the board starts, if it has a pin that matters then. All pins are inputs, and
    /// the chip pulls those that matter up.
    fn at_start(&self) -> Option<Self> {
        let kind = &self.graph.parts["uno"];
        let matters = |pin: &str| pin.strip_prefix("uno.").is_some_and(|pin| start_level(kind, pin).is_some());
        self.states.iter().any(|(key, _)| matters(key)).then(|| {
            let mut block = Self { starting: true, ..self.clone() };
            for (key, options) in block.states.iter_mut().filter(|(key, _)| owner(key) == "uno") {
                *options = vec![Setting::Drive(if matters(key) { Drive::PullUp } else { Drive::Floating })];
            }
            block
        })
    }

    fn solve(&self, settings: &Settings, deadline: Instant) -> Result<Solved<'_>, String> {
        self.solve_as(&self.graph, settings, deadline)
    }

    fn solve_as<'a>(
        &self,
        graph: &'a Design,
        settings: &Settings,
        deadline: Instant,
    ) -> Result<Solved<'a>, String> {
        let mut circuit = Circuit::build(graph, &self.nets, settings)?;
        if let Some(sources) = circuit.conflict() {
            return Err(source_conflict(&sources));
        }
        circuit.partial = true;
        let mut tripped = BTreeMap::new();
        let sample = circuit.step(None, 0., &mut tripped, deadline)?;
        let groups = circuit.groups(None, true);
        // The minus of a battery is the usual 0 V.
        let mut zeros = BTreeMap::from([(0, 0)]);
        for part in circuit.parts.iter().filter(|part| matches!(part.model, Model::Source(..))) {
            zeros.entry(groups[part.a]).or_insert(part.b);
        }
        let volts = (0..self.nets.len())
            .map(|node| zeros.get(&groups[node]).map(|&zero| (sample.volts[node] - sample.volts[zero], zero)))
            .collect();
        Ok(Solved { graph, circuit, sample, tripped, volts })
    }

    /// Every state, or if those are too many the ones that tell most: all outputs LOW or HIGH, with
    /// all parts together or one at a time at each of their ends. Also whether these are all.
    fn cases(&self) -> (Vec<Settings>, bool) {
        let every = self.states.iter().try_fold(1_usize, |n, (_, options)| n.checked_mul(options.len()));
        if every.is_some_and(|n| n <= EVERY_STATE) {
            let mut cases = vec![Settings::new()];
            for (key, options) in &self.states {
                cases = options
                    .iter()
                    .flat_map(|option| {
                        cases.iter().map(move |case| {
                            let mut case = case.clone();
                            case.insert(key.clone(), *option);
                            case
                        })
                    })
                    .collect();
            }
            return (cases, true);
        }
        let mut cases = vec![];
        let is_pin = |key: &str| owner(key) == "uno";
        for high in [0, 1] {
            let base: Settings = self
                .states
                .iter()
                .map(|(key, options)| {
                    let at = if is_pin(key) { high.min(options.len() - 1) } else { 0 };
                    (key.clone(), options[at])
                })
                .collect();
            let parts = self.states.iter().filter(|(key, _)| !is_pin(key));
            let together = parts.map(|(_, options)| options.len()).max().unwrap_or(1);
            for at in 1..together {
                let mut case = base.clone();
                for (key, options) in self.states.iter().filter(|(key, _)| !is_pin(key)) {
                    case.insert(key.clone(), options[at.min(options.len() - 1)]);
                }
                cases.push(case);
            }
            for (key, options) in &self.states {
                for option in options.iter().filter(|option| base[key] != **option) {
                    let mut case = base.clone();
                    case.insert(key.clone(), *option);
                    cases.push(case);
                }
            }
            cases.push(base);
        }
        (cases, false)
    }

    /// Everything that is wrong in this state.
    fn judge(&self, solved: &Solved, settings: &Settings, roles: &BTreeMap<String, Role>) -> Judged {
        if self.starting {
            return Judged { hits: self.start(solved), ..Default::default() };
        }
        let mut judged = self.running(solved, roles);
        judged.hits.extend(self.floating(solved, settings, roles));
        judged
    }

    /// Pins with a level that keeps the board from starting.
    fn start(&self, solved: &Solved) -> Hits {
        let kind = &self.graph.parts["uno"];
        // Modules differ too much in what they do to a pin that is not driven yet.
        let known = |net: &[String]| {
            !net.iter().any(|pin| {
                let Some((id, label)) = pin.split_once('.') else { return false };
                self.graph.parts.get(id).is_some_and(|part| listens(component(part).0).contains(&label))
            })
        };
        let mut hits = Hits::new();
        for (net, volts) in self.nets.iter().zip(&solved.volts) {
            // Every block has the rails, so they are checked apart.
            let Some((volts, 0)) = volts.filter(|_| known(net) && rail_volts(net).is_none()) else { continue };
            for pin in net {
                if let Some(hit) = wrong_start(kind, pin, volts) {
                    hits.insert((Problem::Start, pin.clone()), hit);
                }
            }
        }
        hits
    }

    fn running(&self, solved: &Solved, roles: &BTreeMap<String, Role>) -> Judged {
        let mut judged = Judged::default();
        let kind = solved.graph.parts["uno"].as_str();
        let low = low_voltage(kind);
        let chip = limits::chip(kind);
        let parts = || solved.circuit.parts.iter().zip(&solved.sample.amps);
        for (part, &amps) in parts() {
            if matches!(part.model, Model::Source(..)) && amps.abs() > SHORT_AMPS {
                let text = format!(
                    "Short circuit: {} would give {}",
                    pin_name(kind, &part.name),
                    quantity(amps.abs(), "A")
                );
                judged.hits.insert(
                    (Problem::Short, part.name.clone()),
                    Hit {
                        severity: Severity::Error,
                        value: amps.abs(),
                        limit: Some(SHORT_AMPS),
                        unit: "A",
                        source: "",
                        text,
                        target: None,
                    },
                );
            }
        }
        if !judged.hits.is_empty() {
            // Everything else in this state follows from the short circuit.
            return judged;
        }
        let Judged { hits, sums, loads } = &mut judged;
        let mut check = |problem, subject: &str, value: f64, unit, limit: &Limit, text: &str| {
            if let Some((severity, over)) = limit.judge(value) {
                let key = (problem, subject.to_owned());
                // A part with several branches counts as its worst one.
                if hits.get(&key).is_some_and(|old| (old.severity, old.value) >= (severity, value)) {
                    return;
                }
                let hit = Hit {
                    severity,
                    value,
                    limit: Some(over),
                    unit,
                    source: limit.source,
                    text: text.replace("{}", &quantity(value, unit)),
                    target: limit.target(),
                };
                hits.insert(key, hit);
            }
        };
        let across = |part: &Branch| match (solved.volts[part.a], solved.volts[part.b]) {
            (Some((a, zero)), Some((b, other))) if zero == other => Some(a - b),
            _ => None,
        };
        let above_ground = |node: usize| solved.volts[node].filter(|(_, zero)| *zero == 0).map(|(volts, _)| volts);
        for (part, &amps) in parts() {
            let (id, end) = part.name.split_once('.').unwrap_or((part.name.as_str(), ""));
            if id == "uno" {
                match part.model {
                    Model::Bias(_, ohms) => {
                        // A pin gives current out of its driver, against the direction of the branch.
                        let out = -amps;
                        let name = pin_name(kind, &part.name);
                        let (limit, verb) =
                            if out > 0. { (&chip.sourcing, "gives") } else { (&chip.sinking, "takes in") };
                        let text = format!("{name} {verb} {{}}");
                        check(Problem::PinCurrent, &part.name, out.abs(), "A", limit, &text);
                        if ohms == PIN_OHMS {
                            let volts = above_ground(part.a);
                            raise(loads, Load { volts, ..Load::new(&part.name, out, "A", Some(limit)) });
                        }
                        sums[usize::from(out < 0.)] += out.abs();
                        if out > 0. {
                            sums[if low { 3 } else { 2 }] += out;
                        }
                    }
                    Model::Source(..) => sums[if end == "3V3" { 3 } else { 2 }] += (-amps).max(0.),
                    _ => (),
                }
                continue;
            }
            let (kind, default) = solved.graph.parts.get(id).map(|kind| component(kind)).unwrap_or_default();
            let value = solved.graph.properties.get(id).or(default.as_ref());
            let current = |name: &str| format!("{name} gets {{}}");
            let reverse = |name: &str| format!("{name} blocks {{}} the wrong way round");
            let volts = across(part);
            let back = volts.map_or(0., |volts| -volts);
            let mut load = |subject: &str, value, unit, limit: Option<&Limit>| {
                raise(loads, Load { volts, ..Load::new(subject, value, unit, limit) });
            };
            let mut diode = |name: &str, forward: &Limit, backward: &Limit| {
                check(Problem::PartCurrent, name, amps, "A", forward, &current(name));
                check(Problem::ReverseVoltage, name, back, "V", backward, &reverse(name));
                load(name, amps.max(0.), "A", Some(forward));
            };
            match (kind, value) {
                ("LED", _) => diode(id, &limits::LED, &limits::LED_REVERSE),
                ("RGB LED", _) => diode(&part.name, &limits::RGB, &limits::LED_REVERSE),
                ("Diode", _) => diode(id, &limits::DIODE, &limits::DIODE_REVERSE),
                ("Schottky diode", _) => diode(id, &limits::SCHOTTKY, &limits::SCHOTTKY_REVERSE),
                ("Zener diode" | "Resistor" | "Photoresistor", _) => {
                    let (watts, limit) = match value {
                        Some(Property::Ohms(r)) if kind == "Resistor" => {
                            (amps * amps * f64::from(*r), &limits::RESISTOR_WATTS)
                        }
                        _ => (
                            (amps * volts.unwrap_or(0.)).abs(),
                            if kind == "Zener diode" {
                                &limits::ZENER_WATTS
                            } else {
                                &limits::PHOTORESISTOR_WATTS
                            },
                        ),
                    };
                    check(Problem::PartPower, id, watts, "W", limit, &format!("{id} turns {{}} into heat"));
                    load(id, watts, "W", Some(limit));
                }
                ("Potentiometer", Some(Property::Ohms(r))) => {
                    let limit = limits::potentiometer(f64::from(*r));
                    check(Problem::PartCurrent, id, amps.abs(), "A", &limit, &current(id));
                    load(id, amps.abs(), "A", Some(&limit));
                }
                ("Pushbutton", _) => {
                    check(Problem::PartCurrent, id, amps.abs(), "A", &limits::BUTTON, &current(id));
                    load(id, amps.abs(), "A", Some(&limits::BUTTON));
                }
                ("Relay", _) if end.starts_with("COM-") => {
                    let text = format!("The contact of {id} switches {{}}");
                    check(Problem::PartCurrent, id, amps.abs(), "A", &limits::RELAY_CONTACT, &text);
                    load(id, amps.abs(), "A", Some(&limits::RELAY_CONTACT));
                }
                ("Relay", _) if !end.is_empty() => (),
                ("Fuse", Some(Property::Milliamps(ma))) => {
                    let rating =
                        Limit { recommended: None, maximum: Some(f64::from(*ma) / 1000.), source: "Its rating" };
                    load(id, amps.abs(), "A", Some(&rating));
                }
                (kind, _) if powered_sensor(kind) => {
                    // The output is what matters. It lies between the two branches.
                    if end == "VCC-OUT"
                        && let Some(volts) = above_ground(part.b)
                    {
                        raise(loads, Load { volts: Some(volts), ..Load::new(id, volts, "V", None) });
                    }
                }
                // What they take depends on what they do, so only their supply is certain.
                (kind, _) if timed(kind) => {
                    if end.is_empty()
                        && let Some(volts) = volts
                    {
                        load(id, volts, "V", None);
                    }
                }
                _ => load(id, amps.abs(), "A", None),
            }
        }
        for (part, _) in parts() {
            let kind = solved.graph.parts.get(&part.name).map(|kind| component(kind).0).unwrap_or_default();
            let Some(([low, high], source)) = supply_range(kind) else { continue };
            // Without a supply it is only off.
            let Some(volts) = across(part).filter(|volts| volts.abs() > 0.1) else { continue };
            if !(low - VOLT_MARGIN..=high + VOLT_MARGIN).contains(&volts) {
                let hit = Hit {
                    severity: Severity::Warning,
                    value: volts,
                    limit: None,
                    unit: "V",
                    source,
                    text: format!("{} gets {}, but works with {low} to {high} V", part.name, quantity(volts, "V")),
                    target: None,
                };
                judged.hits.insert((Problem::PartVoltage, part.name.clone()), hit);
            }
        }
        for (node, net) in self.nets.iter().enumerate() {
            let Some(volts) = above_ground(node) else { continue };
            for pin in net.iter().filter(|pin| roles.contains_key(*pin)) {
                let mut load = Load { volts: Some(volts), ..Load::new(pin, volts, "V", None) };
                let (highest, beyond) = limits::range(kind, pin);
                if let Some(hit) = outside(kind, pin, volts, highest, &beyond) {
                    judged.hits.insert((Problem::PinVoltage, pin.clone()), hit);
                    let edge = if volts < 0. { 0. } else { highest };
                    load.recommended = beyond.recommended.map(|more| edge + more);
                    load.maximum = beyond.maximum.map(|more| edge + more);
                    load.source = beyond.source;
                }
                // The current of a pin that drives something tells more.
                if !judged.loads.get(pin).is_some_and(|load| load.unit == "A") {
                    raise(&mut judged.loads, load);
                }
            }
        }
        for name in solved.tripped.keys() {
            let hit = Hit {
                severity: Severity::Warning,
                value: 0.,
                limit: None,
                unit: "",
                source: "",
                text: format!("{name} opens"),
                target: None,
            };
            judged.hits.insert((Problem::FuseOpens, name.clone()), hit);
        }
        judged
    }

    /// Inputs that nothing holds in this state, unless they are only wired to each other.
    fn floating(&self, solved: &Solved, settings: &Settings, roles: &BTreeMap<String, Role>) -> Hits {
        let mut hits = Hits::new();
        for (node, net) in self.nets.iter().enumerate() {
            let parts = net.iter().any(|pin| {
                self.graph.parts.get(owner(pin)).is_some_and(|kind| owner(pin) != "uno" && kind != "Junction")
            });
            if solved.volts[node].is_some() || !parts {
                continue;
            }
            for pin in net {
                let open = matches!(settings.get(pin), Some(Setting::Drive(Drive::Floating)));
                if open && matches!(roles.get(pin), Some(Role::Input(_))) {
                    let hit = Hit {
                        severity: Severity::Warning,
                        value: 0.,
                        limit: None,
                        unit: "",
                        source: "",
                        text: format!("Nothing sets the voltage of {}", pin_name(&self.graph.parts["uno"], pin)),
                        target: None,
                    };
                    hits.insert((Problem::Floating, pin.clone()), hit);
                }
            }
        }
        hits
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

    /// Tries every state of the pins and parts. Of the chosen states only the use of pins matters:
    /// a pin that is LOW or HIGH is tried as both, and an input keeps its pull.
    pub fn check(&self, chosen: &Settings) -> Result<Check, String> {
        self.accept(chosen)?;
        let deadline = Instant::now() + BUDGET;
        let mut check = Check {
            identity: self.identity.clone(),
            loads: vec![],
            findings: self.unwired.clone(),
            lines: lines(&self.graph, &self.nets, &self.roles, |id| control(&self.graph, id).is_some()),
            states: 0,
            complete: true,
        };
        if !self.broken {
            check.findings.extend(self.at_rails(true));
        }
        let mut sums = Sums::default();
        let mut worst = BTreeMap::new();
        for block in &self.blocks {
            let block = block.with(chosen);
            let survey = self.survey(&block, &block.graph, deadline);
            check.states += survey.cases.len();
            check.complete &= survey.complete;
            for (sum, used) in sums.iter_mut().zip(survey.sums) {
                *sum += used;
            }
            if let Some(error) = survey.error {
                check.findings.push(self.unsolved(&block, error));
            }
            let mut loads: BTreeMap<String, Load> = survey
                .peaks
                .into_iter()
                .map(|(subject, peak)| {
                    let when = if peak.load.value.abs() > 1e-9 {
                        self.occasion(&block, &survey.cases, &peak.highest())
                    } else {
                        String::new()
                    };
                    (subject, Load { when, ..peak.load })
                })
                .collect();
            let mut changes: Vec<_> = survey
                .worst
                .iter()
                .map(|(key, (hit, case))| self.repair(&block, key, hit, case, &survey.worst, deadline))
                .collect();
            self.agree(&block, survey.worst.keys().zip(&mut changes), deadline);
            for ((key, (hit, case)), change) in survey.worst.iter().zip(changes) {
                let when = self.reasons(&block, key, hit, case, deadline);
                // These are the fewest states, so they say it best.
                if matches!(key.0, Problem::PinCurrent | Problem::PartCurrent | Problem::PartPower)
                    && let Some(load) = loads.get_mut(&key.1)
                {
                    load.when = if when.is_empty() { "always".into() } else { self.states_text(&when) };
                }
                check.findings.push(self.finding(key, hit, when, change));
            }
            check.loads.extend(loads.into_values());
            worst.extend(survey.worst);
            if let Some(block) = block.at_start() {
                let survey = self.survey(&block, &block.graph, deadline);
                check.states += survey.cases.len();
                check.complete &= survey.complete;
                for (key, (hit, case)) in &survey.worst {
                    let when = self.reasons(&block, key, hit, case, deadline);
                    check.findings.push(self.finding(key, hit, when, None));
                }
                worst.extend(survey.worst);
            }
        }
        self.connect(&mut check.findings, chosen, &worst, deadline);
        let (findings, loads) = self.totals(sums);
        check.findings.extend(findings);
        check.loads.extend(loads.into_iter().map(|load| {
            let when = if load.value.abs() > 1e-9 { "all at once".into() } else { String::new() };
            Load { when, ..load }
        }));
        check.loads.sort_by(Load::order);
        sort(&mut check.findings);
        Ok(check)
    }

    /// Problems of pins that are wired to a supply or GND without a part in between, which no block has.
    fn at_rails(&self, starting: bool) -> Vec<Finding> {
        let kind = self.graph.parts["uno"].as_str();
        let mut findings = vec![];
        for net in &self.nets {
            let Some(volts) = rail_volts(net) else { continue };
            for pin in net.iter().filter(|pin| owner(pin) == "uno" && !is_rail(pin)) {
                let (highest, beyond) = limits::range(kind, pin);
                let high = outside(kind, pin, volts, highest, &beyond).map(|hit| (Problem::PinVoltage, hit));
                let start = wrong_start(kind, pin, volts).filter(|_| starting).map(|hit| (Problem::Start, hit));
                for (problem, hit) in high.into_iter().chain(start) {
                    findings.push(self.finding(&(problem, pin.clone()), &hit, Settings::new(), None));
                }
            }
        }
        findings
    }

    /// The worst of every problem and the most of every load over all states of a block.
    fn survey(&self, block: &Block, graph: &Design, deadline: Instant) -> Survey {
        let (cases, every) = block.cases();
        let mut survey = Survey { complete: every, ..Default::default() };
        for case in cases {
            if Instant::now() >= deadline {
                survey.complete = false;
                break;
            }
            let solved = match block.solve_as(graph, &case, deadline) {
                Ok(solved) => solved,
                Err(error) => {
                    survey.error.get_or_insert(error);
                    continue;
                }
            };
            let judged = block.judge(&solved, &case, &self.roles);
            for (most, sum) in survey.sums.iter_mut().zip(judged.sums) {
                *most = most.max(sum);
            }
            for (key, hit) in judged.hits {
                let better = survey.worst.get(&key).is_none_or(|(old, _)| {
                    (hit.severity, hit.value.abs()) > (old.severity, old.value.abs() * (1. + 1e-9))
                });
                if better {
                    survey.worst.insert(key, (hit, case.clone()));
                }
            }
            for load in judged.loads.into_values() {
                Peak::add(&mut survey.peaks, load, survey.cases.len());
            }
            survey.cases.push(case);
        }
        survey
    }

    fn finding(&self, key: &Key, hit: &Hit, when: Settings, change: Option<Change>) -> Finding {
        let (problem, subject) = key;
        let when_text = if when.is_empty() { String::new() } else { format!(" when {}", self.states_text(&when)) };
        let limit = match (hit.limit, hit.severity) {
            (Some(_), _) if *problem == Problem::Short => String::new(),
            (Some(limit), Severity::Error) => format!(" The limit is {}.", quantity(limit, hit.unit)),
            (Some(limit), _) => format!(" Up to {} is recommended.", quantity(limit, hit.unit)),
            (None, _) => String::new(),
        };
        let fix = match &change {
            Some(change) => change.text(&self.graph.parts["uno"]),
            None => self.advice(*problem, subject),
        };
        Finding {
            problem: *problem,
            severity: hit.severity,
            subject: subject.clone(),
            value: hit.limit.map(|_| hit.value),
            limit: hit.limit,
            unit: hit.unit,
            source: hit.source,
            when,
            text: format!("{}{when_text}.{limit}", hit.text),
            fix,
            change,
        }
    }

    fn advice(&self, problem: Problem, subject: &str) -> String {
        let kind = self.graph.parts["uno"].as_str();
        let pin = pin_name(kind, subject);
        match problem {
            Problem::Unwired => format!("Connect {subject}."),
            Problem::Floating => {
                let supply = if low_voltage(kind) { ("3V3", 3.3) } else { ("5V", 5.) };
                // A bare ESP8266 module cannot measure its own supply.
                let or = if limits::range(kind, subject).0 < supply.1 {
                    String::new()
                } else {
                    format!(" or {}", supply.0)
                };
                format!("Wire a resistor, for example 10 kΩ, from {pin} to GND{or}.")
            }
            Problem::Start => {
                let label = subject.strip_prefix("uno.").unwrap_or(subject);
                let level = if start_level(kind, label) == Some(false) { "LOW" } else { "HIGH" };
                let wired = |pin: &str| self.nets.iter().flatten().any(|other| other == pin);
                let free = ["uno.GPIO5", "uno.GPIO4", "uno.GPIO14", "uno.GPIO12", "uno.GPIO13"];
                let other = free.into_iter().find(|pin| !wired(pin));
                let other = other.map(|pin| format!(", for example {}", pin_name(kind, pin))).unwrap_or_default();
                let must = format!("{pin} must be {level} while the board starts.");
                if level == "LOW" && board_resistor(kind, subject).is_none() {
                    // Nothing else pulls it down, so an open pin would be wrong too.
                    let pull = format!("Wire a resistor, for example 10 kΩ, from {pin} to GND.");
                    return format!("{must} {pull} Parts that hold it HIGH need another pin{other}.");
                }
                format!("{must} Use another pin{other}.")
            }
            Problem::Short => "Put the load between the supply and GND.".into(),
            Problem::Unsolved => "Check the wiring of these parts.".into(),
            Problem::PinCurrent => {
                format!("Put a resistor in series with {pin}, or switch the load with a relay.")
            }
            Problem::PinVoltage => format!("Lower the voltage at {pin} with two resistors as a divider."),
            Problem::ChipCurrent => "Switch some of the loads with relays and their own supply.".into(),
            Problem::SupplyCurrent => "Give the loads their own supply, with GND in common.".into(),
            Problem::PartCurrent => format!("Put a resistor in series with {subject}."),
            Problem::PartPower => format!("Use a stronger part for {subject}, or lower its current."),
            Problem::ReverseVoltage => format!("Turn {subject} round, or keep reverse voltage away from it."),
            Problem::PartVoltage => format!("Connect {subject}.VCC and {subject}.GND to a supply that fits."),
            Problem::FuseOpens => format!("Lower the current through {subject}, or choose a bigger fuse."),
        }
    }

    fn states_text(&self, states: &Settings) -> String {
        states.iter().map(|(key, setting)| self.state(key, *setting)).collect::<Vec<_>>().join(" and ")
    }

    fn state(&self, key: &str, setting: Setting) -> String {
        let kind = self.graph.parts.get(key).map(|kind| component(kind).0).unwrap_or_default();
        let state = match setting {
            Setting::Drive(Drive::Low) => "is LOW".into(),
            Setting::Drive(Drive::High) => "is HIGH".into(),
            Setting::Drive(Drive::PullUp) => "uses its pull-up".into(),
            Setting::Drive(Drive::PullDown) => "uses its pull-down".into(),
            Setting::Drive(Drive::Floating | Drive::Pulse) => "is an input".into(),
            Setting::Closed(on) if kind == "Slide switch" => format!("is at {}", if on { 2 } else { 1 }),
            Setting::Closed(on) if contact(kind) => format!("is {}", if on { "closed" } else { "open" }),
            Setting::Closed(on) => format!("is {}", if on { "on" } else { "off" }),
            Setting::Level(level) => format!("is at {level:.0} {}", unit(kind)),
        };
        format!("{} {state}", pin_name(&self.graph.parts["uno"], key))
    }

    fn unsolved(&self, block: &Block, error: String) -> Finding {
        let mut parts = block.graph.parts.keys().filter(|id| *id != "uno").cloned();
        let subject = parts.next().or_else(|| block.nets.iter().skip(1).flatten().next().cloned());
        let (text, fix) = match error.split_once(" Fix: ") {
            Some((text, fix)) => {
                let mut fix = fix.to_owned();
                fix[..1].make_ascii_uppercase();
                (text.to_owned(), fix)
            }
            None => (error, self.advice(Problem::Unsolved, "")),
        };
        let mut finding = unwired(subject.unwrap_or_default(), text, fix);
        (finding.problem, finding.severity) = (Problem::Unsolved, Severity::Error);
        finding
    }

    /// Limits for the board as a whole. Blocks do not influence each other, so their most add up.
    fn totals(&self, [out, into, five, three]: Sums) -> (Vec<Finding>, Vec<Load>) {
        let kind = self.graph.parts["uno"].as_str();
        let chip = limits::chip(kind);
        let mut findings = vec![];
        let mut check = |problem, subject: &str, amps: f64, limit: &Limit, text: String| {
            if let Some((severity, over)) = limit.judge(amps) {
                let hit = Hit {
                    severity,
                    value: amps,
                    limit: Some(over),
                    unit: "A",
                    source: limit.source,
                    text: text.replace("{}", &quantity(amps, "A")),
                    target: None,
                };
                findings.push(self.finding(&(problem, subject.to_owned()), &hit, Settings::new(), None));
            }
        };
        let mut loads = Loads::new();
        check(Problem::ChipCurrent, "uno", out, &chip.total, "All pins together give up to {}".into());
        check(Problem::ChipCurrent, "uno", into, &chip.total, "All pins together take in up to {}".into());
        if !self.roles.is_empty() && !self.broken {
            for amps in [out, -into] {
                raise(&mut loads, Load::new("uno", amps, "A", Some(&chip.total)));
            }
        }
        // Boards make 3.3 V from their 5 V. On a 3.3 V board the pins count there.
        let five = if low_voltage(kind) { five } else { five + three };
        for (pin, amps) in [("uno.5V", five), ("uno.3V3", three)] {
            let limit = limits::rail(kind, pin);
            if let Some(limit) = &limit {
                let text =
                    format!("{} supplies up to {{}}, and the board itself needs some too", pin_name(kind, pin));
                check(Problem::SupplyCurrent, pin, amps, limit, text);
            }
            let wired = self.nets.iter().flatten().any(|wired| wired == pin);
            if !self.broken && (wired || amps > 0.) {
                raise(&mut loads, Load::new(pin, amps, "A", limit.as_ref()));
            }
        }
        (findings, loads.into_values().collect())
    }
}

#[derive(Default)]
struct Survey {
    worst: BTreeMap<Key, (Hit, Settings)>,
    sums: Sums,
    /// The states that were solved.
    cases: Vec<Settings>,
    peaks: BTreeMap<String, Peak>,
    complete: bool,
    error: Option<String>,
}

/// The worst first, then by name.
fn sort(findings: &mut [Finding]) {
    findings.sort_by(|a, b| (b.severity, a.problem, &a.subject).cmp(&(a.severity, b.problem, &b.subject)));
}

#[cfg(test)]
mod tests;
