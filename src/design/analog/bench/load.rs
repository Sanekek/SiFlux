//! How hard every pin and part works, next to what it withstands.
use super::*;

/// The biggest current, voltage or power of a part, a pin or a supply.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Load {
    /// A part, a color such as `rgb.R`, a pin such as `uno.D3`, or `uno` for all pins together.
    pub subject: String,
    /// In amperes, volts or watts, as `unit` says. Current into a pin is negative.
    pub value: f64,
    pub unit: &'static str,
    /// Across a part, or of a pin against GND.
    pub volts: Option<f64>,
    pub recommended: Option<f64>,
    pub maximum: Option<f64>,
    /// Where the limits come from.
    pub source: &'static str,
    /// The states it is highest in, in words. Empty for a single state, and if it is always 0.
    pub when: String,
}

impl Load {
    pub(super) fn new(subject: &str, value: f64, unit: &'static str, limit: Option<&Limit>) -> Self {
        Self {
            subject: subject.into(),
            value,
            unit,
            volts: None,
            recommended: limit.and_then(|limit| limit.recommended),
            maximum: limit.and_then(|limit| limit.maximum),
            source: limit.map_or("", |limit| limit.source),
            when: String::new(),
        }
    }

    pub fn severity(&self) -> Option<Severity> {
        let limit = Limit { recommended: self.recommended, maximum: self.maximum, source: self.source };
        limit.judge(self.value.abs()).map(|(severity, _)| severity)
    }

    /// The limit that counts now: the maximum once it is exceeded, and before that what is
    /// recommended.
    pub fn limit(&self) -> Option<f64> {
        let exceeded = self.maximum.filter(|_| self.severity() == Some(Severity::Error));
        exceeded.or(self.recommended).or(self.maximum)
    }

    /// How much of [`Self::limit`] is used. 1 is all of it.
    pub fn share(&self) -> Option<f64> {
        self.limit().map(|limit| self.value.abs() / limit)
    }

    /// Compares loads of one subject. One with a limit tells more than one without.
    pub(super) fn rank(&self) -> (bool, f64) {
        let target = self.recommended.or(self.maximum);
        (target.is_some(), target.map_or(self.value.abs(), |limit| self.value.abs() / limit))
    }

    /// Closest to its limit first. Those without a limit come last, by name.
    pub(super) fn order(&self, other: &Self) -> std::cmp::Ordering {
        let key = |load: &Self| (load.severity(), load.rank().0);
        // Rounding must not decide between equals.
        let size = |load: &Self| if load.rank().0 { (load.rank().1 * 1e6).round() } else { 0. };
        key(other)
            .cmp(&key(self))
            .then(size(other).total_cmp(&size(self)))
            .then_with(|| self.subject.cmp(&other.subject))
    }
}

/// The highest load of every subject.
pub(super) type Loads = BTreeMap<String, Load>;

pub(super) fn raise(loads: &mut Loads, load: Load) {
    match loads.get_mut(&load.subject) {
        Some(old) if old.rank() >= load.rank() => (),
        Some(old) => *old = load,
        None => {
            loads.insert(load.subject.clone(), load);
        }
    }
}

/// The highest load of one subject, with its rank in every state that was solved.
pub(super) struct Peak {
    pub load: Load,
    /// Numbers of the states, and the rank in each.
    ranks: Vec<(usize, (bool, f64))>,
}

impl Peak {
    pub fn add(peaks: &mut BTreeMap<String, Self>, load: Load, case: usize) {
        let rank = load.rank();
        let Some(peak) = peaks.get_mut(&load.subject) else {
            peaks.insert(load.subject.clone(), Self { load, ranks: vec![(case, rank)] });
            return;
        };
        peak.ranks.push((case, rank));
        if rank > peak.load.rank() {
            peak.load = load;
        }
    }

    /// The states in which it is about as high as it gets.
    pub fn highest(&self) -> Vec<usize> {
        let (limited, most) = self.load.rank();
        let near = |(_, (other, rank)): &&(usize, (bool, f64))| *other == limited && *rank >= most * 0.99;
        self.ranks.iter().filter(near).map(|(case, _)| *case).collect()
    }
}

impl Bench {
    /// In which of the `cases` something is highest: what those have in common.
    pub(super) fn occasion(&self, block: &Block, cases: &[Settings], highest: &[usize]) -> String {
        let Some(&first) = highest.first() else { return String::new() };
        if highest.len() == cases.len() {
            return "always".into();
        }
        let common: Vec<String> = block
            .states
            .iter()
            .filter(|(key, options)| {
                options.len() > 1 && highest.iter().all(|&case| cases[case][key] == cases[first][key])
            })
            .map(|(key, _)| self.state(key, cases[first][key]))
            .collect();
        match common.len() {
            0 => "in some states".into(),
            1..=3 => common.join(" and "),
            many => format!("{} and {} more", common[..2].join(", "), many - 2),
        }
    }
}
