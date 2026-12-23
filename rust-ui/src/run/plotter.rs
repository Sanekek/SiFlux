//! Draws the numbers in the serial output as curves. One line is one sample. Values are separated
//! by commas, semicolons, tabs or spaces and may carry a `label:`. Other lines stay text.
use crate::theme::*;
use eframe::egui::*;
use embedded_lab::desktop::serial::LineEnd;
use std::{
    collections::{BTreeSet, VecDeque},
    fmt::Write,
};

mod view;

const MAX_CURVES: usize = 8;
const MAX_SAMPLES: usize = 200_000;
const MAX_NOTES: usize = 10_000;
const MAX_NAME: usize = 32;
const MAX_NOTE: usize = 200;
/// Checked for color blindness and contrast on [`PAPER`]. The order keeps neighbors apart.
const COLORS: [Color32; MAX_CURVES] = [
    rgb(0x199e8c),
    rgb(0xd08a2e),
    rgb(0x4f8df0),
    rgb(0xd9598c),
    rgb(0x6fa03a),
    rgb(0x9a6fe0),
    rgb(0xd9603f),
    rgb(0x1f9ac4),
];
/// The line did not mention this value. The curve goes on to the next one.
const ABSENT: f64 = f64::NAN;
/// A reading such as `nan`, or lost lines. The curve is interrupted.
const BREAK: f64 = f64::INFINITY;

struct Sample {
    /// Seconds since the start of the stream.
    at: f64,
    values: [f64; MAX_CURVES],
}

struct Curve {
    name: String,
    /// Most digits after the point that the sketch printed.
    decimals: usize,
}

/// A line of text between the numbers, or a message to the sketch.
struct Note {
    at: f64,
    text: String,
    sent: bool,
}

#[derive(Default)]
pub(super) struct Plotter {
    curves: Vec<Curve>,
    samples: VecDeque<Sample>,
    notes: VecDeque<Note>,
    /// Messages to the sketch that wait for its next line, because only lines have a time.
    outbox: Vec<String>,
    /// Names of hidden curves. They stay hidden in the next run.
    hidden: BTreeSet<String>,
    /// Time of the last line.
    now: f64,
    /// Stream position after the last line that was read.
    seen: u64,
    /// Line ends that wait for their bytes.
    ends: VecDeque<LineEnd>,
    /// Numbers came without times, so there is nothing to draw them against.
    untimed: bool,
    too_many: bool,
    view: view::View,
}

struct Value<'a> {
    name: Option<&'a str>,
    number: f64,
    decimals: usize,
}

fn number(token: &str) -> Option<(f64, usize)> {
    if token.eq_ignore_ascii_case("ovf") {
        return Some((BREAK, 0));
    }
    let value = token.parse::<f64>().ok()?;
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let decimals = token.split_once('.').map_or(0, |(_, rest)| digits(rest));
    Some(if value.abs() < 1e100 { (value, decimals.min(6)) } else { (BREAK, 0) })
}

/// The values of a line, or None when it is ordinary text.
fn values(line: &str) -> Option<Vec<Value<'_>>> {
    let mut out = Vec::new();
    for field in line.split([',', ';', '\t']) {
        // `Sensor 1: 5` has a name with a space, while `a:5 b:6` are two values.
        let mut name: Option<(usize, usize)> = None;
        let mut waiting = false;
        for word in field.split_whitespace() {
            let start = word.as_ptr() as usize - field.as_ptr() as usize;
            let mut token = word;
            if !waiting && let Some((label, rest)) = word.split_once(':') {
                name = Some((name.map_or(start, |(first, _)| first), start + label.len()));
                token = rest;
                waiting = true;
                if rest.is_empty() {
                    continue;
                }
            }
            match (number(token), name) {
                (Some((number, decimals)), Some((from, to))) if waiting => {
                    let name = &field[from..to];
                    // `12:30` is a time.
                    if !name.contains(|c: char| c.is_alphabetic() || c == '_') {
                        return None;
                    }
                    out.push(Value { name: Some(name), number, decimals });
                }
                (Some((number, decimals)), None) => out.push(Value { name: None, number, decimals }),
                _ if waiting => return None,
                (_, name_so_far) => {
                    name = Some((name_so_far.map_or(start, |(first, _)| first), start + word.len()));
                    continue;
                }
            }
            (name, waiting) = (None, false);
        }
        if name.is_some() {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn plain(line: &str) -> String {
    line.trim().chars().filter(|c| !c.is_control()).take(MAX_NOTE).collect()
}

impl Plotter {
    /// Forget the data, but not how the person looks at it.
    pub(super) fn restart(&mut self) {
        let hidden = std::mem::take(&mut self.hidden);
        *self = Self { hidden, view: self.view.restart(), ..Self::default() };
    }

    /// Hide everything so far. The stream goes on.
    fn clear(&mut self) {
        let (seen, ends, now) = (self.seen, std::mem::take(&mut self.ends), self.now);
        self.restart();
        (self.seen, self.ends, self.now) = (seen, ends, now);
    }

    fn push(&mut self, at: f64, values: [f64; MAX_CURVES]) {
        if self.samples.len() == MAX_SAMPLES {
            self.samples.pop_front();
            let first = self.samples.front().map_or(at, |s| s.at);
            while self.notes.front().is_some_and(|note| note.at < first) {
                self.notes.pop_front();
            }
        }
        self.samples.push_back(Sample { at, values });
    }

    fn note(&mut self, at: f64, text: String, sent: bool) {
        if self.notes.len() == MAX_NOTES {
            self.notes.pop_front();
        }
        self.notes.push_back(Note { at, text, sent });
    }

    /// Mark a message that went to the sketch.
    pub(super) fn sent(&mut self, message: &[u8]) {
        let text = plain(&String::from_utf8_lossy(message));
        self.outbox.push(if text.is_empty() { "Sent an empty line".into() } else { format!("Sent {text}") });
    }

    fn line(&mut self, line: &str, at: f64) {
        self.now = at;
        for message in std::mem::take(&mut self.outbox) {
            self.note(at, message, true);
        }
        let Some(values) = values(line) else {
            let text = plain(line);
            if !text.is_empty() {
                self.note(at, text, false);
            }
            return;
        };
        let mut row = [ABSENT; MAX_CURVES];
        for (i, value) in values.iter().enumerate() {
            let name = match value.name {
                Some(name) => name.chars().take(MAX_NAME).collect(),
                None if values.len() == 1 => "value".into(),
                None => format!("value {}", i + 1),
            };
            let slot = match self.curves.iter().position(|curve| curve.name == name) {
                Some(slot) => slot,
                None if self.curves.len() < MAX_CURVES => {
                    self.curves.push(Curve { name, decimals: 0 });
                    self.curves.len() - 1
                }
                None => {
                    self.too_many = true;
                    continue;
                }
            };
            let curve = &mut self.curves[slot];
            curve.decimals = curve.decimals.max(value.decimals);
            row[slot] = value.number;
        }
        if row.iter().any(|v| !v.is_nan()) {
            self.push(at, row);
        }
    }

    /// Read the complete lines that arrived since the last call. `bytes` is the end of a stream of
    /// `total` bytes.
    pub(super) fn feed(&mut self, total: u64, bytes: &[u8], ends: Vec<LineEnd>) {
        if total < self.seen {
            self.restart();
        }
        self.ends.extend(ends);
        let start = total.saturating_sub(bytes.len() as u64);
        // Lines got lost, and the first one that is left may be incomplete.
        let mut cut = start > self.seen;
        if cut {
            if !self.samples.is_empty() {
                self.push(self.now, [BREAK; MAX_CURVES]);
            }
            self.seen = start;
        }
        let Some(new) = bytes.get((self.seen - start) as usize..) else { return };
        for raw in new.split_inclusive(|byte| *byte == b'\n') {
            if raw.last() != Some(&b'\n') {
                break;
            }
            self.seen += raw.len() as u64;
            while self.ends.front().is_some_and(|(end, _)| *end < self.seen) {
                self.ends.pop_front();
            }
            let time = self.ends.front().copied().filter(|(end, _)| *end == self.seen);
            if std::mem::take(&mut cut) {
                continue;
            }
            let line = String::from_utf8_lossy(raw);
            match time {
                Some((_, micros)) => self.line(&line, micros as f64 / 1e6),
                None => self.untimed |= values(&line).is_some(),
            }
        }
    }

    fn csv(&self) -> String {
        let mut out = String::from("seconds");
        for curve in &self.curves {
            let _ = write!(out, ",\"{}\"", curve.name.replace('"', "\"\""));
        }
        out.push('\n');
        for sample in self.samples.iter().filter(|s| s.values != [BREAK; MAX_CURVES]) {
            let _ = write!(out, "{:.6}", sample.at);
            for value in &sample.values[..self.curves.len()] {
                out.push(',');
                if value.is_finite() {
                    let _ = write!(out, "{value}");
                }
            }
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests;
