//! AVR boards: chip, clock and pin numbers. The scorer works at 16 MHz, so slower clocks are
//! scaled to it.
use crate::{CLOCK, Event, PERIOD, Report, Trace, score, summary};
use serde_json::{Value, json};
use siflux_avr::{Chip, Pin};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Clock {
    Mhz16,
    Mhz8,
}

/// The chip of a board and the speed it runs at.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Target {
    pub chip: Chip,
    pub clock: Clock,
}

impl Target {
    pub(super) fn for_profile(id: &str) -> Option<Self> {
        let (chip, clock) = match id {
            "uno" | "nano" | "nano-old" | "pro" | "mini" | "diecimila" => (Chip::Atmega328p, Clock::Mhz16),
            "pro328-8" | "lilypad" | "fio" => (Chip::Atmega328p, Clock::Mhz8),
            "nano168" | "pro168" | "mini168" | "diecimila168" => (Chip::Atmega168, Clock::Mhz16),
            "pro168-8" | "lilypad168" => (Chip::Atmega168, Clock::Mhz8),
            "mega1280" => (Chip::Atmega1280, Clock::Mhz16),
            "mega2560" => (Chip::Atmega2560, Clock::Mhz16),
            "leonardo" | "micro" => (Chip::Atmega32u4, Clock::Mhz16),
            _ => return None,
        };
        Some(Self { chip, clock })
    }

    /// Arduino pin 13, which has the onboard LED.
    pub(super) fn d13(self) -> Pin {
        match self.chip {
            Chip::Atmega168 | Chip::Atmega328p => Pin::new('B', 5),
            Chip::Atmega1280 | Chip::Atmega2560 => Pin::new('B', 7),
            Chip::Atmega32u4 => Pin::new('C', 7),
        }
    }

    /// The UART on pins 0 and 1. `Serial` of the 32U4 is USB, so there it is `Serial1`.
    pub(super) fn uart(self) -> usize {
        usize::from(self.chip == Chip::Atmega32u4)
    }

    /// Port pins in the order of the Arduino numbers.
    pub(super) fn pins(self) -> &'static str {
        match self.chip {
            Chip::Atmega168 | Chip::Atmega328p => "D0D1D2D3D4D5D6D7B0B1B2B3B4B5C0C1C2C3C4C5",
            Chip::Atmega1280 | Chip::Atmega2560 => concat!(
                "E0E1E4E5G5E3H3H4H5H6B4B5B6B7J1J0H1H0D3D2D1D0A0A1A2A3A4A5A6A7C7C6C5C4C3C2C1C0",
                "D7G2G1G0L7L6L5L4L3L2L1L0B3B2B1B0F0F1F2F3F4F5F6F7K0K1K2K3K4K5K6K7"
            ),
            Chip::Atmega32u4 => "D2D3D1D0D4C6D7E6B4B5B6B7D6C7B3B1B2B0F7F6F5F4F1F0",
        }
    }

    /// The converter channel of each Arduino analog input.
    pub(super) fn channels(self) -> &'static [usize] {
        match self.chip {
            Chip::Atmega168 | Chip::Atmega328p => &[0, 1, 2, 3, 4, 5, 6, 7],
            Chip::Atmega1280 | Chip::Atmega2560 => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
            Chip::Atmega32u4 => &[7, 6, 5, 4, 1, 0, 8, 10, 11, 12, 13, 9],
        }
    }

    /// Every UART with the Arduino numbers of its TX and RX pins.
    pub(super) fn uarts(self) -> &'static [(usize, u8, u8)] {
        match self.chip {
            Chip::Atmega168 | Chip::Atmega328p => &[(0, 1, 0)],
            Chip::Atmega1280 | Chip::Atmega2560 => &[(0, 1, 0), (1, 18, 19), (2, 16, 17), (3, 14, 15)],
            Chip::Atmega32u4 => &[(1, 1, 0)],
        }
    }

    pub(super) fn backend(self) -> String {
        format!("SiFlux AVR {} ({})", siflux_avr::VERSION, self.chip.name())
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
