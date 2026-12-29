//! Full-circuit state survey, finding formatting, advice and rail-load totals.
use super::*;

impl Bench {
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
    pub(super) fn at_rails(&self, starting: bool) -> Vec<Finding> {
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
    pub(super) fn survey(&self, block: &Block, graph: &Design, deadline: Instant) -> Survey {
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

    pub(super) fn finding(&self, key: &Key, hit: &Hit, when: Settings, change: Option<Change>) -> Finding {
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

    pub(super) fn state(&self, key: &str, setting: Setting) -> String {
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

    pub(super) fn unsolved(&self, block: &Block, error: String) -> Finding {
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
    pub(super) fn totals(&self, [out, into, five, three]: Sums) -> (Vec<Finding>, Vec<Load>) {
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
pub(super) struct Survey {
    pub(super) worst: BTreeMap<Key, (Hit, Settings)>,
    pub(super) sums: Sums,
    /// The states that were solved.
    pub(super) cases: Vec<Settings>,
    pub(super) peaks: BTreeMap<String, Peak>,
    pub(super) complete: bool,
    pub(super) error: Option<String>,
}

/// The worst first, then by name.
pub(super) fn sort(findings: &mut [Finding]) {
    findings.sort_by(|a, b| (b.severity, a.problem, &a.subject).cmp(&(a.severity, b.problem, &b.subject)));
}
