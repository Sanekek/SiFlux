//! What assistants get to know about a build or simulation, and how long theirs may run.
use super::{Monitor, build_view::Severity};
use crate::assistant::{calculate::Case, hide::Cover};
use embedded_lab::desktop::{
    Sample,
    capture::{Capture, Channel, Signal},
    display::Picture,
    rename_folders,
};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Serial text and compiler messages beyond this are left out, from the middle.
const TEXT: usize = 8000;
/// Warnings and errors beyond this are only counted.
const MESSAGES: usize = 20;
/// What stays at a level for longer than the sketch needs to start is no signal.
const SETTLED: f64 = 0.05;
/// How long the check of a sketch without wiring takes, in simulated seconds.
const CHECK: f64 = 4.;

struct Track {
    channel: Channel,
    changes: u64,
    rises: u64,
    /// Ticks at a high level, and all that are known.
    high: u64,
    known: u64,
    level: Option<bool>,
    millivolts: Option<(u16, u16, u16)>,
}

/// What the pins did during a run.
#[derive(Default)]
pub(super) struct Signals {
    hz: u64,
    host: bool,
    first: u64,
    last: u64,
    tracks: Vec<Track>,
}

/// The level of a digital pin, or nothing if the sketch leaves an output alone.
fn level(signal: Signal, sample: &Sample) -> Option<bool> {
    match signal {
        Signal::Input(pin) => Some(sample.levels >> pin & 1 != 0),
        Signal::Output(pin) => (sample.outputs >> pin & 1 != 0).then_some(sample.levels >> pin & 1 != 0),
        Signal::Analog(_) => None,
    }
}

impl Signals {
    pub(super) fn follow(&mut self, batch: &Capture) {
        let Some(first) = batch.points.first() else { return };
        if self.tracks.is_empty() {
            (self.hz, self.host) = (batch.hz.max(1), batch.host);
            (self.first, self.last) = (first.tick, first.tick);
            let track = |channel: &Channel| Track {
                channel: channel.clone(),
                changes: 0,
                rises: 0,
                high: 0,
                known: 0,
                level: None,
                millivolts: None,
            };
            self.tracks = batch.channels.iter().map(track).collect();
        }
        for point in &batch.points {
            let passed = if point.gap { 0 } else { point.tick.saturating_sub(self.last) };
            self.last = point.tick;
            for track in &mut self.tracks {
                if let Some(high) = track.level {
                    track.known += passed;
                    track.high += passed * u64::from(high);
                }
                let level = level(track.channel.signal, &point.sample);
                if let (Some(before), Some(now)) = (track.level, level)
                    && before != now
                {
                    track.changes += 1;
                    track.rises += u64::from(now);
                }
                track.level = level;
                if let (Signal::Analog(input), Some(row)) = (track.channel.signal, point.sample.adc_mv) {
                    let now = row[input.min(15)];
                    let (low, high, _) = track.millivolts.unwrap_or((now, now, now));
                    track.millivolts = Some((low.min(now), high.max(now), now));
                }
            }
        }
    }

    fn seconds(&self) -> f64 {
        (self.last - self.first) as f64 / self.hz.max(1) as f64
    }

    fn report(&self) -> Vec<Value> {
        let seconds = self.seconds();
        let track = |track: &Track| {
            let mut entry = json!({"pin":track.channel.pin,"part":track.channel.part});
            if let Some((low, high, end)) = track.millivolts {
                entry["millivolts"] = json!({"lowest":low,"highest":high,"end":end});
                return entry;
            }
            entry["end"] = json!(match (track.level, track.known) {
                (Some(true), _) => "high",
                (Some(false), _) => "low",
                (None, 0) => "never an output",
                (None, _) => "not driven any more",
            });
            if track.known > 0 && seconds > SETTLED {
                entry["changes"] = json!(track.changes);
                entry["high_percent"] = json!((track.high * 1000 / track.known) as f64 / 10.);
                if track.rises > 1 {
                    entry["hertz"] = json!((track.rises as f64 / seconds * 100.).round() / 100.);
                }
            }
            entry
        };
        self.tracks.iter().map(track).collect()
    }

    /// How the pins stand at the end, as a calculation of the circuit takes it.
    fn states(&self) -> Case {
        let output = |track: &Track| match (track.channel.signal, track.level) {
            (Signal::Output(_), Some(high)) => {
                Some((format!("uno.{}", track.channel.pin), if high { "high" } else { "low" }.to_owned()))
            }
            _ => None,
        };
        self.tracks.iter().filter_map(output).collect()
    }
}

/// The start and the end of a long text.
fn excerpt(text: &str) -> String {
    if text.len() <= TEXT {
        return text.to_owned();
    }
    let boundary = |at: usize| (at..text.len()).find(|at| text.is_char_boundary(*at)).unwrap_or(text.len());
    let (start, end) = (boundary(TEXT / 3), boundary(text.len() - TEXT * 2 / 3));
    format!("{}\n[{} bytes left out]\n{}", &text[..start], end - start, &text[end..])
}

/// Renames the folders of this computer in every text. Compiler messages have none any more, but a sketch
/// knows where it was compiled and can print it.
fn without_folders(value: &mut Value) {
    let home = std::env::home_dir().filter(|home| home.components().count() > 1);
    let tools = crate::setup::tools().ok();
    let known = [(tools, "<tools>"), (home, "~")].into_iter().filter_map(|(folder, name)| Some((folder?, name)));
    // Tools see where a link leads.
    let known = known.flat_map(|(folder, name)| [folder.canonicalize().ok(), Some(folder)].map(|f| (f, name)));
    let folders: Vec<(PathBuf, _)> = known.filter_map(|(folder, name)| Some((folder?, name))).collect();
    let folders: Vec<_> = folders.iter().map(|(folder, name)| (folder.as_path(), *name)).collect();
    each_text(value, &|text| *text = rename_folders(text, &folders));
}

fn each_text(value: &mut Value, change: &dyn Fn(&mut String)) {
    match value {
        Value::String(text) => change(text),
        Value::Array(list) => list.iter_mut().for_each(|value| each_text(value, change)),
        Value::Object(fields) => fields.values_mut().for_each(|value| each_text(value, change)),
        _ => {}
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Build,
    Simulation,
    /// To a real board.
    Upload,
}

/// An upload for an assistant, and what the board printed afterwards.
pub struct Uploaded {
    pub board: &'static str,
    pub bytes: usize,
    pub baud: u32,
    pub serial: Vec<u8>,
    /// How long SiFlux read.
    pub seconds: u64,
    /// Why it could not read, or not to the end.
    pub error: Option<String>,
    pub notes: Vec<String>,
}

/// What the last build, simulation or upload did.
#[derive(Clone)]
pub struct Report {
    /// Everything as it was. Assistants get [`Report::shared`].
    data: Value,
    /// What the compiler said, without places.
    messages: Vec<String>,
    /// How the pins stood at the end of a simulation.
    pub states: Option<Case>,
    /// The same in a few words, for the user.
    pub short: String,
    pub kind: Kind,
    /// It ran without an error.
    pub ok: bool,
}

/// What tells whether another try got any further.
pub struct Outcome {
    kind: Kind,
    error: String,
    /// Compiler messages without their places, which move with every edit, or the log if there are none.
    messages: Vec<String>,
    serial: String,
    /// The rate, the time at a high level in percent and the state at the end of each pin.
    pins: Vec<(f64, f64, Value)>,
    graph: Option<Value>,
}

impl Outcome {
    /// Two runs of the same sketch are never equally long to the byte.
    pub fn same(&self, other: &Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= (a.max(b) * 0.05).max(0.2);
        let alike = |a: &(f64, f64, Value), b: &(f64, f64, Value)| {
            near(a.0, b.0) && (a.1 - b.1).abs() <= 5. && (a.0 > 0. || a.2 == b.2)
        };
        let (short, long) = match self.serial.len() <= other.serial.len() {
            true => (&self.serial, &other.serial),
            false => (&other.serial, &self.serial),
        };
        // The last line can be cut anywhere.
        let whole = short.rfind('\n').map_or(short.as_str(), |end| &short[..end]);
        (self.kind, &self.error, &self.messages) == (other.kind, &other.error, &other.messages)
            && short.is_empty() == long.is_empty()
            && long.starts_with(whole)
            && self.pins.len() == other.pins.len()
            && self.pins.iter().zip(&other.pins).all(|(a, b)| alike(a, b))
            && self.graph == other.graph
    }
}

impl Report {
    /// `graph` is the wiring that ran. A build does not depend on it.
    pub fn outcome(&self, graph: Option<&Value>) -> Outcome {
        let text = |name: &str| self.data[name].as_str().unwrap_or_default().to_owned();
        let pin = |pin: &Value| {
            let number = |name: &str| pin[name].as_f64().unwrap_or_default();
            (number("hertz"), number("high_percent"), pin["end"].clone())
        };
        let messages = if self.messages.is_empty() { vec![text("log")] } else { self.messages.clone() };
        Outcome {
            kind: self.kind,
            error: text("error"),
            messages,
            serial: text("serial"),
            pins: self.data["pins"].as_array().into_iter().flatten().map(pin).collect(),
            graph: graph.filter(|_| self.kind == Kind::Simulation).cloned(),
        }
    }

    /// The program is on the board.
    pub fn upload(done: Uploaded) -> Self {
        let Uploaded { board, bytes, baud, serial, seconds, error, notes } = done;
        let mut data = json!({
            "state":format!("SiFlux uploaded the program to the real {board}, and the uploader compared it. Then it read what the board printed."),
            "bytes":bytes,"baud":baud,"seconds":seconds,"serial":String::from_utf8_lossy(&serial)});
        let mut short = format!("Uploaded {bytes} bytes to {board}.");
        short += &match &error {
            Some(_) if seconds == 0 => " Serial could not be read.".into(),
            _ => format!(" Read Serial for {seconds} s."),
        };
        if let Some(error) = error {
            data["serial_error"] = json!(error);
        }
        if !notes.is_empty() {
            data["notes"] = json!(notes);
        }
        Self { data, messages: vec!["Uploaded".into()], states: None, short, kind: Kind::Upload, ok: true }
    }

    /// The upload did not start, or it is unknown what is on the board.
    pub fn upload_failed(reason: &str) -> Self {
        let data = json!({"state":"The upload to the real board failed. Only the user can allow another one.",
            "error":reason});
        let short = "The upload failed.".into();
        Self { data, messages: vec![], states: None, short, kind: Kind::Upload, ok: false }
    }

    /// Says that this result stands in the way of the upload that the assistant asked for.
    pub fn refuse_upload(&mut self, reason: &str) {
        self.data["upload"] = json!(format!("Nothing was uploaded. {reason}"));
        self.messages.push(reason.into());
        self.short += " Nothing was uploaded.";
    }

    /// What an assistant gets: without passwords, keys and folders of this computer, and not too long.
    pub fn shared(mut self, cover: &mut Cover) -> Value {
        without_folders(&mut self.data);
        cover.printed("the last run", &mut self.data);
        if let Some(Value::String(text)) = self.data.get_mut("serial") {
            cover.trim(text);
        }
        // Half a password would not be found any more, so this comes last.
        for name in ["serial", "log"] {
            if let Some(Value::String(text)) = self.data.get_mut(name) {
                *text = excerpt(text);
            }
        }
        self.data
    }
}

impl Monitor {
    /// Nothing without a finished build of a project. What a board sent over USB is not in it.
    pub fn report(&self) -> Option<Report> {
        let build =
            self.build.report.as_ref().filter(|_| !self.busy() && !self.preview && self.source.is_some())?;
        let error = self.result["error"].as_str();
        let mut data = json!({});
        let said: Vec<_> = build.diagnostics.iter().map(|d| d.message.clone()).collect();
        let count = |severity| build.diagnostics.iter().filter(|d| d.severity == severity).count();
        let (errors, warnings) = (count(Severity::Error), count(Severity::Warning));
        let messages: Vec<_> = build
            .diagnostics
            .iter()
            .take(MESSAGES)
            .map(|d| {
                let kind = if d.severity == Severity::Error { "error" } else { "warning" };
                format!("{}: {kind}: {}", d.location, d.message).trim_start_matches(": ").to_owned()
            })
            .collect();
        if !messages.is_empty() {
            data["compiler"] = json!({"errors":errors,"warnings":warnings,"messages":messages});
        }
        if let Some(flash) = build.flash {
            data["flash"] = json!({"used":flash.used,"of":flash.max});
        }
        if let Some(ram) = build.ram {
            data["ram"] = json!({"used":ram.used,"of":ram.max});
        }
        if build.failed && !build.stopped {
            data["state"] = json!("The build failed.");
            data["error"] = json!(error.unwrap_or_default());
            data["log"] = json!(build.clean_log);
            let short = match errors {
                0 => "The build failed.".into(),
                1 => "The build failed with 1 error.".into(),
                n => format!("The build failed with {n} errors."),
            };
            return Some(Report { data, messages: said, states: None, short, kind: Kind::Build, ok: false });
        }
        if !self.simulated {
            data["state"] = json!("The build succeeded. Nothing was simulated.");
            let short = "The build succeeded.".into();
            return Some(Report { data, messages: said, states: None, short, kind: Kind::Build, ok: true });
        }
        let measured = self.result["measurement"].as_object();
        let seconds = match (self.signals.tracks.is_empty(), measured) {
            (false, _) => self.signals.seconds(),
            (true, Some(_)) => CHECK,
            (true, None) => self.ran.as_secs_f64(),
        };
        let time = format!("{seconds:.1} s");
        let (state, short) = match error {
            Some(error) => {
                data["error"] = json!(error);
                (
                    "The build succeeded, and the simulation ended with an error.",
                    "The simulation ended with an error.".into(),
                )
            }
            None => ("The build succeeded and the sketch ran in the simulator.", format!("Simulated for {time}.")),
        };
        data["state"] = json!(state);
        if seconds > 0. {
            data["seconds"] = json!((seconds * 10.).round() / 10.);
        }
        data["serial"] = json!(String::from_utf8_lossy(&self.uart.1));
        let lost = self.uart.0.saturating_sub(self.uart.1.len() as u64);
        if lost > 0 {
            data["serial_lost_at_start"] = json!(lost);
        }
        if let Some(measured) = measured {
            // Its verdict is about one exercise. What the pin did says more about other sketches.
            let kit = self.source.as_ref().is_some_and(|(project, _)| project.graph.is_some());
            let names: &[_] = if kit {
                &["pin", "verdict", "reason"]
            } else {
                data["check"] = json!("A sketch without wiring always runs for 4 simulated seconds.");
                &["pin", "clock_hz", "measured", "interval_count", "observed_output"]
            };
            let known = names
                .iter()
                .filter_map(|name| Some((*name, measured.get(*name)?)))
                .filter(|(_, value)| !value.is_null());
            data["measured"] = known.map(|(name, value)| (name, value.clone())).collect();
        }
        let pins = self.signals.report();
        if !pins.is_empty() {
            data["pins"] = json!(pins);
            if self.signals.host {
                data["pins_note"] = json!("Sampled about every 10 ms. Faster signals look different here.");
            }
        }
        let graph = self.source.as_ref().and_then(|(project, _)| project.graph.as_ref());
        let readings = self.contacts.readings.iter().map(|(id, reading)| {
            let servo = graph.is_some_and(|graph| graph["parts"][id] == "Servo");
            (id.clone(), json!(crate::canvas::live::pulse_text(*reading, servo)))
        });
        let pictures = self.contacts.pictures.iter().map(|(id, picture)| {
            let shown = match picture {
                Picture::Lcd(lcd) => json!({"state":picture.text(),"lines":lcd.lines()}),
                _ => json!({"state":picture.text(),"note":"What it draws is not in this report."}),
            };
            (id.clone(), shown)
        });
        let parts: serde_json::Map<_, _> = readings.chain(pictures).collect();
        if !parts.is_empty() {
            data["parts"] = json!(parts);
        }
        let missing = &self.result["not_simulated"];
        if missing.is_array() {
            data["not_simulated"] = missing.clone();
        }
        if self.touched {
            data["touched"] = json!(
                "The user pressed buttons or moved parts during this run. circuit_at_end is not calculated."
            );
        }
        let states = Some(self.signals.states()).filter(|states| !states.is_empty() && !self.touched);
        Some(Report { data, messages: said, states, short, kind: Kind::Simulation, ok: error.is_none() })
    }
}

#[cfg(test)]
mod tests;
