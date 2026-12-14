//! Fixed Uno D13 check. All times are integer cycles since application reset.
use serde::{Deserialize, Serialize};

pub const CLOCK: u64 = 16_000_000;
pub const START: u64 = CLOCK / 2;
pub const END: u64 = CLOCK * 4;
pub const MAX_EVENTS: usize = 100_000;
pub const PERIOD: [u64; 2] = [495 * CLOCK / 1000, 505 * CLOCK / 1000];
pub const DUTY: [u64; 2] = [49, 51];
pub const MIN_INTERVALS: usize = 5;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub cycle: u64,
    pub output: Option<bool>,
    pub high: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub events: Vec<Event>,
    pub end_exclusive: u64,
    pub truncated: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}

#[derive(Debug, Serialize)]
pub struct Interval {
    pub rise: u64,
    pub fall: u64,
    pub next_rise: u64,
    pub period_cycles: u64,
    pub high_cycles: u64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    pub reason: &'static str,
    pub first_violation_cycle: Option<u64>,
    pub intervals: Vec<Interval>,
}

pub fn score(trace: &Trace) -> Report {
    let events = &trace.events;
    let mut report = Report {
        verdict: Verdict::Inconclusive,
        reason: "incomplete_trace",
        first_violation_cycle: None,
        intervals: vec![],
    };
    // Require a reset sample, then one state per transition in [0, END).
    if trace.truncated
        || trace.end_exclusive != END
        || events.len() > MAX_EVENTS
        || events.first().map(|e| e.cycle) != Some(0)
        || events.iter().any(|e| e.cycle >= END || e.output.is_none())
        || events.windows(2).any(|w| {
            w[0].cycle >= w[1].cycle || (w[0].output == w[1].output && w[0].high == w[1].high)
        })
    {
        return report;
    }

    let mut failure = None;
    let mut rise = None;
    let mut fall = None;
    for (i, e) in events.iter().enumerate() {
        let until = events.get(i + 1).map_or(END, |n| n.cycle);
        if until > START && e.output == Some(false) {
            failure.get_or_insert(("not_output", e.cycle.max(START)));
            rise = None;
            fall = None;
        }
        // START > 0 and the initial sample is at zero.
        if e.cycle < START || e.output != Some(true) {
            continue;
        }
        let prev = events[i - 1];
        // A pin going from low input to high output exactly at START
        // contributes a rise. A direction change alone contributes none.
        if prev.high == e.high {
            continue;
        }
        if !e.high {
            fall = Some(e.cycle);
            continue;
        }
        if let Some(begin) = rise {
            // Consecutive rising edges of a binary signal imply one fall.
            let Some(mid) = fall else { return report };
            let period = e.cycle - begin;
            let high = mid - begin;
            report.intervals.push(Interval {
                rise: begin,
                fall: mid,
                next_rise: e.cycle,
                period_cycles: period,
                high_cycles: high,
            });
            if !(PERIOD[0]..=PERIOD[1]).contains(&period) {
                failure.get_or_insert(("period", e.cycle));
            } else if !(DUTY[0] * period..=DUTY[1] * period).contains(&(100 * high)) {
                failure.get_or_insert(("duty", e.cycle));
            }
        }
        rise = Some(e.cycle);
        fall = None;
    }
    if report.intervals.len() < MIN_INTERVALS {
        failure.get_or_insert(("insufficient_intervals", END));
    }
    if let Some((reason, cycle)) = failure {
        report.verdict = Verdict::Fail;
        report.reason = reason;
        report.first_violation_cycle = Some(cycle);
    } else {
        report.verdict = Verdict::Pass;
        report.reason = "within_bounds";
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pulse(period: u64, high: u64) -> Trace {
        let event = |cycle, high| Event {
            cycle,
            output: Some(true),
            high,
        };
        let mut events = vec![event(0, false)];
        let mut t = START;
        while t < END {
            events.push(event(t, true));
            if t + high < END {
                events.push(event(t + high, false));
            }
            t += period;
        }
        Trace {
            events,
            end_exclusive: END,
            truncated: false,
        }
    }

    #[test]
    fn valid_including_boundary_rise() {
        let r = score(&pulse(8_000_000, 4_000_000));
        assert_eq!(r.verdict, Verdict::Pass);
        assert_eq!(r.intervals.len(), 6);
        assert_eq!(r.intervals[0].rise, START);
    }

    #[test]
    fn slow_beats_insufficient_count() {
        let r = score(&pulse(CLOCK, CLOCK / 2));
        assert_eq!(r.verdict, Verdict::Fail);
        assert_eq!(r.reason, "period");
        assert_eq!(r.first_violation_cycle, Some(START + CLOCK));
    }

    #[test]
    fn missing_direction() {
        let mut t = pulse(8_000_000, 4_000_000);
        t.events[0].output = None;
        assert_eq!(score(&t).verdict, Verdict::Inconclusive);
    }

    #[test]
    fn truncated_even_after_enough_cycles() {
        let mut t = pulse(8_000_000, 4_000_000);
        t.truncated = true;
        assert_eq!(score(&t).verdict, Verdict::Inconclusive);
        t.truncated = false;
        t.end_exclusive -= 1;
        assert_eq!(score(&t).verdict, Verdict::Inconclusive);
    }

    #[test]
    fn continuous_drive_and_late_duty_error() {
        let mut t = pulse(8_000_000, 4_000_000);
        t.events[10].cycle += 80_001;
        assert_eq!(score(&t).reason, "duty");
        t.events[2].output = Some(false);
        assert_eq!(score(&t).reason, "not_output");
        t.events.truncate(2);
        assert_eq!(score(&t).reason, "insufficient_intervals");
    }
}
