//! The logic analyzer shows the signals of a run on one time axis. It keeps the clock of the
//! simulator, so times are exact, and never scores anything.
use crate::{Result, theme::*};
use eframe::egui::*;
use embedded_lab::desktop::{
    Sample,
    capture::{Capture, Channel, Point, Signal},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
};

mod export;
mod view;
pub(crate) use export::Export;

/// Changes of all signals together. The busiest signal loses its oldest ones first, so that the
/// others keep the whole run. A paused view keeps what it shows.
const LIMIT: usize = 500_000;

/// A signal has this value until its next change.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Change {
    tick: u64,
    /// HIGH is 1, and voltages are in millivolts. None if nothing drives the pin or knows its level.
    value: Option<u16>,
}

struct Track {
    channel: Channel,
    color: Color32,
    changes: VecDeque<Change>,
    /// The level between pulses.
    rest: Option<u16>,
    /// The last value that was known.
    known: Option<u16>,
    /// It had different values in this run.
    moved: bool,
}

/// The time around a moment in which a signal kept its level.
#[derive(Debug, PartialEq)]
struct Pulse {
    value: Option<u16>,
    /// The edges around it, if they were recorded.
    from: Option<u64>,
    to: Option<u64>,
    /// Ticks between two equal edges, one of them on this pulse.
    period: Option<u64>,
}

impl Track {
    fn new(channel: Channel) -> Self {
        let color = match channel.signal {
            Signal::Output(_) => TEAL,
            Signal::Input(_) | Signal::Analog(_) => SIM,
            Signal::Level(_) => MUTED,
        };
        Self { channel, color, changes: VecDeque::new(), rest: None, known: None, moved: false }
    }

    fn name(&self) -> &str {
        if self.channel.part.is_empty() { &self.channel.pin } else { &self.channel.part }
    }

    fn is_analog(&self) -> bool {
        matches!(self.channel.signal, Signal::Analog(_))
    }

    /// Returns whether it is a change.
    fn push(&mut self, tick: u64, value: Option<u16>) -> bool {
        if self.changes.back().is_some_and(|last| last.value == value) {
            return false;
        }
        if value.is_some() {
            self.moved |= self.known.is_some_and(|known| Some(known) != value);
            self.known = value;
            // A sketch may start with an output on, but an input starts as nobody touches it.
            let output = matches!(self.channel.signal, Signal::Output(_));
            self.rest = self.rest.or(if output { Some(0) } else { value });
        }
        self.changes.push_back(Change { tick, value });
        true
    }

    /// The change that gave the signal its value at this time.
    fn at(&self, tick: u64) -> Option<usize> {
        self.changes.partition_point(|change| change.tick <= tick).checked_sub(1)
    }

    fn value(&self, tick: u64) -> Option<u16> {
        self.changes[self.at(tick)?].value
    }

    /// Changes before and after this time that nobody needs to read a pulse in it, or the last value.
    fn spare(&self, [from, to]: [u64; 2]) -> [Range<usize>; 2] {
        // A pulse needs its edges and one more for the period.
        let before = self.at(from).unwrap_or(0).saturating_sub(2);
        let after = self.changes.partition_point(|change| change.tick <= to) + 2;
        // The next one stays to say that those after it are missing.
        let after = (after + 1).min(self.changes.len());
        [0..before, after..self.changes.len().saturating_sub(1).max(after)]
    }

    /// The time of a change between two known levels.
    fn edge(&self, i: usize) -> Option<u64> {
        let (before, change) = (self.changes.get(i.checked_sub(1)?)?, self.changes.get(i)?);
        (before.value.is_some() && change.value.is_some()).then_some(change.tick)
    }

    fn pulse(&self, i: usize) -> Pulse {
        let [before, from, to, after] =
            [i.checked_sub(1), Some(i), Some(i + 1), Some(i + 2)].map(|i| self.edge(i?));
        let period = from.zip(to).and_then(|(from, to)| match (after, before) {
            (Some(after), _) => Some(after - from),
            (_, Some(before)) => Some(to - before),
            _ => None,
        });
        Pulse { value: self.changes[i].value, from, to, period }
    }
}

fn value(signal: Signal, sample: &Sample) -> Option<u16> {
    match signal {
        Signal::Analog(i) => sample.adc_mv.map(|mv| mv[i]),
        Signal::Output(n) if sample.outputs & (1 << n) == 0 => None,
        Signal::Level(n) | Signal::Input(n) | Signal::Output(n) => Some((sample.levels >> n & 1) as u16),
    }
}

#[derive(Default)]
pub(crate) struct Analyzer {
    tracks: Vec<Track>,
    backend: String,
    /// Ticks per second.
    hz: u64,
    /// Computer time instead of simulated time. Changes between two looks at the pins are missing.
    host: bool,
    /// Time of the first and the last point.
    first: u64,
    now: u64,
    /// Pins that the person wants to see or not, instead of those that change. They stay for the
    /// next run.
    choice: BTreeMap<String, bool>,
    view: view::View,
    /// Identifies what ran.
    pub identity: String,
    pub open: bool,
    pub export: Option<Export>,
    /// An error ended the run.
    pub failed: bool,
    /// A finished check instead of a run.
    replay: bool,
    /// The check recorded more than this.
    partial: bool,
}

impl Analyzer {
    /// Forget the signals, but not how the person looks at them.
    pub(super) fn restart(&mut self) {
        let choice = std::mem::take(&mut self.choice);
        *self = Self { choice, view: self.view.restart(self.replay), ..Self::default() };
    }

    pub fn available(&self) -> bool {
        self.tracks.iter().any(|track| !track.changes.is_empty())
    }

    pub fn contains(&self, pin: &str) -> bool {
        !self.replay && self.tracks.iter().any(|track| track.channel.pin == pin)
    }

    /// Show this pin, even if it never changed.
    pub fn select(&mut self, pin: &str) {
        if let Some(i) = self.tracks.iter().position(|track| track.channel.pin == pin) {
            self.set_shown(i, true);
            self.view.reveal(i);
            self.open = true;
        }
    }

    /// Put the pins that the person watches first.
    pub fn prioritize(&mut self, board: &str, watch: &BTreeSet<String>) {
        self.tracks.sort_by_key(|track| !watch.contains(&format!("{board}/{}", track.channel.pin)));
    }

    /// Give the signals the colors of their wires. The others keep theirs.
    pub fn tint(&mut self, wire: impl Fn(&str) -> Option<Color32>) {
        for track in &mut self.tracks {
            track.color = wire(&track.channel.pin).unwrap_or(track.color);
        }
    }

    /// The signals on screen: those that changed, unless the person decided otherwise.
    fn shown(&self) -> Vec<usize> {
        let shown = |track: &Track| self.choice.get(&track.channel.pin).copied().unwrap_or(track.moved);
        (0..self.tracks.len()).filter(|i| shown(&self.tracks[*i])).collect()
    }

    fn set_shown(&mut self, i: usize, shown: bool) {
        let track = &self.tracks[i];
        if track.moved == shown {
            self.choice.remove(&track.channel.pin);
        } else {
            self.choice.insert(track.channel.pin.clone(), shown);
        }
    }

    fn seconds(&self, tick: u64) -> f64 {
        tick as f64 / self.hz.max(1) as f64
    }

    fn tick(&self, seconds: f64) -> u64 {
        ((seconds * self.hz as f64).round().max(0.) as u64).clamp(self.first, self.now)
    }

    /// The tick that lasts at this time.
    fn begun(&self, seconds: f64) -> u64 {
        ((seconds * self.hz as f64).max(0.) as u64).clamp(self.first, self.now)
    }

    pub fn append(&mut self, batch: Capture) {
        let Some(first) = batch.points.first() else { return };
        if self.tracks.is_empty() {
            self.tracks = batch.channels.into_iter().map(Track::new).collect();
            (self.backend, self.hz, self.host) = (batch.backend, batch.hz, batch.host);
            (self.first, self.now) = (first.tick, first.tick);
        }
        for Point { tick, sample, gap } in batch.points {
            if gap && tick > self.now + 1 {
                self.tracks.iter_mut().for_each(|track| {
                    track.push(self.now + 1, None);
                });
            }
            self.now = tick;
            for i in 0..self.tracks.len() {
                let track = &mut self.tracks[i];
                if track.push(tick, value(track.channel.signal, &sample))
                    && track.edge(track.changes.len() - 1).is_some()
                {
                    let high = track.known == Some(1);
                    self.changed(i, high);
                }
            }
        }
        self.trim(LIMIT);
    }

    fn trim(&mut self, limit: usize) {
        let mut held = self.held();
        while self.tracks.iter().map(|track| track.changes.len()).sum::<usize>() > limit {
            let spare = self.tracks.iter_mut().map(|track| (track.spare(held), track));
            let Some(([before, after], busiest)) =
                spare.max_by_key(|([before, after], _)| before.len() + after.len())
            else {
                return;
            };
            // Not one by one, because that would move the others every time.
            let part =
                |spare: Range<usize>| spare.start..spare.start + (limit / 16).clamp(1, spare.len().div_ceil(2));
            if !before.is_empty() {
                busiest.changes.drain(part(before));
            } else if !after.is_empty() {
                busiest.changes[after.start - 1].value = None;
                busiest.changes.drain(part(after));
            } else if held != [self.now; 2] {
                // The view alone is too much.
                held = [self.now; 2];
            } else {
                return;
            }
        }
    }

    /// Load the trace of a check that did not record a capture.
    pub fn measurement(&mut self, m: &Value) {
        let (Some(hz), Some(events)) = (m["clock_hz"].as_u64().filter(|&n| n > 0), m["events"].as_array()) else {
            return;
        };
        if !self.tracks.is_empty() {
            return;
        }
        let pin = if m["pin"] == "GPIO13" { "GPIO13" } else { "D13" };
        let mut points: Vec<Point> = vec![];
        for e in events {
            let (Some(tick), Some(high), Some(output)) =
                (e["cycle"].as_u64(), e["high"].as_bool(), e["output"].as_bool())
            else {
                return;
            };
            if tick == u64::MAX || points.last().is_some_and(|p| p.tick >= tick) {
                return;
            }
            let sample = Sample {
                ready: true,
                levels: u128::from(high) << 13,
                outputs: u128::from(output) << 13,
                adc_mv: None,
            };
            points.push(Point { tick, gap: false, sample });
        }
        self.partial = m["truncated"] == true || m["omitted"].as_u64() != Some(0);
        if !self.partial
            && let Some(end) = m["end_exclusive"].as_u64()
            && let Some(&last) = points.last()
            && end > last.tick + 1
        {
            points.push(Point { tick: end - 1, ..last });
        }
        if self.identity.is_empty() {
            self.identity = fingerprint(m.to_string().as_bytes());
        }
        self.replay = true;
        self.view.fit();
        self.append(Capture {
            backend: m["backend"].as_str().unwrap_or("Recorded trace").into(),
            hz,
            channels: vec![Channel { pin: pin.into(), part: String::new(), signal: Signal::Output(13) }],
            points,
            ..Default::default()
        });
    }
}

pub fn fingerprint(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
