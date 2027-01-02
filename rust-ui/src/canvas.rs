//! Schematic canvas: state types, pin/graph helpers and submodules.
//!
//! Submodules include `edit`, `view` and `interact` alongside part, routing and painting modules.
use crate::{Result, run::Contacts, shortcuts::Shortcut, theme::*};
use eframe::egui::*;
use embedded_lab::desktop::{Family, Grid, Rows, Sample, Start};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod apart;
mod arrange;
mod board;
mod buzzer;
mod checks;
mod circuit;
mod control;
mod edit;
mod effect;
pub(crate) use buzzer::Buzzer;
pub use circuit::Place;
use control::Level;
pub(crate) use control::start_position;
mod geometry;
mod interact;
mod library;
pub(crate) mod live;
mod marks;
mod neat;
use live::Live;
mod paint;
mod properties;
mod review;
pub mod route;
mod supply;
pub mod symbol;
mod tidy;
mod tools;
mod trace;
pub use review::Review;
pub use tidy::tidy;
mod value;
mod view;

use geometry::Diagram;
use route::Routes;
use value::property;

const GOLD: Color32 = rgb(0xf2cc93);
type Selection = BTreeSet<String>;
#[derive(Clone, Copy)]
pub enum Command {
    Undo,
    Redo,
    Rotate,
    Copy,
    Cut,
    Paste,
    Delete,
    SelectAll,
    /// Places all parts anew.
    Tidy,
    Duplicate,
    /// Removes the wires of the selected parts.
    Unwire,
}
enum CanvasMenu {
    Edit(Pos2),
    Pin(String),
}
enum Gesture {
    Pan,
    Box { start: Pos2, base: Selection },
    Move { start: Pos2, anchor: Pos2, turns: u64 },
}
struct Inline {
    id: String,
    value: bool,
    text: String,
    focus: bool,
}
/// A part that follows the pointer until it is placed.
struct Placement {
    kind: String,
    value: Option<Value>,
    angle: u64,
    /// Dragged from the library, so it ends with the button. Otherwise every click places another one.
    drag: bool,
    /// Where Enter places it while the pointer is elsewhere.
    slot: Option<Vec2>,
    /// Where the last one is, so a double click places only one.
    last: Option<Vec2>,
    /// The part at zero, for this name and rotation.
    part: Option<(String, u64, geometry::Part)>,
    /// Where it is held, and where it lands from there if there is room.
    aim: Option<(Vec2, Option<Vec2>)>,
}
#[derive(Clone)]
struct Clipboard {
    parts: BTreeMap<String, CopiedPart>,
    wires: Vec<[String; 2]>,
    supplies: Vec<(String, &'static str)>,
}
#[derive(Clone)]
struct CopiedPart {
    kind: String,
    origin: Vec2,
    mid: Vec2,
    label: Value,
    property: Value,
    control: Value,
    rotation: Value,
}
/// A circuit to go back to, and how it was without the changes of assistants that were open then.
struct Step {
    graph: Value,
    open: Option<marks::Open>,
}
#[derive(Default)]
pub struct Canvas {
    info: Value,
    checks: checks::Checks,
    circuit: circuit::Circuit,
    live: live::State,
    inspector: live::Inspector,
    pub inspector_visible: bool,
    /// Changes of assistants that the user did not keep or undo yet.
    marks: Option<Box<marks::Marks>>,
    /// The problems that these changes cause. `unchecked` if it is not about them yet.
    effect: effect::Effect,
    unchecked: bool,
    /// What changed outside of the wiring, for the bar above it. The user asks to see that with `next_change`.
    pub elsewhere: String,
    pub next_change: bool,
    /// The user keeps (true) or undoes all changes, here and in the code.
    pub decided: Option<bool>,
    pub diff_available: bool,
    pub show_diff: bool,
    /// Room for the view switch at the start of the toolbar.
    pub bar_inset: f32,
    colors: paint::WireColors,
    trace: trace::Trace,
    menu: Option<CanvasMenu>,
    picker: Option<board::Picker>,
    arranger: Option<arrange::Arranger>,
    diagram: Diagram,
    routes: Routes,
    preview: Option<apart::Preview>,
    pub free: bool,
    /// Pointing at something shows only what it is connected to.
    pub highlight: bool,
    pub changed: bool,
    zoom: f32,
    pan: Vec2,
    camera: view::SmoothCamera,
    selected: Selection,
    pending: Option<String>,
    undo: VecDeque<Step>,
    /// What Undo took back, until the next change.
    redo: Vec<Step>,
    gesture: Option<Gesture>,
    inline: Option<Inline>,
    field: Option<String>,
    /// A level that is still being typed or dragged.
    level: Option<(control::Bound, i16)>,
    error: String,
    shelf: library::Shelf,
    placement: Option<Placement>,
    copy: Option<Clipboard>,
    tidying: Option<neat::Tidying>,
    /// Board pins that the code points at, by their names in the wiring.
    pub called: Vec<String>,
    /// Where the pointer was over the wiring in the last frame.
    over: Option<(Pos2, f32)>,
    /// The part under the pointer that a click selects.
    pointed: Option<String>,
    glide: apart::Glide,
    reveal: bool,
    /// Whether all parts were in sight in the last frame.
    whole: bool,
    /// Then they should be after this change too.
    keep_whole: bool,
    reveal_pin: Option<(String, Rect)>,
    pin_accent: Option<(String, f64)>,
    pub command: Option<Command>,
    pasted: bool,
    /// Puts the keys in the search of the library, which opens for that.
    pub find_part: bool,
    #[cfg(test)]
    pub(crate) test_pins: BTreeMap<String, Pos2>,
}
fn view_fit(bounds: Rect) -> f32 {
    (bounds.width() / 800.).min(bounds.height() / 410.).clamp(0.01, 2.5)
}
/// Quantizes zoom-scaled font sizes to half-pixel steps so smooth zooming stays
/// visually fluid while keeping the font atlas bounded (preventing atlas resets).
pub(super) fn zoom_font(size: f32) -> f32 {
    if size <= 1. {
        return size;
    }
    let step = if size < 36. { 0.5 } else { 1. };
    (size / step).floor().max(1.) * step
}
fn family(info: &Value) -> Option<Family> {
    embedded_lab::desktop::wiring_family(info["graph"]["parts"]["uno"].as_str()?)
}
fn digital_prefix(info: &Value) -> &'static str {
    family(info).map_or("D", Family::pin_prefix)
}

/// What the board prints beside a pin: `D1` for `GPIO5` on a D1 mini.
fn printed<'a>(info: &'a Value, label: &'a str) -> &'a str {
    info["pin_names"][label].as_str().unwrap_or(label)
}
/// The same for the number of a digital pin. It is A4 instead of D18 if that is where the wire is.
fn digital_name(info: &Value, pin: u64) -> String {
    let label = format!("{}{pin}", digital_prefix(info));
    let wired = |label: &str| {
        let pin = format!("uno.{label}");
        info["nets"].as_array().into_iter().flatten().filter_map(Value::as_array).flatten().any(|end| *end == *pin)
    };
    let alias = info["pin_aliases"][&label].as_str().filter(|alias| wired(alias) && !wired(&label));
    alias.unwrap_or_else(|| printed(info, &label)).to_owned()
}
/// A terminal in a message, such as `led.A` or `uno.D1 (GPIO5)`.
fn called(info: &Value, pin: &str) -> String {
    let name = pin.strip_prefix("uno.").and_then(|label| Some((label, info["pin_names"][label].as_str()?)));
    name.map_or_else(|| pin.to_owned(), |(label, name)| format!("uno.{name} ({label})"))
}

fn gpio_details(info: &Value, pin: &str, live: bool) -> Option<Vec<String>> {
    let board = embedded_lab::desktop::wiring_board(info["graph"]["parts"]["uno"].as_str()?)?;
    let label = pin.strip_prefix("uno.")?;
    let note = info["pin_notes"][label].as_str().map(str::to_owned);
    if label.starts_with('A') && note.is_some() {
        return Some([label.to_owned(), "Analog input only".into()].into_iter().chain(note).collect());
    }
    let n = label.strip_prefix("GPIO")?.parse::<u8>().ok()?;
    let direction = embedded_lab::desktop::esp_gpio_direction(board, n)?;
    let name = printed(info, label);
    let mut lines = vec![
        if name == label { label.to_owned() } else { format!("{name} · {label}") },
        match direction {
            embedded_lab::desktop::EspGpioDirection::InputOnly => "Digital input only".into(),
            embedded_lab::desktop::EspGpioDirection::InputOutput => "Digital input/output".into(),
        },
    ];
    if let Some(cap) = embedded_lab::desktop::esp_adc_capability(board, n) {
        lines.push(format!("ADC{} · Channel {}", cap.adc.unit, cap.adc.channel));
        if let Some(warning) = cap.warning() {
            lines.push(warning.into());
        } else if !live {
            lines.push("Click the pin to choose ADC or digital mode".into());
        }
        lines.push("Its voltage is in the Circuit tab".into());
    } else if family(info) == Some(Family::Esp32) {
        lines.push("No ADC channel".into());
    }
    lines.extend(note);
    Some(lines)
}
fn input_mode(v: &Value) -> (&'static str, &'static str) {
    let external = v["pull"] == true;
    let active_high = v["active_high"] == true;
    if v["driven"] == true {
        return ("INPUT", "driven by the part");
    }
    match (external, active_high) {
        (true, true) => ("INPUT", "external pull-down, active-high"),
        (true, false) => ("INPUT", "external pull-up, active-low"),
        (false, true) => ("INPUT_PULLDOWN", "internal pull-down, active-high"),
        (false, false) => ("INPUT_PULLUP", "internal pull-up, active-low"),
    }
}
fn driven_high(sample: Sample, pin: u64) -> bool {
    sample.levels & sample.outputs & (1 << pin) != 0
}
/// Between the points of the grid.
const GRID: f32 = 20.;
fn snap(p: Vec2, free: bool) -> Vec2 {
    if free { p.round() } else { (p / GRID).round() * GRID }
}
fn origin(g: &Value, id: &str) -> Vec2 {
    let l = &g["layout"][id];
    vec2(l[0].as_f64().unwrap_or_default() as f32, l[1].as_f64().unwrap_or_default() as f32)
}
fn position(p: Vec2) -> Value {
    json!([p.x.round() as i32, p.y.round() as i32])
}
fn wire(g: &mut Value, a: &str, b: &str) {
    let Some(wires) = g["wires"].as_array_mut() else {
        return;
    };
    if let Some(i) = wires.iter().position(|w| (w[0] == a && w[1] == b) || (w[0] == b && w[1] == a)) {
        wires.remove(i);
    } else if a != b {
        wires.push(json!([a, b]))
    }
}
fn remove(g: &mut Value, id: &str, new: Option<&str>) {
    for field in ["parts", "layout", "properties", "controls", "rotations"] {
        if let Some(map) = g.get_mut(field).and_then(Value::as_object_mut)
            && let Some(old) = map.remove(id)
            && let Some(name) = new
        {
            map.insert(name.into(), old);
        }
    }
    let prefix = format!("{id}.");
    if let Some(wires) = g["wires"].as_array_mut() {
        wires.retain_mut(|pair| {
            for i in 0..2 {
                if let Some(pin) = pair[i].as_str().and_then(|s| s.strip_prefix(&prefix)) {
                    let Some(name) = new else { return false };
                    pair[i] = json!(format!("{name}.{pin}"));
                }
            }
            true
        });
    }
}
/// What the names of new parts of this kind start with.
fn prefix(kind: &str) -> &'static str {
    match kind {
        "Resistor" => "R",
        "Potentiometer" => "RV",
        "LED" | "Diode" | "Schottky diode" | "Zener diode" => "D",
        "RGB LED" => "RGB",
        "Capacitor" => "C",
        "Inductor" => "L",
        "Pushbutton" | "Switch" | "Slide switch" | "Limit switch" | "Reed switch" | "Tilt switch" => "SW",
        "Thermistor" => "TH",
        "Moisture sensor" => "MS",
        "Water sensor" => "WS",
        "Motion sensor" => "PIR",
        "Obstacle sensor" => "IR",
        "Touch sensor" => "TS",
        "Distance sensor" => "SONAR",
        "Servo" => "SERVO",
        symbol::MATRIX => "MATRIX",
        symbol::OLED => "OLED",
        symbol::LCD => "LCD",
        "Relay" => "K",
        "DC motor" => "M",
        "Battery" => "BT",
        "Photoresistor" => "PR",
        "Fuse" => "F",
        "Buzzer" => "BZ",
        "Ground" => "GND",
        _ => "J",
    }
}
pub fn rotate(v: Vec2, deg: u64) -> Vec2 {
    match deg {
        90 => vec2(-v.y, v.x),
        180 => -v,
        270 => vec2(v.y, -v.x),
        _ => v,
    }
}

#[cfg(test)]
mod tests;
