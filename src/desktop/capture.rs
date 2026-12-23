//! Desktop-only observation stream. No UI frame times or scoring decisions.
use super::{Operation, Panel, Sample};
use crate::process::Control;
use std::io;
#[cfg(target_os = "linux")]
use std::time::Instant;

pub const LIMIT: usize = 65_536;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Unassigned GPIO in a pin probe. Inputs may float.
    Level(u8),
    Input(u8),
    Output(u8),
    Analog(usize),
}

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub tick: u64,
    pub sample: Sample,
    pub gap: bool,
}

#[derive(Clone, Default)]
pub struct Capture {
    pub channels: Vec<(String, Signal)>,
    pub backend: String,
    pub hz: u64,
    pub host: bool,
    pub points: Vec<Point>,
    pub truncated: bool,
}

impl Operation {
    /// Transfer ownership of newly published points without waiting for a simulator.
    pub fn take_capture(&self) -> Option<Capture> {
        let mut q = self.0.capture.try_lock().ok()?;
        if q.points.is_empty() && !q.truncated {
            return None;
        }
        let points = std::mem::take(&mut q.points);
        let mut batch = q.clone();
        batch.points = points;
        q.truncated = false;
        Some(batch)
    }
}

/// Fills the capture of one run. It stops at `LIMIT` points.
pub(crate) struct Recorder<'a> {
    control: &'a Control,
    total: usize,
    full: bool,
    #[cfg(target_os = "linux")]
    poll: Poll,
}

/// Host time of the points taken by polling.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Poll {
    start: Option<Instant>,
    last: Option<u64>,
    paused: bool,
}

impl<'a> Recorder<'a> {
    /// `hz` is the clock of the points. Without it they are polled in host time.
    pub fn new(
        control: &'a Control,
        plan: &Panel,
        backend: &str,
        board: &str,
        probe: bool,
        hz: Option<u64>,
    ) -> io::Result<Self> {
        let esp = crate::design::esp_gpio(board);
        let prefix = if esp.is_some() { "GPIO" } else { "D" };
        let mut channels = vec![];
        for c in plan.inputs.values() {
            channels.push((format!("{prefix}{}", c.pin), Signal::Input(c.pin)));
        }
        for &n in plan.outputs.values() {
            channels.push((format!("{prefix}{n}"), Signal::Output(n)));
        }
        for device in plan.devices.values() {
            let output = device.output();
            channels.push((format!("{prefix}{output}"), Signal::Output(output)));
            if let Some(input) = device.input() {
                channels.push((format!("{prefix}{input}"), Signal::Input(input)));
            }
        }
        if let Some(adc) = &plan.adc {
            for i in 0..16 {
                if adc.mask & (1 << i) != 0 {
                    let name = adc.gpios.get(i).map_or_else(|| format!("A{i}"), |n| format!("GPIO{n}"));
                    channels.push((name, Signal::Analog(i)));
                }
            }
        }
        if probe {
            let mask = esp.map_or_else(
                || (1u128 << crate::design::gpio_count(board).unwrap_or(0)) - 1,
                |(valid, _)| u128::from(valid),
            );
            for n in 0..128 {
                if mask & (1u128 << n) != 0 {
                    let name = format!("{prefix}{n}");
                    if !channels.iter().any(|(label, _)| *label == name) {
                        channels.push((name, Signal::Level(n)));
                    }
                }
            }
        }
        channels.sort_by_key(|(_, s)| match s {
            Signal::Input(n) => (0, *n),
            Signal::Output(n) => (1, *n),
            Signal::Analog(i) => (2, *i as u8),
            Signal::Level(n) => (3, *n),
        });
        channels.dedup();
        let full = channels.is_empty();
        *control.capture.lock().map_err(|_| io::Error::other("Capture unavailable"))? = Capture {
            channels,
            backend: format!("{backend} · {board}"),
            hz: hz.unwrap_or(1_000_000),
            host: hz.is_none(),
            ..Default::default()
        };
        Ok(Self {
            control,
            total: 0,
            full,
            #[cfg(target_os = "linux")]
            poll: Poll::default(),
        })
    }

    /// Whether more points are wanted.
    pub fn is_open(&self) -> bool {
        !self.full
    }

    /// Add points in time order.
    pub fn append(&mut self, points: impl IntoIterator<Item = Point>) -> io::Result<()> {
        let mut points = points.into_iter().peekable();
        if self.full || points.peek().is_none() {
            return Ok(());
        }
        let mut capture = self.control.capture.lock().map_err(|_| io::Error::other("Capture unavailable"))?;
        let before = capture.points.len();
        capture.points.extend(points.by_ref().take(LIMIT - self.total));
        self.total += capture.points.len() - before;
        self.full = points.next().is_some();
        capture.truncated |= self.full;
        Ok(())
    }

    /// Add what QEMU last published, in host time.
    #[cfg(target_os = "linux")]
    pub fn poll(&mut self, sample: Sample, command: u128) -> io::Result<()> {
        if !sample.ready {
            return Ok(());
        }
        if command & 3 != 0 {
            self.poll.paused = true;
            return Ok(());
        }
        self.poll_at(sample, Instant::now())
    }

    #[cfg(target_os = "linux")]
    fn poll_at(&mut self, sample: Sample, now: Instant) -> io::Result<()> {
        let tick = now.duration_since(*self.poll.start.get_or_insert(now)).as_micros() as u64;
        if self.poll.last.is_some_and(|t| t >= tick) {
            return Ok(());
        }
        let gap = self.poll.paused || self.poll.last.is_some_and(|t| tick - t > 50_000);
        self.poll.paused = false;
        self.poll.last = Some(tick);
        self.append([Point { tick, sample, gap }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn host_polls_label_valid_channels_and_break_at_pauses() -> crate::Result<()> {
        let op = Operation::default();
        let mut panel = Panel::default();
        panel.outputs.insert("red".into(), 13);
        let mut r = Recorder::new(&op.0, &panel, "test", "uno", true, None)?;
        let sample = Sample { ready: true, ..Default::default() };
        let now = Instant::now();
        r.poll(Sample::default(), 0)?;
        assert!(op.take_capture().is_none());
        r.poll_at(sample, now)?;
        r.poll_at(sample, now)?;
        r.poll(sample, 2)?;
        r.poll_at(sample, now + std::time::Duration::from_millis(10))?;
        r.poll_at(sample, now + std::time::Duration::from_millis(80))?;
        let c = op.take_capture().unwrap();
        assert!(c.host && c.hz == 1_000_000);
        assert_eq!(c.channels.len(), 20);
        assert_eq!(c.channels[0], ("D13".into(), Signal::Output(13)));
        assert_eq!(c.channels[1], ("D0".into(), Signal::Level(0)));
        assert_eq!(
            c.points.iter().map(|p| (p.tick, p.gap)).collect::<Vec<_>>(),
            [(0, false), (10000, true), (80000, true)]
        );
        assert!(op.take_capture().is_none());
        Ok(())
    }

    #[test]
    fn a_full_capture_says_so_once_and_keeps_its_start() -> crate::Result<()> {
        let op = Operation::default();
        assert!(!Recorder::new(&op.0, &Panel::default(), "test", "uno", false, Some(1))?.is_open());
        let mut panel = Panel::default();
        panel.outputs.insert("red".into(), 69);
        let mut r = Recorder::new(&op.0, &panel, "test", "mega2560", false, Some(16_000_000))?;
        let point = |tick| Point { tick, sample: Sample { levels: 1 << 69, ..Default::default() }, gap: false };
        r.append([])?;
        assert!(op.take_capture().is_none());
        r.append((0..10).map(point))?;
        let first = op.take_capture().unwrap();
        assert_eq!((first.points.len(), first.hz, first.host, first.truncated), (10, 16_000_000, false, false));
        assert_eq!(first.points[9].sample.levels, 1 << 69);
        r.append((10..LIMIT as u64).map(point))?;
        assert!(r.is_open());
        assert_eq!(op.take_capture().unwrap().points.last().unwrap().tick, LIMIT as u64 - 1);
        r.append([point(LIMIT as u64)])?;
        assert!(!r.is_open());
        let last = op.take_capture().unwrap();
        assert!(last.points.is_empty() && last.truncated);
        r.append([point(LIMIT as u64 + 1)])?;
        assert!(op.take_capture().is_none());
        Ok(())
    }
}
