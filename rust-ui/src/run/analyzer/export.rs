use super::*;
use std::fmt::Write;

#[derive(Clone, Copy)]
pub(crate) enum Export {
    Csv,
    Vcd,
}

impl Export {
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Vcd => "VCD",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Vcd => "vcd",
        }
    }
}

struct Lane {
    name: String,
    analog: bool,
    changes: Vec<Change>,
}

impl Analyzer {
    /// Writes the signals and the time on screen, or the measured time.
    pub fn export_job(&self, format: Export) -> impl FnOnce() -> Result<String> + Send + use<> {
        let (lo, hi) = self.range();
        let lanes: Vec<_> = self
            .shown()
            .into_iter()
            .map(|i| {
                let track = &self.tracks[i];
                let from = track.at(lo).unwrap_or(0);
                let to = track.changes.partition_point(|change| change.tick <= hi).max(from);
                let mut changes: Vec<_> = track.changes.range(from..to).copied().collect();
                // The value at the start came earlier.
                if let Some(first) = changes.first_mut() {
                    first.tick = first.tick.max(lo);
                }
                let analog = track.is_analog();
                Lane { name: format!("{}{}", track.channel.pin, if analog { "_mV" } else { "" }), analog, changes }
            })
            .collect();
        let hz = self.hz;
        let meta = format!(
            "SiFlux | {} | {} | {hz} Hz | input SHA256 {} | ticks {lo}..{hi} | {} | ADC solver mV",
            self.backend,
            if self.replay {
                "recorded check"
            } else if self.host {
                "host polls, changes can be missed"
            } else {
                "virtual time"
            },
            self.identity,
            if self.failed || self.partial { "incomplete" } else { "display window" },
        );
        move || {
            if lanes.is_empty() {
                return Err("Show a signal in the logic analyzer first".into());
            }
            let mut ticks: Vec<_> = lanes.iter().flat_map(|lane| lane.changes.iter().map(|c| c.tick)).collect();
            // Both ends of the time are not changes, but say how long the last ones took.
            ticks.extend([lo, hi]);
            ticks.sort_unstable();
            ticks.dedup();
            let mut out = String::new();
            let mut next = vec![0; lanes.len()];
            match format {
                Export::Csv => {
                    writeln!(out, "# {}", meta.replace(',', " "))?;
                    write!(out, "tick")?;
                    for lane in &lanes {
                        write!(out, ",{}", lane.name)?;
                    }
                    out.push('\n');
                    let mut values = vec![None; lanes.len()];
                    for tick in ticks {
                        write!(out, "{tick}")?;
                        for ((lane, next), value) in lanes.iter().zip(&mut next).zip(&mut values) {
                            if let Some(change) = lane.changes.get(*next).filter(|change| change.tick == tick) {
                                *value = change.value;
                                *next += 1;
                            }
                            out.push(',');
                            if let Some(value) = value {
                                write!(out, "{value}")?;
                            }
                        }
                        out.push('\n');
                    }
                }
                Export::Vcd => {
                    writeln!(out, "$comment {meta} $end\n$timescale 1ps $end\n$scope module siflux $end")?;
                    for (i, lane) in lanes.iter().enumerate() {
                        let bits = if lane.analog { 16 } else { 1 };
                        writeln!(out, "$var wire {bits} s{i} {} $end", lane.name)?;
                    }
                    writeln!(out, "$upscope $end\n$enddefinitions $end")?;
                    for tick in ticks {
                        writeln!(out, "#{}", u128::from(tick) * 1_000_000_000_000 / u128::from(hz))?;
                        for (i, (lane, next)) in lanes.iter().zip(&mut next).enumerate() {
                            let change = lane.changes.get(*next).filter(|change| change.tick == tick);
                            *next += usize::from(change.is_some());
                            match change.map(|change| change.value) {
                                Some(Some(value)) if lane.analog => writeln!(out, "b{value:016b} s{i}")?,
                                Some(Some(value)) => writeln!(out, "{value}s{i}")?,
                                Some(None) => writeln!(out, "{}s{i}", if lane.analog { "bx " } else { "x" })?,
                                None => {}
                            }
                        }
                    }
                }
            }
            Ok(out)
        }
    }
}
