//! Structured circuit diagnostics: wiring errors, simulator warnings, and incomplete pins.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    /// Unfinished wiring (such as unwired pins) — normal while building a circuit.
    Incomplete,
    /// Wiring or simulator limitation that prevents a live digital run.
    Warning,
    /// Electrical conflict such as a supply short, pin short, or reverse-biased diode.
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Issue {
    pub severity: IssueSeverity,
    /// Affected part IDs or terminal endpoints (e.g. `"uno.D5"`, `"led.A"`, `"MATRIX1"`), primary target first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
    /// Short, plain summary of the problem.
    pub title: String,
    /// Actionable next step, if distinct from `title`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fix: String,
}

impl Issue {
    pub(super) fn error(targets: Vec<String>, title: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { severity: IssueSeverity::Error, targets, title: title.into(), fix: fix.into() }
    }

    pub(super) fn warning(targets: Vec<String>, title: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { severity: IssueSeverity::Warning, targets, title: title.into(), fix: fix.into() }
    }

    pub(super) fn incomplete(targets: Vec<String>, title: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { severity: IssueSeverity::Incomplete, targets, title: title.into(), fix: fix.into() }
    }

    /// Single-line summary combining `title` and `fix` for compact text surfaces.
    pub fn summary(&self) -> String {
        if self.fix.is_empty() { self.title.clone() } else { format!("{} · {}", self.title, self.fix) }
    }
}

/// Parses structured diagnostics from a [`describe`] response JSON value.
pub fn issues(info: &Value) -> Vec<Issue> {
    info.get("issues").and_then(|value| serde_json::from_value(value.clone()).ok()).unwrap_or_default()
}

/// Formats a list of diagnostics as a concise single line, noting how many additional issues exist.
pub fn summarize_issues(list: &[Issue]) -> String {
    match list {
        [] => String::new(),
        [only] => only.summary(),
        [first, rest @ ..] => format!("{} (+{} more)", first.summary(), rest.len()),
    }
}

fn join_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [a, b] => format!("{a} and {b}"),
        [head @ .., last] => format!("{}, and {last}", head.join(", ")),
    }
}

fn rail_label(pin: &str) -> &str {
    pin.strip_prefix("uno.").unwrap_or(pin)
}

/// Every net that connects two or more power rails (`5V`, `3V3`, `GND`).
pub(super) fn supply_conflicts(nets: &Nets) -> Vec<(Vec<String>, Issue)> {
    let mut found = vec![];
    for net in nets {
        let rails: Vec<String> = ["uno.5V", "uno.3V3", "uno.GND"]
            .into_iter()
            .filter(|pin| net.contains(*pin))
            .map(str::to_owned)
            .collect();
        if rails.len() < 2 {
            continue;
        }
        let labels: Vec<String> = rails.iter().map(|pin| rail_label(pin).to_owned()).collect();
        let title = match labels.as_slice() {
            [a, b] => format!("{a} shorted to {b}"),
            _ => format!("{} are shorted together", join_list(&labels)),
        };
        found.push((rails.clone(), Issue::error(rails, title, "Keep power supplies and GND on separate nets.")));
    }
    found
}

// Topology only. No pin direction, component rating or electrical model is assumed.
pub(super) fn wiring_issues(nets: &Nets, parts: &BTreeMap<String, String>, kind: &str) -> Vec<Issue> {
    let mut found = vec![];
    for net in nets {
        let signals: Vec<(String, String)> = net
            .iter()
            .filter_map(|pin| {
                let (id, label) = pin.split_once('.')?;
                (id == "uno" && (label.starts_with(['D', 'A']) || label.starts_with("GPIO")))
                    .then(|| (pin.clone(), pin_name(kind, pin)))
            })
            .collect();
        if signals.len() > 1 {
            let targets: Vec<String> = signals.iter().map(|(pin, _)| pin.clone()).collect();
            let names: Vec<String> = signals.iter().map(|(_, name)| name.clone()).collect();
            found.push(Issue::error(
                targets,
                format!("Possible MCU pin short: {} connected together", join_list(&names)),
                "Connect each signal to its own board pin.",
            ));
        }
    }
    for (id, part) in parts {
        let kind = component(part).0;
        if id == "uno" || contact(kind) || kind == "Junction" {
            continue;
        }
        let labels = terminals(kind).unwrap_or(&[]);
        if labels.len() == 2 && connected(nets, &format!("{id}.{}", labels[0]), &format!("{id}.{}", labels[1])) {
            found.push(Issue::error(
                vec![id.clone()],
                format!("{kind} {id} is shorted across its terminals"),
                format!("Connect {id}'s two terminals in series, not on the same net."),
            ));
        } else if matches!(kind, "LED" | "Diode" | "Schottky diode") {
            let anode = format!("{id}.A");
            let cathode = format!("{id}.K");
            if connected(nets, &anode, "uno.GND")
                && (connected(nets, &cathode, "uno.5V") || connected(nets, &cathode, "uno.3V3"))
            {
                found.push(Issue::error(
                    vec![id.clone()],
                    format!("{kind} {id} is reverse-biased"),
                    "Connect A toward the output or supply and K toward GND.",
                ));
            }
        }
    }
    found
}

/// Groups required unwired terminals by part ID, keeping each part's symbol terminal order.
fn unwired_issues(parts: &BTreeMap<String, String>, endpoints: &BTreeSet<String>) -> Vec<Issue> {
    let mut by_part: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for pin in endpoints {
        if let Some((id, label)) = pin.split_once('.') {
            by_part.entry(id).or_default().insert(label);
        }
    }
    let mut found = vec![];
    for (id, missing) in by_part {
        let ordered: Vec<&str> = parts
            .get(id)
            .and_then(|kind| terminals(component(kind).0))
            .map(|labels| labels.iter().copied().filter(|label| missing.contains(label)).collect())
            .unwrap_or_else(|| missing.iter().copied().collect());
        if ordered.is_empty() {
            continue;
        }
        let targets: Vec<String> = ordered.iter().map(|label| format!("{id}.{label}")).collect();
        let (title, fix) = match ordered.as_slice() {
            [only] => (format!("{id}.{only} is unwired"), format!("Connect {id}.{only} or remove {id}.")),
            pins if pins.len() <= 5 => (
                format!("{id} has {} unwired pins", pins.len()),
                format!("Connect {} or remove {id}.", pins.join(", ")),
            ),
            pins => (
                format!("{id} has {} unwired pins", pins.len()),
                format!("Connect {}, and {} more, or remove {id}.", pins[..4].join(", "), pins.len() - 4),
            ),
        };
        found.push(Issue::incomplete(targets, title, fix));
    }
    found
}

/// Collects all static topology diagnostics: direct shorts, wiring errors, switch-closed shorts, and unwired parts.
pub(super) fn collect_static_issues(
    nets: &Nets,
    closed: &[Nets; 2],
    parts: &BTreeMap<String, String>,
    endpoints: &BTreeSet<String>,
) -> Vec<Issue> {
    let mut issues = vec![];
    let mut seen_rails = BTreeSet::new();
    for (rails, issue) in supply_conflicts(nets) {
        seen_rails.insert(rails);
        issues.push(issue);
    }
    issues.extend(wiring_issues(nets, parts, &parts["uno"]));
    for side in closed {
        for (rails, _) in supply_conflicts(side) {
            if !seen_rails.insert(rails.clone()) {
                continue;
            }
            let labels: Vec<String> = rails.iter().map(|pin| rail_label(pin).to_owned()).collect();
            let title = match labels.as_slice() {
                [a, b] => format!("{a} shorted to {b} when switches close"),
                _ => format!("{} are shorted together when switches close", join_list(&labels)),
            };
            issues.push(Issue::error(
                rails,
                title,
                "Check switch wiring so closing a contact cannot short power rails or GND.",
            ));
        }
    }
    issues.extend(unwired_issues(parts, endpoints));
    issues
}

/// Builds a scratch copy containing only the board and completely wired parts, so digital checks
/// still run on finished parts while other parts on the canvas are still unwired.
pub(super) fn wired_subset(design: &Design, nets: &Nets, endpoints: &BTreeSet<String>) -> Option<(Design, Nets)> {
    let incomplete: BTreeSet<&str> = endpoints.iter().map(|pin| owner(pin)).collect();
    let keep: BTreeSet<&str> =
        design.parts.keys().map(String::as_str).filter(|id| *id == "uno" || !incomplete.contains(id)).collect();
    let has_active = keep.iter().any(|&id| {
        id != "uno" && !matches!(design.parts.get(id).map(|k| component(k).0), Some("Ground" | "Junction"))
    });
    if !has_active {
        return None;
    }
    let mut subset = design.only(&keep);
    subset.wires = design
        .wires
        .iter()
        .filter(|pair| keep.contains(owner(&pair[0])) && keep.contains(owner(&pair[1])))
        .cloned()
        .collect();
    let mut subset_nets = vec![];
    for net in nets {
        let filtered: BTreeSet<String> = net.iter().filter(|pin| keep.contains(owner(pin))).cloned().collect();
        if filtered.len() >= 2 {
            subset_nets.push(filtered);
        }
    }
    Some((subset, subset_nets))
}
