//! Desktop-only observation stream. No UI frame times or scoring decisions.
use super::{Operation, Sample};

pub const LIMIT: usize = 65_536;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Unassigned GPIO in a host-sampled pin probe. Inputs may float.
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

#[cfg(target_os = "linux")]
mod linux {
    use super::super::{Control, Panel};
    use super::*;
    use std::{fs::File, io, os::unix::fs::FileExt, time::Instant};

    // tools/interactive.c publishes a count only after writing whole records.
    const COUNT: u64 = 8904;
    const ROW: usize = 72;
    pub(crate) struct Recorder<'a> {
        control: &'a Control,
        start: Option<Instant>,
        last: Option<u64>,
        total: usize,
        paused: bool,
        full: bool,
        adc: bool,
    }

    impl<'a> Recorder<'a> {
        pub(crate) fn new(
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
            let empty = channels.is_empty();
            *control.capture.lock().map_err(|_| io::Error::other("Capture unavailable"))? = Capture {
                channels,
                backend: format!("{backend} · {board}"),
                hz: hz.unwrap_or(1_000_000),
                host: hz.is_none(),
                ..Default::default()
            };
            Ok(Self {
                control,
                start: None,
                last: None,
                total: 0,
                paused: false,
                full: empty,
                adc: plan.adc.is_some(),
            })
        }
        fn publish(&mut self, points: Vec<Point>, full: bool) -> io::Result<()> {
            let mut q = self.control.capture.lock().map_err(|_| io::Error::other("Capture unavailable"))?;
            self.total += points.len();
            self.full = full;
            q.truncated = full;
            q.points.extend(points);
            Ok(())
        }
        pub(crate) fn poll(&mut self, sample: Sample, command: u128) -> io::Result<()> {
            if self.full || !sample.ready {
                return Ok(());
            }
            if command & 3 != 0 {
                self.paused = true;
                return Ok(());
            }
            self.poll_at(sample, Instant::now())
        }
        fn poll_at(&mut self, sample: Sample, now: Instant) -> io::Result<()> {
            let tick = now.duration_since(*self.start.get_or_insert(now)).as_micros() as u64;
            if self.last.is_some_and(|t| t >= tick) {
                return Ok(());
            }
            if self.total == LIMIT {
                return self.publish(vec![], true);
            }
            let gap = self.paused || self.last.is_some_and(|t| tick - t > 50_000);
            self.paused = false;
            self.last = Some(tick);
            self.publish(vec![Point { tick, sample, gap }], false)
        }
        pub(crate) fn enable(file: &File) -> io::Result<()> {
            file.set_len(COUNT + 8)
        }
        pub(crate) fn read(&mut self, file: &File) -> io::Result<()> {
            if self.full {
                return Ok(());
            }
            let mut bytes = [0; 8];
            file.read_exact_at(&mut bytes, COUNT)?;
            let count = u64::from_le_bytes(bytes);
            let full = count >> 63 != 0;
            let end = (count & (u64::MAX >> 1)) as usize;
            if !(self.total..=LIMIT).contains(&end) || full && end != LIMIT {
                return Err(io::Error::other("Invalid AVR capture count"));
            }
            if end == self.total && !full {
                return Ok(());
            }
            let mut buf = vec![0; ROW * (end - self.total)];
            file.read_exact_at(&mut buf, COUNT + 8 + (ROW * self.total) as u64)?;
            let mut points = Vec::with_capacity(end - self.total);
            for b in buf.as_chunks::<ROW>().0 {
                let tick = u64::from_le_bytes(std::array::from_fn(|i| b[i]));
                if tick > 1_000_000_000_000_000
                    || self.last.is_some_and(|t| tick <= t)
                    || self.last.is_none() && tick != 0
                {
                    return Err(io::Error::other("Invalid AVR capture timestamp"));
                }
                self.last = Some(tick);
                let sample = Sample {
                    ready: true,
                    levels: u128::from_le_bytes(std::array::from_fn(|i| b[8 + i])),
                    outputs: u128::from_le_bytes(std::array::from_fn(|i| b[24 + i])),
                    adc_mv: self
                        .adc
                        .then(|| std::array::from_fn(|i| u16::from_le_bytes([b[40 + i * 2], b[41 + i * 2]]))),
                };
                points.push(Point { tick, sample, gap: false });
            }
            self.publish(points, full)
        }
    }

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
    fn append_only_protocol_checks_lengths_order_wide_masks_and_loss() -> crate::Result<()> {
        let op = Operation::default();
        let mut panel = Panel::default();
        panel.outputs.insert("red".into(), 69);
        let mut r = Recorder::new(&op.0, &panel, "test", "mega2560", false, Some(16_000_000))?;
        let path = std::env::temp_dir().join(crate::live::new_id("capture µ")?);
        let f = File::options().create_new(true).read(true).write(true).open(&path)?;
        std::fs::remove_file(path)?;
        Recorder::enable(&f)?;
        r.read(&f)?;
        assert!(op.take_capture().is_none());
        f.write_all_at(&1u64.to_le_bytes(), COUNT)?;
        assert!(r.read(&f).is_err());
        let mut row = [0; ROW];
        row[16] = 32;
        f.write_all_at(&row, COUNT + 8)?;
        r.read(&f)?;
        assert_eq!(op.take_capture().unwrap().points[0].sample.levels, 1 << 69);
        r.read(&f)?;
        assert!(op.take_capture().is_none());
        for n in [0, 65537, u64::MAX] {
            f.write_all_at(&n.to_le_bytes(), COUNT)?;
            assert!(r.read(&f).is_err());
        }
        f.write_all_at(&row, COUNT + 8 + ROW as u64)?;
        f.write_all_at(&2u64.to_le_bytes(), COUNT)?;
        assert!(r.read(&f).is_err());
        r.total = LIMIT;
        f.write_all_at(&((1u64 << 63) | LIMIT as u64).to_le_bytes(), COUNT)?;
        r.read(&f)?;
        assert!(op.take_capture().unwrap().truncated);
        Ok(())
    }
}
#[cfg(target_os = "linux")]
pub(crate) use linux::Recorder;
