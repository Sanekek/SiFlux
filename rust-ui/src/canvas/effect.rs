//! What a change does to the calculated circuit: the problems it causes or solves, and new currents.
//! Large circuits take seconds, so the review shows first and this follows.
use super::review::{ADDED, REMOVED};
use super::*;
use embedded_lab::desktop::analog::{Bench, Check, Finding, Severity, Values, quantity};
use std::{
    result::Result,
    sync::mpsc::{self, Receiver, TryRecvError},
};

/// Currents beyond this are only counted. The biggest changes come first.
const CURRENTS: usize = 6;

#[derive(Default)]
pub(super) enum Effect {
    #[default]
    Idle,
    Running(Receiver<Result<Comparison, String>>),
    Done(Result<Comparison, String>),
}

pub(super) struct Comparison {
    /// Problems that are new or got worse.
    caused: Vec<Finding>,
    solved: Vec<Finding>,
    left: Vec<Finding>,
    /// Amperes through a part before, if it was there, and after.
    currents: Vec<(String, Option<f64>, f64)>,
    /// Every state of the changed circuit was tried.
    complete: bool,
}

fn calculate(graph: &Value) -> Result<(Values, Check), String> {
    let bench = Bench::new(graph.to_string().as_bytes())?;
    Ok((bench.values(&BTreeMap::new())?, bench.check(&BTreeMap::new())?))
}

impl Comparison {
    fn new(before: &Value, after: &Value) -> Result<Self, String> {
        let old = if before.is_null() { None } else { Some(calculate(before)?) };
        let (values, check) = calculate(after)?;
        let (old_amps, mut old_findings) =
            old.map(|(values, check)| (values.amps, check.findings)).unwrap_or_default();
        let (mut caused, mut left) = (vec![], vec![]);
        for finding in check.findings {
            let same = |old: &Finding| (old.problem, &old.subject) == (finding.problem, &finding.subject);
            let known = old_findings.iter().position(same).map(|at| old_findings.remove(at));
            let size = |finding: &Finding| finding.value.unwrap_or_default().abs();
            let kept =
                known.is_some_and(|old| finding.severity <= old.severity && size(&finding) <= size(&old) * 1.01);
            if kept { left.push(finding) } else { caused.push(finding) }
        }
        let mut currents: Vec<_> = values
            .amps
            .into_iter()
            .filter(|(name, _)| !name.starts_with("uno."))
            .map(|(name, amps)| (old_amps.get(&name).copied(), name, amps))
            .filter(|(old, _, amps)| (old.unwrap_or_default() - amps).abs() > (amps.abs() * 0.01).max(1e-6))
            .map(|(old, name, amps)| (name, old, amps))
            .collect();
        let change = |(_, old, new): &(String, Option<f64>, f64)| (old.unwrap_or_default() - new).abs();
        currents.sort_by(|a, b| change(b).total_cmp(&change(a)));
        Ok(Self { caused, solved: old_findings, left, currents, complete: check.complete })
    }
}

impl Effect {
    /// Starts the calculation once, and takes its result when it is there.
    pub fn poll(&mut self, ctx: &Context, before: &Value, after: &Value) {
        match self {
            Self::Idle => {
                let (send, result) = mpsc::channel();
                let (before, after, ctx) = (before.clone(), after.clone(), ctx.clone());
                let worker = std::thread::Builder::new().name("siflux-effect".into()).spawn(move || {
                    let _ = send.send(Comparison::new(&before, &after));
                    ctx.request_repaint();
                });
                *self = match worker {
                    Ok(_) => Self::Running(result),
                    Err(e) => Self::Done(Err(e.to_string())),
                };
            }
            Self::Running(result) => match result.try_recv() {
                Ok(result) => *self = Self::Done(result),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => *self = Self::Done(Err("The calculation stopped.".into())),
            },
            Self::Done(_) => {}
        }
    }

    /// How many problems the change causes, and what they are.
    pub fn warning(&self) -> Option<(String, String, Color32)> {
        let Self::Done(Ok(comparison)) = self else { return None };
        let worst = comparison.caused.first()?;
        let count = comparison.caused.len();
        let title = format!("{count} new {}", if count == 1 { "problem" } else { "problems" });
        let details = comparison.caused.iter().map(|f| f.text.as_str()).collect::<Vec<_>>().join("\n");
        Some((title, details, color(worst)))
    }

    pub fn list(&self, ui: &mut Ui) {
        ui.strong("Calculated");
        let comparison = match self {
            Self::Done(Ok(comparison)) => comparison,
            Self::Done(Err(error)) => {
                ui.colored_label(MUTED, format!("No values. {error}"));
                return;
            }
            Self::Idle | Self::Running(_) => {
                ui.colored_label(MUTED, "Calculating…");
                return;
            }
        };
        for finding in &comparison.caused {
            ui.colored_label(color(finding), format!("New: {} {}", finding.text, finding.fix));
        }
        for finding in &comparison.left {
            ui.colored_label(color(finding), format!("As before: {} {}", finding.text, finding.fix));
        }
        for finding in &comparison.solved {
            ui.colored_label(ADDED, format!("Solved: {}", finding.text));
        }
        if comparison.caused.is_empty() && comparison.left.is_empty() {
            ui.label("No problems found");
        }
        for (name, old, amps) in comparison.currents.iter().take(CURRENTS) {
            let now = quantity(amps.abs(), "A");
            ui.label(match old {
                Some(old) => format!("{name}  ·  {} → {now}", quantity(old.abs(), "A")),
                None => format!("{name}  ·  {now}"),
            });
        }
        if let Some(more) = comparison.currents.len().checked_sub(CURRENTS).filter(|more| *more > 0) {
            ui.colored_label(MUTED, format!("and {more} more currents"));
        }
        let states = if comparison.complete { "every state" } else { "not every state" };
        ui.colored_label(MUTED, format!("Ideal parts, {states} tried")).on_hover_text(
            "Currents are with outputs HIGH and parts as they start. This does not prove that a circuit is safe.",
        );
    }
}

fn color(finding: &Finding) -> Color32 {
    match finding.severity {
        Severity::Error => REMOVED,
        Severity::Warning => AMBER,
        Severity::Note => MUTED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An LED on D13 with this resistor.
    fn led(ohms: u32) -> Value {
        json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","l":"LED"},
            "layout":{"uno":[0,0],"r":[400,0],"l":[600,0]},"properties":{"r":{"ohms":ohms}},
            "wires":[["uno.D13","r.1"],["r.2","l.A"],["l.K","uno.GND"]]})
    }

    fn subjects(findings: &[Finding]) -> Vec<&str> {
        findings.iter().map(|f| f.subject.as_str()).collect()
    }

    #[test]
    fn a_change_shows_what_it_causes_solves_and_leaves() {
        let better = Comparison::new(&led(47), &led(330)).unwrap();
        assert!(better.caused.is_empty() && better.left.is_empty() && better.complete);
        assert!(subjects(&better.solved).contains(&"l"));
        let (name, old, new) = &better.currents[0];
        assert!((name == "l" || name == "r") && old.unwrap() > 0.03 && *new < 0.015, "{:?}", better.currents);
        let worse = Comparison::new(&led(330), &led(47)).unwrap();
        assert!(subjects(&worse.caused).contains(&"l") && worse.solved.is_empty() && worse.left.is_empty());
        assert_eq!(worse.caused[0].severity, Severity::Error, "the worst comes first");
        // Still too much is not new, and more of it is.
        assert!(Comparison::new(&led(47), &led(56)).unwrap().caused.is_empty());
        assert!(subjects(&Comparison::new(&led(56), &led(47)).unwrap().caused).contains(&"l"));
        let same = Comparison::new(&led(330), &led(330)).unwrap();
        assert!(same.currents.is_empty() && same.caused.is_empty());
        let first = Comparison::new(&Value::Null, &led(330)).unwrap();
        assert!(first.currents.len() == 2 && first.currents.iter().all(|(_, old, _)| old.is_none()));
    }

    #[test]
    fn every_example_can_be_compared() {
        for (name, _) in crate::project::GPIO_EXAMPLES.iter().chain(crate::project::ESP_ANALOG_EXAMPLES) {
            let graph = crate::Project::new(name).graph.unwrap();
            let comparison = Comparison::new(&graph, &graph).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(comparison.caused.is_empty() && comparison.currents.is_empty(), "{name}");
        }
    }
}
