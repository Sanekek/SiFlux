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

impl Analyzer {
    pub fn export_job(&self, format: Export) -> impl FnOnce() -> Result<String> + Send + use<> {
        let (lo, hi) = self.window.unwrap_or_else(|| self.bounds());
        let points = &self.data.points[..self.count()];
        let from = if self.data.host {
            points.partition_point(|p| p.tick < lo)
        } else {
            points.partition_point(|p| p.tick <= lo).saturating_sub(1)
        };
        let end = points.partition_point(|p| p.tick <= hi);
        let mut rows = points[from..end].to_vec();
        let extend = !self.data.host;
        let held = rows.first().is_some_and(|p| p.tick < lo);
        let lanes: Vec<_> = self.lanes.iter().map(|&i| self.data.channels[i].clone()).collect();
        let hz = self.data.hz;
        let meta = format!(
            "SiFlux | {} | {} | {} Hz | input SHA256 {} | ticks {}..{} | {} | {} gaps | ADC solver mV",
            self.data.backend,
            if self.replay {
                "replay"
            } else if self.data.host {
                "host polls, changes can be missed"
            } else {
                "virtual time"
            },
            hz,
            self.identity,
            lo,
            hi,
            if self.failed || self.data.truncated { "incomplete" } else { "display window" },
            rows.iter().filter(|p| p.gap).count()
        );
        move || {
            let mut out = String::new();
            // Clip only the opening held state. Never synthesize transitions.
            if rows.is_empty() {
                return Err("No host samples in this time range".into());
            }
            let meta = if held {
                let source = rows[0].tick;
                rows[0].tick = lo;
                format!("{meta} | opening state held from tick {source}")
            } else {
                meta
            };
            match format {
                Export::Csv => {
                    writeln!(out, "# {}", meta.replace(',', " "))?;
                    write!(out, "tick,gap")?;
                    for (pin, s) in &lanes {
                        write!(out, ",{}{}", pin, if matches!(s, Signal::Analog(_)) { "_mV" } else { "" })?;
                    }
                    out.push('\n');
                    for p in &rows {
                        write!(out, "{},{}", p.tick, u8::from(p.gap))?;
                        for (_, s) in &lanes {
                            out.push(',');
                            if let Some(v) = value(*s, p) {
                                write!(out, "{v}")?;
                            }
                        }
                        out.push('\n');
                    }
                }
                Export::Vcd => {
                    writeln!(out, "$comment {meta} $end\n$timescale 1ps $end\n$scope module siflux $end")?;
                    for (i, (pin, s)) in lanes.iter().enumerate() {
                        let analog = matches!(s, Signal::Analog(_));
                        writeln!(
                            out,
                            "$var wire {} s{i} {}{} $end",
                            if analog { 16 } else { 1 },
                            pin,
                            if analog { "_mV" } else { "" }
                        )?;
                    }
                    writeln!(out, "$upscope $end\n$enddefinitions $end")?;
                    let ps = |tick: u64| u128::from(tick) * 1_000_000_000_000 / u128::from(hz);
                    for (index, p) in rows.iter().enumerate() {
                        if index > 0 && p.gap {
                            writeln!(out, "#{}\n$comment capture gap $end", ps(rows[index - 1].tick) + 1)?;
                            for (i, (_, s)) in lanes.iter().enumerate() {
                                writeln!(out, "{}s{i}", if matches!(s, Signal::Analog(_)) { "bx " } else { "x" })?;
                            }
                        }
                        writeln!(out, "#{}", ps(p.tick))?;
                        for (i, (_, s)) in lanes.iter().enumerate() {
                            let analog = matches!(s, Signal::Analog(_));
                            match value(*s, p) {
                                Some(v) if analog => writeln!(out, "b{v:016b} s{i}")?,
                                Some(v) => writeln!(out, "{v}s{i}")?,
                                None => writeln!(out, "{}s{i}", if analog { "bx " } else { "x" })?,
                            }
                        }
                    }
                    if extend && rows.last().is_some_and(|p| p.tick < hi) {
                        writeln!(out, "#{}", ps(hi))?;
                    }
                }
            }
            if out.len() > 16 * 1024 * 1024 {
                return Err("Export exceeds 16 MiB. Zoom in or remove signals.".into());
            }
            Ok(out)
        }
    }
}
