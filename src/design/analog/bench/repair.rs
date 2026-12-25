//! Why a problem happens, and repairs that solve it without causing another.
use super::*;
use crate::boards::Family;

/// Standard resistor values, per decade.
const E12: [u32; 12] = [10, 12, 15, 18, 22, 27, 33, 39, 47, 56, 68, 82];

type Worst = BTreeMap<Key, (Hit, Settings)>;

/// Whether `new` is at least as bad as `old`. Rounding does not count.
fn as_bad(new: &Hit, old: &Hit) -> bool {
    new.severity > old.severity || (new.severity == old.severity && new.value.abs() >= old.value.abs() * 0.99)
}

fn worse(new: &Hit, old: &Hit) -> bool {
    new.severity > old.severity || new.value.abs() > old.value.abs() * 1.001
}

/// Whether nothing in `after` is new or worse than `before`.
fn harmless(after: &Survey, before: &Worst) -> bool {
    after.error.is_none()
        && after.worst.iter().all(|(key, (new, _))| before.get(key).is_some_and(|(old, _)| !worse(new, old)))
}

impl Change {
    /// What to do, as a sentence.
    pub(super) fn text(&self, board: &str) -> String {
        match self {
            Self::Ohms { part, ohms } => format!("Use {} for {part}.", quantity(f64::from(*ohms), "Ω")),
            Self::Wire { from, to } => format!("Connect {} to {}.", pin_name(board, from), pin_name(board, to)),
            Self::Drive { pin, drive } => {
                let (name, mode) = match (drive, wiring_family(board)) {
                    // Only GPIO16 has one.
                    (Drive::PullDown, Some(Family::Esp8266)) => ("pull-down", "INPUT_PULLDOWN_16"),
                    (Drive::PullDown, _) => ("pull-down", "INPUT_PULLDOWN"),
                    _ => ("pull-up", "INPUT_PULLUP"),
                };
                format!("Use the {name} of {}. The sketch needs {mode}.", pin_name(board, pin))
            }
        }
    }
}

impl Bench {
    /// The same problem in another state, if it is still there.
    fn again(&self, block: &Block, key: &Key, case: &Settings, deadline: Instant) -> Option<Hit> {
        let solved = block.solve(case, deadline).ok()?;
        block.judge(&solved, case, &self.roles).hits.remove(key)
    }

    /// The states without which a problem would go away or get better.
    pub(super) fn reasons(
        &self,
        block: &Block,
        key: &Key,
        hit: &Hit,
        case: &Settings,
        deadline: Instant,
    ) -> Settings {
        let mut case = case.clone();
        let still = |case: &Settings| self.again(block, key, case, deadline).is_some_and(|new| as_bad(&new, hit));
        if Instant::now() >= deadline {
            // Too late to tell them apart, so name all that could have been otherwise.
            let open = block.states.iter().filter(|(_, options)| options.len() > 1);
            return open.map(|(name, _)| (name.clone(), case[name])).collect();
        }
        // First take back what does not matter, so that the rest is as small as possible.
        for (name, options) in &block.states {
            let old = case[name];
            if options.len() > 1 && old != options[0] {
                case.insert(name.clone(), options[0]);
                if !still(&case) {
                    case.insert(name.clone(), old);
                }
            }
        }
        let matters = |(name, options): &&(String, Vec<Setting>)| {
            options.iter().filter(|option| **option != case[name]).any(|option| {
                let mut other = case.clone();
                other.insert(name.clone(), *option);
                !still(&other)
            })
        };
        block.states.iter().filter(matters).map(|(name, _)| (name.clone(), case[name])).collect()
    }

    /// A pull that the wiring asks for, or the next standard value of the resistor in series.
    pub(super) fn repair(
        &self,
        block: &Block,
        key: &Key,
        hit: &Hit,
        case: &Settings,
        before: &Worst,
        deadline: Instant,
    ) -> Option<Change> {
        match key.0 {
            // Only a pin that was chosen to have no pull gets here with a role that has one.
            Problem::Floating => match self.roles.get(&key.1)? {
                Role::Input(drive @ (Drive::PullUp | Drive::PullDown)) => {
                    Some(Change::Drive { pin: key.1.clone(), drive: *drive })
                }
                _ => None,
            },
            Problem::PinCurrent | Problem::PartCurrent | Problem::PartPower => {
                self.resistor(block, key, hit.target?, case, before, deadline)
            }
            _ => None,
        }
    }

    fn resistor(
        &self,
        block: &Block,
        key: &Key,
        target: f64,
        case: &Settings,
        before: &Worst,
        deadline: Instant,
    ) -> Option<Change> {
        let solved = block.solve(case, deadline).ok()?;
        let amps = |name: &str| {
            let at = solved.circuit.parts.iter().position(|part| part.name == name)?;
            Some(solved.sample.amps[at].abs())
        };
        let through = amps(&key.1).or_else(|| amps(&format!("{}.zener", key.1)))?;
        // In series means the same current. The biggest one is the one meant to limit it.
        let (part, old) = block
            .graph
            .parts
            .iter()
            .filter_map(|(id, kind)| {
                let (kind, default) = component(kind);
                let value = block.graph.properties.get(id).cloned().or(default);
                match (kind, value) {
                    ("Resistor", Some(Property::Ohms(r))) => Some((id, r)),
                    _ => None,
                }
            })
            .filter(|(id, _)| amps(id).is_some_and(|amps| (amps - through).abs() <= through * 0.01))
            .max_by_key(|(_, r)| *r)?;
        let values: Vec<u32> = (0..6_u32)
            .flat_map(|decade| E12.map(|value| value * 10_u32.pow(decade)))
            .filter(|value| *value > old)
            .collect();
        let enough = |ohms: u32| {
            let graph = block.graph.with(part, Property::Ohms(ohms));
            let Ok(solved) = block.solve_as(&graph, case, deadline) else { return false };
            block.judge(&solved, case, &self.roles).hits.get(key).is_none_or(|hit| hit.value.abs() <= target)
        };
        let ohms = *values.get(values.partition_point(|&value| !enough(value)))?;
        let after = self.survey(block, &block.graph.with(part, Property::Ohms(ohms)), deadline);
        // Without the time to try everything, nothing is proven.
        let good = Instant::now() < deadline && !after.worst.contains_key(key) && harmless(&after, before);
        good.then(|| Change::Ohms { part: part.clone(), ohms })
    }

    /// Several problems of one resistor get one value, if the biggest solves them all.
    pub(super) fn agree<'a>(
        &self,
        block: &Block,
        changes: impl Iterator<Item = (&'a Key, &'a mut Option<Change>)>,
        deadline: Instant,
    ) {
        let mut parts: BTreeMap<String, Vec<(&Key, &mut u32)>> = BTreeMap::new();
        for (key, change) in changes {
            if let Some(Change::Ohms { part, ohms }) = change {
                parts.entry(part.clone()).or_default().push((key, ohms));
            }
        }
        for (part, mut changes) in parts {
            let most = changes.iter().map(|(_, ohms)| **ohms).max().unwrap_or_default();
            if changes.iter().all(|(_, ohms)| **ohms == most) {
                continue;
            }
            let after = self.survey(block, &block.graph.with(&part, Property::Ohms(most)), deadline);
            if Instant::now() < deadline && changes.iter().all(|(key, _)| !after.worst.contains_key(*key)) {
                changes.iter_mut().for_each(|(_, ohms)| **ohms = most);
            }
        }
    }

    /// Names the wire that a loose terminal misses, where there is only one sensible place for it.
    pub(super) fn connect(&self, findings: &mut [Finding], chosen: &Settings, before: &Worst, deadline: Instant) {
        for finding in findings.iter_mut().filter(|finding| finding.problem == Problem::Unwired) {
            let pin = finding.subject.clone();
            let Some(to) = self.usual_place(&pin) else { continue };
            let mut graph = self.graph.clone();
            graph.wires.push([pin.clone(), to.clone()]);
            let bytes = serde_json::to_vec(&graph).map_err(|e| e.to_string());
            let Ok(changed) = bytes.and_then(|bytes| Self::new(&bytes)) else { continue };
            let part = owner(&pin);
            let chosen = changed.fitting(chosen.clone());
            let mut blocks = changed.blocks.iter().filter(|block| block.graph.parts.contains_key(part));
            let good = !changed.broken
                && blocks.all(|block| {
                    let block = block.with(&chosen);
                    let start = block.at_start();
                    let safe = |block: &Block| harmless(&changed.survey(block, &block.graph, deadline), before);
                    safe(&block) && start.as_ref().is_none_or(safe)
                });
            if good && Instant::now() < deadline {
                let change = Change::Wire { from: pin, to };
                finding.fix = change.text(&graph.parts["uno"]);
                finding.change = Some(change);
            }
        }
    }

    /// Where a loose terminal belongs, judged by its name and by what is on the other side.
    fn usual_place(&self, pin: &str) -> Option<String> {
        let board = self.graph.parts["uno"].as_str();
        let (id, label) = pin.split_once('.')?;
        let kind = component(self.graph.parts.get(id)?).0;
        let other = |label: &str| {
            let pin = format!("{id}.{label}");
            self.nets.iter().find(|net| net.contains(&pin)).filter(|net| net.len() > 1)
        };
        let supply = if low_voltage(board) { "uno.3V3" } else { "uno.5V" };
        let place = match (kind, label) {
            // The module of a relay, a servo and an LED matrix need 5 V everywhere.
            ("Relay" | "Servo" | "LED matrix", "VCC") => "uno.5V",
            (_, "VCC") => supply,
            (OLED, "SDA" | "SCL") => {
                let [data, clock] = i2c_pins(board)?;
                return Some(format!("uno.{}", if label == "SDA" { data.1 } else { clock.1 }));
            }
            (_, "GND") | ("LED" | "RGB LED", "K") | ("Buzzer" | "Battery", "-") => "uno.GND",
            ("Potentiometer", "1" | "2") => {
                let end = other(if label == "1" { "2" } else { "1" })?;
                if end.iter().any(|pin| pin == "uno.GND") {
                    supply
                } else if end.iter().any(|pin| is_rail(pin)) {
                    "uno.GND"
                } else {
                    return None;
                }
            }
            (kind, _) if contact(kind) => {
                let end = terminals(kind)?.iter().find(|end| **end != label)?;
                other(end)?.iter().find(|pin| self.roles.contains_key(*pin))?;
                "uno.GND"
            }
            _ => return None,
        };
        labels(board).iter().any(|label| place.strip_prefix("uno.") == Some(label)).then(|| place.into())
    }
}
