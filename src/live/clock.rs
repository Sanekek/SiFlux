//! D13 timing in native cycles. The scorer works at 16 MHz, so slower clocks are scaled to it.
use crate::{CLOCK, Event, PERIOD, Report, Trace, score, summary};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Clock {
    Mhz16,
    Mhz8,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Mega328P(Clock),
    Mega168(Clock),
    Mega1280,
    Mega2560,
    Mega32U4,
}

impl Target {
    pub(super) fn for_profile(id: &str) -> Option<Self> {
        match id {
            "uno" | "nano" | "nano-old" | "pro" | "mini" | "diecimila" => Some(Self::Mega328P(Clock::Mhz16)),
            "pro328-8" | "lilypad" | "fio" => Some(Self::Mega328P(Clock::Mhz8)),
            "nano168" | "pro168" | "mini168" | "diecimila168" => Some(Self::Mega168(Clock::Mhz16)),
            "pro168-8" | "lilypad168" => Some(Self::Mega168(Clock::Mhz8)),
            "mega1280" => Some(Self::Mega1280),
            "mega2560" => Some(Self::Mega2560),
            "leonardo" | "micro" => Some(Self::Mega32U4),
            _ => None,
        }
    }

    pub(super) fn clock(self) -> Clock {
        match self {
            Self::Mega328P(clock) | Self::Mega168(clock) => clock,
            Self::Mega1280 | Self::Mega2560 | Self::Mega32U4 => Clock::Mhz16,
        }
    }

    pub(super) fn mcu(self) -> &'static str {
        match self {
            Self::Mega328P(_) => "atmega328p",
            Self::Mega168(_) => "atmega168",
            Self::Mega1280 => "atmega1280",
            Self::Mega2560 => "atmega2560",
            Self::Mega32U4 => "atmega32u4",
        }
    }

    pub(super) fn d13(self) -> &'static str {
        match self {
            Self::Mega328P(_) | Self::Mega168(_) => "B5",
            Self::Mega1280 | Self::Mega2560 => "B7",
            Self::Mega32U4 => "C7",
        }
    }

    pub(super) fn uart(self) -> u8 {
        u8::from(self == Self::Mega32U4)
    }

    pub(super) fn args(self) -> &'static [&'static str] {
        match self {
            Self::Mega328P(Clock::Mhz16) => &[],
            Self::Mega328P(Clock::Mhz8) => &["--8mhz"],
            Self::Mega168(Clock::Mhz16) => &["--atmega168"],
            Self::Mega168(Clock::Mhz8) => &["--atmega168", "--8mhz"],
            Self::Mega1280 => &["--atmega1280"],
            Self::Mega2560 => &["--atmega2560"],
            Self::Mega32U4 => &["--atmega32u4"],
        }
    }
}

impl Clock {
    pub(super) fn hz(self) -> u64 {
        match self {
            Self::Mhz16 => CLOCK,
            Self::Mhz8 => CLOCK / 2,
        }
    }

    pub(super) fn evaluate(self, trace: &Trace) -> (Report, Value) {
        if self == Self::Mhz16 {
            let report = score(trace);
            let data = summary(&report);
            return (report, data);
        }
        // One 8 MHz cycle spans exactly two reference cycles. Saturating
        // malformed timestamps stay outside the valid observation window.
        let mut report = score(&Trace {
            events: trace.events.iter().map(|e| Event { cycle: e.cycle.saturating_mul(2), ..*e }).collect(),
            end_exclusive: trace.end_exclusive.saturating_mul(2),
            truncated: trace.truncated,
        });
        report.first_violation_cycle = report.first_violation_cycle.map(|t| t / 2);
        for i in &mut report.intervals {
            i.rise /= 2;
            i.fall /= 2;
            i.next_rise /= 2;
            i.period_cycles /= 2;
            i.high_cycles /= 2;
        }
        let mut data = summary(&report);
        data["clock_hz"] = json!(self.hz());
        data["expected"]["period_cycles"] = json!(PERIOD.map(|p| p / 2));
        (report, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    #[test]
    fn eight_mhz_native_cycles_and_invalid_traces() {
        let event = |cycle, high| Event { cycle, high, output: Some(true) };
        let mut trace = Trace { events: vec![event(0, false)], end_exclusive: 32_000_000, truncated: false };
        for rise in (4_000_000..32_000_000).step_by(4_000_000) {
            trace.events.extend([event(rise, true), event(rise + 2_000_000, false)]);
        }
        let (report, data) = Clock::Mhz8.evaluate(&trace);
        assert_eq!(report.verdict, Verdict::Pass);
        assert_eq!(data["expected"]["period_cycles"], json!([3_960_000, 4_040_000]));
        assert_eq!(data["measured"]["rise"], 4_000_000);
        assert_eq!(data["measured"]["high_cycles"], 2_000_000);
        assert_eq!(Clock::Mhz16.evaluate(&trace).0.verdict, Verdict::Inconclusive);
        trace.events[3].cycle += 40_001;
        let (report, data) = Clock::Mhz8.evaluate(&trace);
        assert_eq!(report.verdict, Verdict::Fail);
        assert_eq!(data["first_violation_cycle"], 8_040_001);
        assert_eq!(data["measured"]["period_cycles"], 4_040_001);
        trace.truncated = true;
        assert_eq!(Clock::Mhz8.evaluate(&trace).0.verdict, Verdict::Inconclusive);
        trace.truncated = false;
        trace.events[3].cycle = u64::MAX;
        assert_eq!(Clock::Mhz8.evaluate(&trace).0.verdict, Verdict::Inconclusive);
    }
}
