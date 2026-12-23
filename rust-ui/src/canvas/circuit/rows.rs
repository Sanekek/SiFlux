//! What each row of the Circuit tab stands for: a pin with its parts, or parts of their own.
use super::*;
use embedded_lab::desktop::analog::{Finding, Line, Load};

pub(super) struct Row<'a> {
    /// What a click selects: the pin, or else the part.
    pub key: &'a str,
    /// Only in the first row of a pin.
    pub pin: Option<&'a str>,
    /// The part that the row is about.
    pub part: Option<&'a str>,
    /// The next rows are ways from this pin, which gives the sum of them.
    pub sum: bool,
    /// Everything that counts for this row, named like loads.
    pub names: Vec<&'a str>,
    pub drive: Option<Drive>,
    /// How a person set the part, and which one.
    pub setting: Option<(&'a str, Setting)>,
    pub now: Option<&'a Load>,
    pub most: Option<&'a Load>,
    /// The worst first.
    pub findings: Vec<&'a Finding>,
}

impl Row<'_> {
    pub fn severity(&self) -> Option<Severity> {
        self.findings.first().map(|finding| finding.severity)
    }

    /// The problem that leaves no load to show.
    pub fn trouble(&self) -> Option<&Finding> {
        let blocks =
            |finding: &&&Finding| matches!(finding.problem, Problem::Unwired | Problem::Short | Problem::Unsolved);
        self.findings.first().filter(blocks).copied()
    }

    pub fn change(&self) -> Option<(&Change, &str)> {
        self.findings.iter().find_map(|finding| Some((finding.change.as_ref()?, finding.fix.as_str())))
    }

    /// Whether this row is the place for a part, a pin or a terminal.
    pub fn has(&self, subject: &str) -> bool {
        self.names.contains(&subject)
            || part_of(subject).is_some_and(|id| self.names.iter().any(|name| part_of(name) == Some(id)))
    }
}

/// Outputs and everything with a load, and what sets inputs.
#[derive(Default)]
pub(super) struct Rows<'a> {
    pub outputs: Vec<Row<'a>>,
    pub inputs: Vec<Row<'a>>,
}

/// Parts that only pass a current on tell less than what they are for.
fn passive(kind: &str) -> bool {
    matches!(
        kind,
        "Resistor" | "Capacitor" | "Inductor" | "Diode" | "Schottky diode" | "Fuse" | "Pushbutton" | "Switch"
    )
}

/// One row, before its loads and findings are known.
fn row<'a>(pin: Option<&'a str>, part: Option<&'a str>, names: Vec<&'a str>) -> Row<'a> {
    Row {
        key: pin.or(part).unwrap_or_default(),
        pin,
        part,
        sum: false,
        names,
        drive: None,
        setting: None,
        now: None,
        most: None,
        findings: vec![],
    }
}

/// `setting` gives the state of a pin or a part, if it has one.
pub(super) fn rows<'a>(
    check: &'a Check,
    values: Option<&'a Values>,
    info: &Value,
    setting: impl Fn(&str) -> Option<Setting>,
) -> Rows<'a> {
    let kind = |name: &str| info["components"][part_of(name).unwrap_or_default()]["kind"].as_str();
    let drive = |pin: &str| match setting(pin) {
        Some(Setting::Drive(drive)) => Some(drive),
        _ => None,
    };
    // Rows of one pin stay together.
    let mut outputs: Vec<Vec<Row>> = vec![];
    let mut inputs: Vec<Vec<Row>> = vec![];
    let mut shown = BTreeSet::new();
    for Line { pin, parts, input, branch } in &check.lines {
        let pin = pin.as_deref();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let all = || pin.filter(|_| !branch).into_iter().chain(parts.iter().copied()).collect();
        if !input {
            let main = parts.iter().find(|name| !kind(name).is_some_and(passive)).or(parts.first()).copied();
            let mut row = row(pin.filter(|_| !branch), main, all());
            row.drive = row.pin.and_then(drive);
            match outputs.last_mut().filter(|_| *branch) {
                Some(group) => {
                    group[0].sum = true;
                    group.push(row);
                }
                None => outputs.push(vec![row]),
            }
            continue;
        }
        let settable = parts.iter().filter_map(|part| Some((*part, setting(part)?)));
        let mut new = settable.filter(|(part, _)| shown.insert(*part));
        let first = new.next();
        let mut main = row(pin, first.map(|(part, _)| part).or(parts.first().copied()), all());
        main.drive = pin.and_then(drive);
        main.setting = first;
        let mut group = vec![main];
        for (part, setting) in new {
            group[0].names.retain(|name| *name != part);
            let mut row = row(None, Some(part), vec![part]);
            row.setting = Some((part, setting));
            group.push(row);
        }
        inputs.push(group);
    }
    // Supplies and all pins together only need a row if they give too much.
    let known = |outputs: &[Vec<Row>], inputs: &[Vec<Row>], subject: &str| {
        outputs.iter().chain(inputs).flatten().any(|row| row.has(subject))
    };
    let subjects: Vec<_> = check.findings.iter().map(|finding| finding.subject.as_str()).collect();
    for subject in subjects {
        if !known(&outputs, &inputs, subject) {
            let pin = subject.starts_with("uno.").then_some(subject);
            outputs.push(vec![row(pin, Some(subject), vec![subject])]);
        }
    }
    for finding in &check.findings {
        let subject = finding.subject.as_str();
        let mut all = outputs.iter_mut().chain(&mut inputs).flatten().collect::<Vec<_>>();
        let exact = all.iter().position(|row| row.names.contains(&subject));
        if let Some(at) = exact.or_else(|| all.iter().position(|row| row.has(subject))) {
            all[at].findings.push(finding);
        }
    }
    for row in outputs.iter_mut().chain(&mut inputs).flatten() {
        // The one closest to its limit speaks for all of them.
        row.most = check.loads.iter().find(|load| row.names.contains(&load.subject.as_str()));
        row.now = values
            .zip(row.most)
            .and_then(|(values, most)| values.loads.iter().find(|load| load.subject == most.subject));
    }
    let finish = |mut groups: Vec<Vec<Row<'a>>>| {
        let worst = |group: &Vec<Row>| {
            let found = group.iter().filter_map(Row::severity);
            found.filter(|severity| *severity > Severity::Note).max()
        };
        groups.sort_by_key(|group| std::cmp::Reverse(worst(group)));
        groups.into_iter().flatten().collect()
    };
    Rows { outputs: finish(outputs), inputs: finish(inputs) }
}
