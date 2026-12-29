//! Per-block DC solver, state enumeration and voltage/current limit checks.
use super::*;

impl Block {
    /// The same block with pins used as chosen. An output is still tried LOW and HIGH.
    pub(super) fn with(&self, chosen: &Settings) -> Self {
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
    pub(super) fn at_start(&self) -> Option<Self> {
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

    pub(super) fn solve(&self, settings: &Settings, deadline: Instant) -> Result<Solved<'_>, String> {
        self.solve_as(&self.graph, settings, deadline)
    }

    pub(super) fn solve_as<'a>(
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
    pub(super) fn cases(&self) -> (Vec<Settings>, bool) {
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
    pub(super) fn judge(&self, solved: &Solved, settings: &Settings, roles: &BTreeMap<String, Role>) -> Judged {
        if self.starting {
            return Judged { hits: self.start(solved), ..Default::default() };
        }
        let mut judged = self.running(solved, roles);
        judged.hits.extend(self.floating(solved, settings, roles));
        judged
    }

    /// Pins with a level that keeps the board from starting.
    pub(super) fn start(&self, solved: &Solved) -> Hits {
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

    pub(super) fn running(&self, solved: &Solved, roles: &BTreeMap<String, Role>) -> Judged {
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
    pub(super) fn floating(&self, solved: &Solved, settings: &Settings, roles: &BTreeMap<String, Role>) -> Hits {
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
