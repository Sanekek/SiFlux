//! The switched side of relays: motors, lamps and their supplies. It is solved on its own, so that
//! it never mixes with the digital nets of the board.
use super::*;
use analog::{Circuit, Setting};
use std::time::{Duration, Instant};

/// More current than any part here survives.
const SHORT_AMPS: f64 = 10.;
/// More current than an LED survives.
const LED_AMPS: f64 = 0.1;

#[derive(Deserialize, Serialize)]
pub(crate) struct Plan {
    relays: BTreeSet<String>,
    ids: BTreeSet<String>,
    nets: Vec<Vec<String>>,
}

impl Plan {
    /// Move everything behind relay contacts out of `graph` and `nets`.
    pub(super) fn partition(graph: &mut Design, nets: &mut Nets) -> Result<Option<Self>, Issue> {
        let contacts: BTreeSet<String> = graph
            .parts
            .iter()
            .filter(|(_, kind)| *kind == "Relay")
            .flat_map(|(id, _)| RELAY_CONTACTS.map(|contact| format!("{id}.{contact}")))
            .filter(|pin| nets.iter().any(|net| net.contains(pin)))
            .collect();
        if contacts.is_empty() {
            return Ok(None);
        }
        let relays: BTreeSet<String> = contacts.iter().map(|pin| owner(pin).to_owned()).collect();
        let mut ids = BTreeSet::new();
        // Follow components through non-supply nets only, bounded by part count.
        loop {
            let before = ids.len();
            for net in nets.iter().filter(|net| !net.iter().any(|pin| is_rail(pin))) {
                if !net.iter().any(|pin| contacts.contains(pin) || ids.contains(owner(pin))) {
                    continue;
                }
                for pin in net.iter().filter(|pin| !contacts.contains(*pin)) {
                    let id = owner(pin);
                    if id == "uno" || graph.parts.get(id).is_some_and(|kind| kind == "Relay") {
                        return Err(Issue::warning(
                            vec![pin.clone()],
                            format!(
                                "{} cannot share the switched side of a relay",
                                pin_name(&graph.parts["uno"], pin)
                            ),
                            "Connect relay contacts only to a supply, GND, and the parts they power.",
                        ));
                    }
                    ids.insert(id.to_owned());
                }
            }
            if ids.len() == before {
                break;
            }
        }
        for id in &ids {
            let kind = graph
                .parts
                .remove(id)
                .ok_or_else(|| Issue::error(vec![id.clone()], format!("Missing relay load {id}"), ""))?;
            if !matches!(
                component(&kind).0,
                "Resistor"
                    | "Capacitor"
                    | "Inductor"
                    | "Diode"
                    | "Schottky diode"
                    | "Zener diode"
                    | "LED"
                    | "RGB LED"
                    | "Buzzer"
                    | "DC motor"
                    | "Fuse"
                    | "Battery"
                    | "Junction"
            ) {
                return Err(Issue::warning(
                    vec![id.clone()],
                    format!("{kind} {id} cannot sit on the switched side of a relay"),
                    "Wire it to its own digital pin, or inspect it in the Circuit tab.",
                ));
            }
        }
        let nets = split_off(nets, |pin| contacts.contains(pin) || ids.contains(owner(pin)));
        Ok(Some(Self { relays, ids, nets }))
    }

    /// Try the relays off, each one alone and all together.
    pub(super) fn check(&self, graph: &Design) -> Result<(), Issue> {
        let singles = self.relays.iter().map(|id| BTreeSet::from([id.clone()]));
        for on in std::iter::once(BTreeSet::new()).chain(singles).chain([self.relays.clone()]) {
            let mut loads = Loads::from_plan(graph, self);
            let state = if on.is_empty() {
                "with the relays off".to_owned()
            } else {
                format!("when {} switches on", on.iter().cloned().collect::<Vec<_>>().join(" and "))
            };
            let amps = loads.solve(&on).map_err(|e| {
                Issue::error(
                    self.relays.iter().cloned().collect(),
                    format!("Relay load failed {state}: {e}"),
                    "Check the load wiring.",
                )
            })?;
            for (name, amps) in &amps {
                let kind = graph.parts.get(owner(name)).map(|kind| component(kind).0).unwrap_or_default();
                if amps.abs() > SHORT_AMPS {
                    let target = if owner(name) == "uno" { name.clone() } else { owner(name).to_owned() };
                    let label = pin_name(&graph.parts["uno"], name);
                    return Err(Issue::error(
                        vec![target],
                        format!("Short circuit {state}: about {:.0} A through {label}", amps.abs()),
                        "Place the load between the relay contact and the supply.",
                    ));
                }
                if matches!(kind, "LED" | "RGB LED") && *amps > LED_AMPS {
                    return Err(Issue::error(
                        vec![owner(name).to_owned()],
                        format!("{name} draws {:.0} mA {state}", amps * 1000.),
                        "Add a series resistor (for example 330 Ω).",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The switched side during a run. Fuses that open stay open.
pub struct Loads {
    graph: Design,
    relays: BTreeSet<String>,
    nets: Vec<Vec<String>>,
    tripped: BTreeMap<String, f64>,
}

impl Loads {
    /// The loads of a described circuit, if it has relays that switch something.
    pub fn new(info: &Value) -> Option<Self> {
        let plan = Plan::deserialize(info["interactive"].get("loads")?).ok()?;
        Some(Self::from_plan(&Design::deserialize(&info["graph"]).ok()?, &plan))
    }

    fn from_plan(graph: &Design, plan: &Plan) -> Self {
        let mut graph = graph.clone();
        graph.parts.retain(|id, _| id == "uno" || plan.ids.contains(id) || plan.relays.contains(id));
        Self { graph, relays: plan.relays.clone(), nets: plan.nets.clone(), tripped: BTreeMap::new() }
    }

    /// Steady currents with these relays on.
    fn solve(&mut self, on: &BTreeSet<String>) -> Result<BTreeMap<String, f64>, String> {
        let settings = self.relays.iter().map(|id| (id.clone(), Setting::Closed(on.contains(id)))).collect();
        let mut circuit = Circuit::build(&self.graph, &self.nets, &settings)?;
        circuit.steady(&mut self.tripped, Instant::now() + Duration::from_millis(500))
    }

    /// Which parts shine, sound or turn with these relays on. Opened fuses count too. LEDs with
    /// several colors are named by terminal.
    pub fn switch(&mut self, on: &BTreeSet<String>) -> Result<BTreeSet<String>, String> {
        let amps = self.solve(on)?;
        let active = |name: &str, amps: f64| {
            let Some(part) = self.graph.parts.get(owner(name)) else { return false };
            let (kind, default) = component(part);
            kind != "Relay" && active(kind, self.graph.properties.get(owner(name)).or(default.as_ref()), amps)
        };
        let mut names: BTreeSet<_> =
            amps.iter().filter(|(name, amps)| active(name, **amps)).map(|(name, _)| name.clone()).collect();
        names.extend(self.tripped.keys().cloned());
        Ok(names)
    }
}
