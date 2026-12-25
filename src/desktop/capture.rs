//! Desktop-only observation stream. No UI frame times or scoring decisions.
use super::{Operation, Panel, Sample};
use crate::process::Control;
use std::io;
#[cfg(target_os = "linux")]
use std::time::Instant;

/// Points that wait for the desktop.
const WAITING: usize = 65_536;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Unassigned GPIO in a pin probe. Inputs may float.
    Level(u8),
    Input(u8),
    Output(u8),
    Analog(usize),
}

/// One signal of a capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    /// As the board calls it, for example D2.
    pub pin: String,
    /// The part on the pin, with its terminal if it uses several pins. Empty if there is none.
    pub part: String,
    pub signal: Signal,
}

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub tick: u64,
    pub sample: Sample,
    /// Nothing is known about the time since the point before.
    pub gap: bool,
}

#[derive(Clone, Default)]
pub struct Capture {
    pub channels: Vec<Channel>,
    pub backend: String,
    pub hz: u64,
    pub host: bool,
    pub points: Vec<Point>,
}

impl Operation {
    /// Transfer ownership of newly published points without waiting for a simulator.
    pub fn take_capture(&self) -> Option<Capture> {
        let mut q = self.0.capture.try_lock().ok()?;
        if q.points.is_empty() {
            return None;
        }
        let points = std::mem::take(&mut q.points);
        let mut batch = q.clone();
        batch.points = points;
        Some(batch)
    }
}

/// Fills the capture of one run.
pub(crate) struct Recorder<'a> {
    control: &'a Control,
    /// There are signals to record.
    open: bool,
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
        let esp = crate::design::chip_gpio(board);
        let prefix = crate::boards::find(board).map_or("D", |board| board.family().pin_prefix());
        // As printed on the board, like everywhere else.
        let kind = crate::design::wiring_kind(board).unwrap_or_default();
        let named = |pin: String| crate::design::printed_name(&kind, &pin).map_or(pin.clone(), Into::into);
        let mut channels = vec![];
        let mut add = |pin: String, part: String, signal| {
            let pin = named(pin);
            // Displays can share a pin.
            match channels.iter_mut().find(|channel: &&mut Channel| channel.pin == pin) {
                Some(channel) => channel.part += &format!(", {part}"),
                None => channels.push(Channel { pin, part, signal }),
            }
        };
        for (part, c) in &plan.inputs {
            add(format!("{prefix}{}", c.pin), part.clone(), Signal::Input(c.pin));
        }
        for (part, &n) in &plan.outputs {
            add(format!("{prefix}{n}"), part.clone(), Signal::Output(n));
        }
        for (part, device) in &plan.devices {
            let outputs = device.outputs().into_iter().map(|(terminal, pin)| (terminal, pin, Signal::Output(pin)));
            let input = device.input().map(|(terminal, pin)| (terminal, pin, Signal::Input(pin)));
            let signals: Vec<_> = outputs.chain(input).collect();
            for &(terminal, pin, signal) in &signals {
                let name = if signals.len() == 1 { part.clone() } else { format!("{part} {terminal}") };
                add(format!("{prefix}{pin}"), name, signal);
            }
        }
        if let Some(adc) = &plan.adc {
            for i in (0..16).filter(|i| adc.mask & (1 << i) != 0) {
                let pin = adc.gpios.get(i).map_or_else(|| format!("A{i}"), |n| format!("GPIO{n}"));
                let part = adc.part(&pin).unwrap_or_default().to_owned();
                add(pin, part, Signal::Analog(i));
            }
        }
        if probe {
            let mask = esp.map_or_else(
                || (1u128 << crate::design::gpio_count(board).unwrap_or(0)) - 1,
                |(valid, _)| u128::from(valid),
            );
            for n in 0..128 {
                if mask & (1u128 << n) != 0 {
                    let pin = named(format!("{prefix}{n}"));
                    if !channels.iter().any(|channel| channel.pin == pin) {
                        channels.push(Channel { pin, part: String::new(), signal: Signal::Level(n) });
                    }
                }
            }
        }
        // What the sketch reads comes before what it drives.
        channels.sort_by_key(|channel| match channel.signal {
            Signal::Input(n) => (0, n),
            Signal::Analog(i) => (1, i as u8),
            Signal::Output(n) => (2, n),
            Signal::Level(n) => (3, n),
        });
        let open = !channels.is_empty();
        *control.capture.lock().map_err(|_| io::Error::other("Capture unavailable"))? = Capture {
            channels,
            backend: format!("{backend} · {board}"),
            hz: hz.unwrap_or(1_000_000),
            host: hz.is_none(),
            ..Default::default()
        };
        Ok(Self {
            control,
            open,
            #[cfg(target_os = "linux")]
            poll: Poll::default(),
        })
    }

    /// Whether points are wanted.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Add points in time order. If the desktop takes none for long, the oldest ones make room.
    pub fn append(&mut self, points: impl IntoIterator<Item = Point>) -> io::Result<()> {
        let mut points = points.into_iter().peekable();
        if !self.open || points.peek().is_none() {
            return Ok(());
        }
        let waiting =
            &mut self.control.capture.lock().map_err(|_| io::Error::other("Capture unavailable"))?.points;
        for point in points {
            if waiting.len() == WAITING {
                waiting.drain(..WAITING / 2);
                waiting[0].gap = true;
            }
            waiting.push(point);
        }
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
        panel.outputs.insert("rgb.R".into(), 13);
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
        let first: Vec<_> = c.channels.iter().map(|c| (&*c.pin, &*c.part, c.signal)).take(2).collect();
        assert_eq!(first, [("D13", "rgb.R", Signal::Output(13)), ("D0", "", Signal::Level(0))]);
        assert_eq!(
            c.points.iter().map(|p| (p.tick, p.gap)).collect::<Vec<_>>(),
            [(0, false), (10000, true), (80000, true)]
        );
        assert!(op.take_capture().is_none());
        Ok(())
    }

    #[test]
    fn channels_have_the_names_on_the_board() -> crate::Result<()> {
        let op = Operation::default();
        let mut panel = Panel::default();
        panel.outputs.insert("red".into(), 48);
        let _ = Recorder::new(&op.0, &panel, "test", "nano-esp32", true, None)?;
        let channels = op.0.capture.lock().unwrap().channels.clone();
        let of = |pin: &str| channels.iter().filter(|c| c.pin == pin).map(|c| (&*c.part, c.signal)).collect();
        let found: Vec<Vec<_>> = ["D13", "A0", "GPIO46", "GPIO48"].map(of).into();
        // The red part of its RGB LED has no name at the edge.
        assert_eq!(
            found,
            [
                vec![("red", Signal::Output(48))],
                vec![("", Signal::Level(1))],
                vec![("", Signal::Level(46))],
                vec![]
            ]
        );
        Ok(())
    }

    #[test]
    fn the_newest_points_stay_when_the_desktop_takes_none() -> crate::Result<()> {
        let op = Operation::default();
        assert!(!Recorder::new(&op.0, &Panel::default(), "test", "uno", false, Some(1))?.is_open());
        let mut panel = Panel::default();
        panel.outputs.insert("red".into(), 69);
        let mut r = Recorder::new(&op.0, &panel, "test", "mega2560", false, Some(16_000_000))?;
        let point = |tick| Point { tick, sample: Sample { levels: 1 << 69, ..Default::default() }, gap: false };
        r.append([])?;
        assert!(r.is_open() && op.take_capture().is_none());
        r.append((0..10).map(point))?;
        let first = op.take_capture().unwrap();
        assert_eq!((first.points.len(), first.hz, first.host), (10, 16_000_000, false));
        assert_eq!(first.points[9].sample.levels, 1 << 69);
        // Points that the desktop took leave room for as many again.
        let limit = WAITING as u64;
        r.append((10..10 + limit).map(point))?;
        assert!(op.take_capture().unwrap().points.iter().all(|p| !p.gap));
        r.append((0..=limit).map(point))?;
        let kept = op.take_capture().unwrap().points;
        assert_eq!((kept[0].tick, kept[0].gap), (limit / 2, true));
        assert!(kept[1..].iter().all(|p| !p.gap) && kept.last().unwrap().tick == limit);
        assert!(op.take_capture().is_none());
        Ok(())
    }
}
