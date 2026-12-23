//! Parts that a person changes while a circuit runs: their words, units and slider positions.
use embedded_lab::desktop::{Handle, Start, handle, unit};
use serde::Deserialize;
use serde_json::Value;

/// How a part of a described circuit starts.
pub fn start(component: &Value) -> Option<Start> {
    Start::deserialize(&component["control"]).ok()
}

/// What to call a part that is off and on.
pub fn states(kind: &str) -> [&'static str; 2] {
    match kind {
        "Slide switch" => ["C to 1", "C to 2"],
        "Motion sensor" => ["No motion", "Motion"],
        "Obstacle sensor" => ["Clear", "Obstacle"],
        "Touch sensor" => ["Not touched", "Touched"],
        // A digital input sees only two states of these.
        "Photoresistor" => ["Dark", "Light"],
        "Thermistor" => ["Cold", "Hot"],
        "Moisture sensor" | "Water sensor" => ["Dry", "Wet"],
        "Potentiometer" => ["HIGH", "LOW"],
        _ => ["Open", "Closed"],
    }
}

/// Where the controls of a run put a part first.
pub fn start_position(component: &Value) -> u16 {
    match (Level::of(component), start(component)) {
        (Some(level), _) => level.position(level.start.into()),
        (None, Some(Start::On(true))) => 1000,
        _ => 0,
    }
}

pub fn momentary(kind: &str) -> bool {
    handle(kind) == Some(Handle::Toggle { momentary: true })
}

/// The slider of a part. A run counts its position in tenths above the lowest level of its kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub name: &'static str,
    pub unit: &'static str,
    pub start: i16,
    pub min: i16,
    pub max: i16,
    pub low: i16,
    pub high: i16,
}

/// One of the numbers of a [`Level`] that a person sets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    Start,
    Min,
    Max,
}

/// `start` with one number changed. The others make room for it.
pub fn moved(start: Start, bound: Bound, value: i16) -> Start {
    let Start::Level { mut start, mut min, mut max } = start else { return start };
    match bound {
        Bound::Start => start = value,
        Bound::Min => min = value.min(max - 1),
        Bound::Max => max = value.max(min + 1),
    }
    Start::Level { start: start.clamp(min, max), min, max }
}

impl Level {
    pub fn of(component: &Value) -> Option<Self> {
        let kind = component["kind"].as_str()?;
        let (Start::Level { start, min, max }, Handle::Level { low, high, .. }) =
            (start(component)?, handle(kind)?)
        else {
            return None;
        };
        let name = match kind {
            "Potentiometer" => "Wiper",
            "Photoresistor" => "Light",
            "Thermistor" => "Temperature",
            "Water sensor" => "Water",
            "Distance sensor" => "Distance",
            _ => "Moisture",
        };
        Some(Self { name, unit: unit(kind), start, min, max, low, high })
    }

    pub fn position(self, level: f64) -> u16 {
        let level = level.clamp(self.min.into(), self.max.into());
        ((level - f64::from(self.low)) * 10.).round() as u16
    }

    pub fn level(self, position: u16) -> f64 {
        f64::from(self.low) + f64::from(position) / 10.
    }

    /// From 0 at the lowest level of this kind of part to 1 at the highest.
    pub fn share(self, level: f64) -> f32 {
        ((level - f64::from(self.low)) / f64::from(self.high - self.low)) as f32
    }

    pub fn text(self, level: f64) -> String {
        format!("{level}{}", self.suffix())
    }

    pub fn suffix(self) -> String {
        if self.unit == "%" { "%".into() } else { format!(" {}", self.unit) }
    }
}

#[cfg(test)]
mod tests;
