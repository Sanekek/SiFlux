//! Non-scoring signal viewer. All channels share one native tick axis.
use super::*;
use embedded_lab::desktop::{
    Sample,
    capture::{Capture, Point, Signal},
};
mod export;
mod plot;
#[cfg(test)]
mod tests;
pub(crate) use export::Export;

const BLUE: Color32 = rgb(0x8abbf8);
const AMBER: Color32 = rgb(0xf2cc93);
const LANES: usize = 8;

#[derive(Default)]
pub(crate) struct Analyzer {
    data: Capture,
    pub identity: String,
    lanes: Vec<usize>,
    waves: [Option<plot::Wave>; LANES],
    focus: usize,
    hold: Option<usize>,
    window: Option<(u64, u64)>,
    cursors: [Option<u64>; 2],
    next: usize,
    trigger: Option<bool>,
    hit: Option<u64>,
    pub open: bool,
    pub export: Option<Export>,
    pub message: String,
    pub failed: bool,
    replay: bool,
}

fn value(s: Signal, p: &Point) -> Option<u16> {
    match s {
        Signal::Analog(i) => p.sample.adc_mv.map(|a| a[i]),
        Signal::Output(n) if p.sample.outputs & (1 << n) == 0 => None,
        Signal::Level(n) | Signal::Input(n) | Signal::Output(n) => Some(((p.sample.levels >> n) & 1) as u16),
    }
}
fn edge(s: Signal, a: &Point, b: &Point, rise: bool) -> bool {
    !matches!(s, Signal::Analog(_))
        && !b.gap
        && value(s, a) == Some(u16::from(!rise))
        && value(s, b) == Some(u16::from(rise))
}

// Last full rising-to-rising interval inside the selection. Never span a
// missing direction, a pause gap or an incomplete cycle.
fn timing(s: Signal, points: &[Point]) -> Option<(u64, u64)> {
    let mut next = None;
    let mut fall = None;
    for w in points.windows(2).rev() {
        if w[1].gap || value(s, &w[1]).is_none() {
            next = None;
            fall = None;
            continue;
        }
        if edge(s, &w[0], &w[1], true) {
            let t = w[1].tick;
            if let (Some(end), Some(mid)) = (next, fall) {
                return Some((end - t, mid - t));
            }
            next = Some(t);
        } else if next.is_some() && edge(s, &w[0], &w[1], false) {
            fall = Some(w[1].tick);
        }
    }
    None
}

fn pulse(s: Signal, points: &[Point]) -> Option<(bool, u64)> {
    let mut end = None;
    for pair in points.windows(2).rev() {
        let [a, b] = pair else { continue };
        if b.gap || value(s, b).is_none() {
            end = None;
        } else if edge(s, a, b, true) || edge(s, a, b, false) {
            if let Some(t) = end {
                return Some((value(s, b) == Some(1), t - b.tick));
            }
            end = Some(b.tick);
        }
    }
    None
}

fn time(t: u64, hz: u64) -> String {
    let us = t as f64 * 1e6 / hz as f64;
    if t == 0 {
        "0 s".into()
    } else if us >= 1e6 {
        format!("{:.5} s", us / 1e6)
    } else if us >= 1000. {
        format!("{:.4} ms", us / 1000.)
    } else {
        format!("{us:.4} µs")
    }
}

impl Analyzer {
    pub fn available(&self) -> bool {
        !self.data.channels.is_empty() && !self.data.points.is_empty()
    }
    pub fn contains(&self, pin: &str) -> bool {
        !self.replay && self.data.channels.iter().any(|(n, _)| n == pin)
    }
    pub fn select(&mut self, pin: &str) {
        if let Some(i) = self.data.channels.iter().position(|(n, _)| n == pin) {
            if !self.lanes.contains(&i) {
                if self.lanes.len() == LANES {
                    self.lanes.pop();
                }
                self.lanes.push(i);
            }
            self.focus = i;
            self.trigger = None;
            self.hit = None;
            self.open = true;
        }
    }
    pub fn prioritize(&mut self, board: &str, watch: &std::collections::BTreeSet<String>) {
        let lanes: Vec<_> = self
            .data
            .channels
            .iter()
            .enumerate()
            .filter(|(_, (n, _))| watch.contains(&format!("{board}/{n}")))
            .map(|(i, _)| i)
            .take(LANES)
            .collect();
        if !lanes.is_empty() {
            self.focus = lanes[0];
            self.lanes = lanes;
        }
    }
    pub fn append(&mut self, batch: Capture) {
        let start = self.data.points.len();
        if start == 0 {
            self.data = batch;
            self.lanes = (0..self.data.channels.len().min(LANES)).collect();
        } else {
            self.data.points.extend(batch.points);
            self.data.truncated |= batch.truncated;
        }
        if let Some(rise) = self.trigger {
            self.find_edge(start.saturating_sub(1), rise);
            if self.data.truncated {
                self.trigger = None;
            }
        }
    }
    fn find_edge(&mut self, from: usize, rise: bool) {
        let signal = self.data.channels[self.focus].1;
        if let Some(w) = self.data.points[from..].windows(2).find(|w| edge(signal, &w[0], &w[1], rise)) {
            self.hit = Some(w[1].tick);
            self.trigger = None;
            self.hold = Some(self.data.points.len());
            self.window = None;
            self.cursors = [self.hit, None];
            self.next = 1;
        }
    }
    pub fn measurement(&mut self, m: &Value) {
        let (Some(hz), Some(events)) = (m["clock_hz"].as_u64().filter(|&n| n > 0), m["events"].as_array()) else {
            return;
        };
        let name = if m["pin"] == "GPIO13" { "GPIO13" } else { "D13" };
        let mut data = Capture {
            backend: m["backend"].as_str().unwrap_or("Recorded trace").into(),
            hz,
            channels: vec![(name.into(), Signal::Output(13))],
            truncated: m["truncated"] == true || m["omitted"].as_u64() != Some(0),
            ..Default::default()
        };
        for e in events {
            let (Some(tick), Some(high), Some(output)) =
                (e["cycle"].as_u64(), e["high"].as_bool(), e["output"].as_bool())
            else {
                return;
            };
            if tick == u64::MAX || data.points.last().is_some_and(|p| p.tick >= tick) {
                return;
            }
            data.points.push(Point {
                tick,
                gap: false,
                sample: Sample {
                    ready: true,
                    levels: u128::from(high) << 13,
                    outputs: u128::from(output) << 13,
                    adc_mv: None,
                },
            });
        }
        if !data.truncated
            && let Some(end) = m["end_exclusive"].as_u64()
            && let Some(&last) = data.points.last()
            && end > last.tick + 1
        {
            data.points.push(Point { tick: end - 1, ..last });
        }
        if self.identity.is_empty() {
            self.replay = true;
            self.identity = fingerprint(m.to_string().as_bytes());
        }
        self.append(data);
    }
    fn resume(&mut self) {
        self.message.clear();
        self.hold = None;
        self.window = None;
        self.trigger = None;
        self.hit = None;
        self.cursors = [None; 2];
        self.next = 0;
    }
    fn count(&self) -> usize {
        self.hold.unwrap_or(self.data.points.len())
    }
    fn bounds(&self) -> (u64, u64) {
        let lo = self.data.points[0].tick;
        (lo, self.data.points[self.count() - 1].tick.max(lo + 1))
    }
    fn zoom(&mut self, scale: f64, ratio: f64) {
        let (first, last) = self.bounds();
        let (lo, hi) = self.window.unwrap_or((first, last));
        let width = hi - lo;
        let next = ((width as f64 * scale).round() as u64).clamp(1, last - first);
        let left = (lo as f64 + (width as f64 - next as f64) * ratio).round() as u64;
        let left = left.clamp(first, last - next);
        self.trigger = None;
        self.window = Some((left, left + next));
        self.hold = Some(self.count());
    }
    fn pan(&mut self, fraction: f64) {
        let (a, b) = self.bounds();
        let (lo, hi) = self.window.unwrap_or((a, b));
        let width = hi - lo;
        let start = ((lo as f64 + fraction * width as f64).round() as u64).clamp(a, b - width);
        self.window = Some((start, start + width));
    }
    fn toolbar(&mut self, ui: &mut Ui, live: bool) {
        ui.spacing_mut().item_spacing = vec2(4., 3.);
        ui.spacing_mut().button_padding = vec2(6., 3.);
        ui.spacing_mut().interact_size.y = 23.;
        ScrollArea::horizontal().id_salt("analyzer-tools").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.menu_button(format!("Signals  {}", self.lanes.len()), |ui| {
                    ui.small("Show up to eight channels");
                    ScrollArea::vertical().max_height(260.).show(ui, |ui| {
                        for (i, (pin, kind)) in self.data.channels.iter().enumerate() {
                            let mut on = self.lanes.contains(&i);
                            let label = format!(
                                "{pin}  {}",
                                match kind {
                                    Signal::Analog(_) => "ADC · mV",
                                    Signal::Level(_) => "GPIO level",
                                    Signal::Input(_) => "Input",
                                    Signal::Output(_) => "Output",
                                }
                            );
                            if ui
                                .add_enabled(
                                    if on { self.lanes.len() > 1 } else { self.lanes.len() < LANES },
                                    Checkbox::new(&mut on, label),
                                )
                                .changed()
                            {
                                if on {
                                    self.lanes.push(i);
                                    self.focus = i;
                                } else {
                                    self.lanes.retain(|&n| n != i);
                                    if self.focus == i {
                                        self.focus = self.lanes[0];
                                    }
                                }
                                self.trigger = None;
                                self.hit = None;
                            }
                        }
                    });
                });
                if live
                    && ui
                        .button(if self.hold.is_none() { "Hold" } else { "Follow" })
                        .on_hover_text("Freeze the view only. Simulation continues.")
                        .clicked()
                {
                    if self.hold.is_some() {
                        self.resume()
                    } else {
                        self.hold = Some(self.count());
                        self.trigger = None;
                    }
                }
                if ui.button("−").on_hover_text("Zoom out").clicked() {
                    self.zoom(2., 0.5);
                }
                if ui.button("+").on_hover_text("Zoom in around cursor A or the center").clicked() {
                    let (lo, hi) = self.window.unwrap_or_else(|| self.bounds());
                    let anchor = self.cursors[0].filter(|t| (lo..=hi).contains(t));
                    self.zoom(0.5, 0.5);
                    if let (Some(t), Some((a, b))) = (anchor, self.window) {
                        let (first, last) = self.bounds();
                        let width = b - a;
                        let start = t.saturating_sub(width / 2).clamp(first, last - width);
                        self.window = Some((start, start + width));
                    }
                }
                if ui.button("Fit").clicked() {
                    self.resume();
                }
                ui.separator();
                for i in 0..2 {
                    if ui
                        .selectable_label(self.next == i, if i == 0 { "A" } else { "B" })
                        .on_hover_text("Click the plot to place this cursor")
                        .clicked()
                    {
                        self.next = i;
                    }
                }
                if ui.button("Clear").on_hover_text("Clear cursors and trigger").clicked() {
                    self.cursors = [None; 2];
                    self.next = 0;
                    self.trigger = None;
                    self.hit = None;
                }
                let digital = !matches!(self.data.channels[self.focus].1, Signal::Analog(_));
                for (name, rise) in [("Rise", true), ("Fall", false)] {
                    if ui
                        .add_enabled(digital, Button::selectable(self.trigger == Some(rise), name))
                        .on_hover_text(if live {
                            "Hold at the next observed edge on the selected lane"
                        } else {
                            "Find next edge after cursor A"
                        })
                        .clicked()
                    {
                        if live {
                            let armed = self.trigger == Some(rise);
                            self.resume();
                            self.trigger = (!armed).then_some(rise);
                        } else {
                            let from = self.cursors[0].map_or(0, |a| {
                                self.data.points.partition_point(|p| p.tick <= a).saturating_sub(1)
                            });
                            self.message.clear();
                            self.hit = None;
                            self.find_edge(from, rise);
                            if self.hit.is_none() {
                                self.message = "No further matching edge".into();
                            }
                        }
                    }
                }
                ui.separator();
                for format in [Export::Csv, Export::Vcd] {
                    if ui
                        .button(format.label())
                        .on_hover_text("Export visible channels and time range to the sketchbook")
                        .clicked()
                    {
                        self.export = Some(format);
                    }
                }
            })
        });
    }

    pub fn show(&mut self, ui: &mut Ui, live: bool) {
        if !self.available() {
            ui.weak("Waiting for captured signals…");
            return;
        }
        if !live {
            self.trigger = None;
        }
        self.toolbar(ui, live && !self.data.truncated);
        let (lo, hi) = self.window.unwrap_or_else(|| self.bounds());
        let hz = self.data.hz;
        let points = &self.data.points[..self.count()];
        let from = points.partition_point(|p| p.tick < lo);
        let end = points.partition_point(|p| p.tick <= hi);
        let (pin, signal) = &self.data.channels[self.focus];
        let mut stats = vec![pin.clone()];
        let gaps = points.iter().filter(|p| p.gap).count();
        if gaps > 0 {
            stats.push(format!("{gaps} gaps"));
        }
        if let [Some(a), Some(b)] = self.cursors {
            stats.push(format!("Δ {} · {} ticks", time(a.abs_diff(b), hz), a.abs_diff(b)));
        }
        let (a, b) = match self.cursors {
            [Some(a), Some(b)] => (lo.max(a.min(b)), hi.min(a.max(b))),
            _ => (lo, hi),
        };
        if self.data.host {
            stats.push("Host samples · pulses may be missed".into());
        }
        if a <= b
            && !self.data.host
            && !self.data.truncated
            && !self.failed
            && !matches!(signal, Signal::Analog(_))
        {
            // Keep the preceding value so an edge exactly on A is counted.
            let first = points.partition_point(|p| p.tick < a).saturating_sub(1);
            let span = &points[first..points.partition_point(|p| p.tick <= b)];
            if let Some((period, high)) = timing(*signal, span) {
                stats.push(format!(
                    "{:.3} Hz   T {}   HIGH {}   {:.2}% duty",
                    hz as f64 / period as f64,
                    time(period, hz),
                    time(high, hz),
                    100. * high as f64 / period as f64
                ));
            } else if let Some((high, duration)) = pulse(*signal, span) {
                stats.push(format!("{} pulse {}", if high { "HIGH" } else { "LOW" }, time(duration, hz)));
            } else {
                stats.push("Need a full rising-to-rising period".into());
            }
        }
        if matches!(signal, Signal::Analog(_)) {
            stats.push(if self.data.host { "Last queued solver block · mV" } else { "Solver input · mV" }.into());
        }
        if matches!(signal, Signal::Level(_)) {
            stats.push("GPIO level · unwired inputs may float".into());
        }
        if self.trigger.is_some() {
            stats.insert(0, "Armed".into());
        }
        if let Some(t) = self.hit {
            stats.insert(0, format!("Triggered {}", time(t, hz)));
        }
        if self.data.truncated || self.failed {
            let reason = if self.data.truncated && self.data.points.len() == embedded_lab::desktop::capture::LIMIT
            {
                "Incomplete capture · buffer full"
            } else {
                "Incomplete capture"
            };
            stats.insert(0, reason.into());
        }
        if !self.message.is_empty() {
            stats.push(self.message.clone());
        }
        let info = format!(
            "{}\n{} · {} ticks/s · {} records · {} gaps\n{}\nClick a lane to measure it. Click to set A/B. Hold Shift to bypass edge snapping.\nWheel to zoom, drag to pan.\nTiming uses the last complete period in view or between cursors.",
            stats.join("  ·  "),
            self.data.backend,
            hz,
            points.len(),
            gaps,
            self.identity
        );
        let color = if self.failed || self.data.truncated || self.data.host { AMBER } else { TEAL };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 16.;
            for (i, stat) in stats.iter().enumerate() {
                let label = if i == 0 { stat.clone() } else { format!("· {stat}") };
                ui.add(Label::new(RichText::new(label).color(color)).extend()).on_hover_text(&info);
            }
        });
        self.plot(ui, lo, hi, from.saturating_sub(1), end);
    }
}

pub fn fingerprint(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
