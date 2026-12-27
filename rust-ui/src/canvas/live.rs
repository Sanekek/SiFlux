//! Transient simulation controls. Selection here never edits the saved graph.
use super::*;
use embedded_lab::desktop::{Reading, Signal, display::Picture};

mod inspector;
pub(crate) use inspector::Inspector;

const FOCUS: Color32 = rgb(0x88bdff);

/// What a symbol shows during a run.
#[derive(Clone, Copy)]
pub(super) struct Live<'a> {
    pub sample: Sample,
    pub contacts: &'a Contacts,
    /// Loads of relays that shine, sound or turn, and fuses that opened.
    pub loads: &'a BTreeSet<String>,
}

/// The switched side of relays. It only changes when a relay does.
#[derive(Default)]
pub(super) struct Loads {
    circuit: Option<embedded_lab::desktop::load::Loads>,
    relays: Option<BTreeSet<String>>,
    pub active: BTreeSet<String>,
}

#[derive(Default)]
pub(super) struct State {
    items: Vec<Item>,
    pub(super) loads: Loads,
    pub(super) editor: Option<(f32, Vec2)>,
    pub(super) auto_fit: bool,
    pub(super) selected: Option<usize>,
    hovered: Option<usize>,
    pub(super) drag: Option<(usize, Pos2, u16)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Channel {
    Analog,
    Input(u64),
    Output(u64),
    /// Follows the pulses on one pin and may answer on another.
    Device(u64, Option<u64>),
    /// A display with these terminals on these pins.
    Display(&'static [&'static str], [u64; 3]),
}

/// The terminals of displays that a sketch drives.
const SPI: &[&str] = &["CLK", "CS", "DIN"];
const I2C: &[&str] = &["SDA", "SCL"];

/// What a display does before anything arrived.
fn picture_text(picture: Option<&Picture>) -> String {
    picture.map_or_else(|| "No data yet".into(), Picture::text)
}

struct Item {
    /// The part, or a terminal of a part with several pins.
    id: String,
    /// The part.
    part: String,
    kind: String,
    channel: Channel,
    detail: String,
    level: Option<Level>,
    /// The part is on while its contact is open.
    reversed: bool,
}

impl Item {
    fn list(info: &Value) -> Vec<Self> {
        let panel = &info["interactive"];
        let mut items = Vec::new();
        for group in [&panel["adc"]["controls"], &panel["inputs"], &panel["outputs"], &panel["devices"]] {
            for (id, entry) in group.as_object().into_iter().flatten() {
                let part = id.split_once('.').map_or(id.as_str(), |(part, _)| part);
                let component = &info["components"][part];
                let kind = component["kind"].as_str().unwrap_or_default();
                let (channel, pin) = if let Some(pin) = entry.as_u64() {
                    (Channel::Output(pin), super::digital_name(info, pin))
                } else if let Some(pin) = entry["pin"].as_u64() {
                    (Channel::Input(pin), super::digital_name(info, pin))
                } else if let Some(pin) = entry["SIG"].as_u64() {
                    (Channel::Device(pin, None), format!("D{pin}"))
                } else if let Some(pin) = entry["TRIG"].as_u64() {
                    let echo = entry["ECHO"].as_u64();
                    let echoes = echo.map(|echo| format!(" · ECHO D{echo}")).unwrap_or_default();
                    (Channel::Device(pin, echo), format!("TRIG D{pin}{echoes}"))
                } else if let Some(names) = [SPI, I2C].into_iter().find(|names| !entry[names[0]].is_null()) {
                    let mut pins = [0; 3];
                    let mut named = vec![];
                    for (name, pin) in names.iter().zip(&mut pins) {
                        *pin = entry[name].as_u64().unwrap_or_default();
                        named.push(format!("{name} {}", super::digital_name(info, *pin)));
                    }
                    (Channel::Display(names, pins), named.join(" · "))
                } else {
                    // Only name ADC pins on a shared net. A divider can have
                    // controls on other nets, so the plan's mask isn't enough.
                    let mut pins = Vec::new();
                    for net in panel["adc"]["nets"].as_array().into_iter().flatten() {
                        let ends = net.as_array().into_iter().flatten().filter_map(Value::as_str);
                        if ends.clone().any(|p| p.split_once('.').is_some_and(|(part, _)| part == id)) {
                            pins.extend(
                                ends.filter_map(|p| p.strip_prefix("uno."))
                                    .filter(|p| p.starts_with('A') || p.starts_with("GPIO"))
                                    .map(|p| super::printed(info, p)),
                            );
                        }
                    }
                    (Channel::Analog, if pins.is_empty() { "ADC network".into() } else { pins.join(", ") })
                };
                let value = property(kind).map(|p| p.display(component)).unwrap_or_default();
                let detail = if value.is_empty() { pin } else { format!("{pin} · {value}") };
                let level = Level::of(component);
                let reversed = entry["reversed"] == true;
                items.push(Self {
                    id: id.clone(),
                    part: part.into(),
                    kind: kind.into(),
                    channel,
                    detail,
                    level,
                    reversed,
                });
            }
        }
        items
    }

    /// Digital inputs see only two states, so they do not slide.
    fn slider(&self) -> Option<Level> {
        self.level.filter(|_| matches!(self.channel, Channel::Analog | Channel::Device(..)))
    }

    /// A part that a person can change.
    fn adjustable(&self) -> bool {
        match self.channel {
            Channel::Output(_) | Channel::Display(..) => false,
            Channel::Device(..) => self.level.is_some(),
            _ => true,
        }
    }

    fn on(&self, sample: Sample) -> bool {
        matches!(self.channel, Channel::Output(n) if driven_high(sample, n))
    }

    /// Whether a binary input control is currently active (pressed, closed, detecting).
    fn input_active(&self, contacts: &Contacts) -> bool {
        match self.channel {
            Channel::Input(pin) => contacts.closed(pin) != self.reversed,
            Channel::Analog if self.level.is_none() => {
                contacts.adc.get(&self.id).copied().unwrap_or_default() == 1000
            }
            _ => false,
        }
    }

    /// Label and active state for an inline binary control button.
    fn toggle_label(&self, contacts: &Contacts) -> (&'static str, bool) {
        let on = self.input_active(contacts);
        if control::momentary(&self.kind) {
            (if on { "Pressed" } else { "Latch" }, on)
        } else {
            (control::states(&self.kind)[usize::from(on)], on)
        }
    }

    fn status(&self, sample: Sample, contacts: &Contacts) -> String {
        let on = match self.channel {
            Channel::Output(pin) => {
                return if sample.outputs & (1 << pin) == 0 {
                    "Undriven"
                } else if self.on(sample) {
                    "On · HIGH"
                } else {
                    "Off · LOW"
                }
                .into();
            }
            Channel::Device(..) => return self.pulses(contacts),
            Channel::Display(..) => return picture_text(contacts.pictures.get(&self.id)),
            Channel::Input(pin) => contacts.closed(pin) != self.reversed,
            Channel::Analog => {
                let position = contacts.adc.get(&self.id).copied().unwrap_or_default();
                if let Some(level) = self.level {
                    return level.text(level.level(position));
                }
                position == 1000
            }
        };
        control::states(&self.kind)[usize::from(on)].into()
    }

    /// What a servo or distance sensor made of the pulses on its pin.
    fn pulses(&self, contacts: &Contacts) -> String {
        let reading = contacts.readings.get(&self.id).copied().unwrap_or_default();
        pulse_text(reading, self.level.is_none())
    }

    fn tone(&self, contacts: &Contacts) -> Color32 {
        if let Some(picture) = contacts.pictures.get(&self.id) {
            return picture.good().map_or(INK, |good| if good { TEAL } else { GOLD });
        }
        match contacts.readings.get(&self.id).map(|reading| reading.signal) {
            Some(Signal::Good(_)) => TEAL,
            Some(Signal::Bad(_)) => GOLD,
            _ => INK,
        }
    }

    fn press(&self, inputs: &Value, contacts: &mut Contacts, shift: bool) {
        match self.channel {
            Channel::Input(_) => contacts.press(&inputs[&self.id], shift),
            Channel::Analog if self.level.is_none() => {
                contacts.press_adc(&self.id, shift || !control::momentary(&self.kind));
            }
            _ => (),
        }
    }
}

impl Canvas {
    pub fn begin_live(&mut self, contacts: &mut Contacts) {
        if self.live.editor.is_none() {
            self.live.editor = Some((self.zoom, self.pan));
            self.live.auto_fit = true;
            self.inspector.begin_live();
            self.live.items = Item::list(&self.info);
            self.live.loads =
                Loads { circuit: embedded_lab::desktop::load::Loads::new(&self.info), ..Default::default() };
            contacts.place(&self.info);
        }
    }
    pub(super) fn live_controls(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        view: &paint::View,
        contacts: &mut Contacts,
    ) {
        let (pos, down, pressed, mods, pan, cancel) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
                i.modifiers,
                i.key_down(Key::Space) || i.pointer.middle_down(),
                i.key_pressed(Key::Escape) || !i.focused,
            )
        });
        let state = &mut self.live;
        if !self.inspector_visible {
            state.hovered = None;
        }

        if !ui.is_enabled() || cancel {
            state.drag = None;
            contacts.release();
        } else if let Some(pt) = pos {
            let local = view.local(pt);
            if !pan
                && (response.hovered() || response.is_pointer_button_down_on())
                && view.bounds.contains(pt)
                && let Some(id) = self.diagram.body(local)
                && let Some(index) = state.items.iter().position(|item| item.part == id)
            {
                state.hovered = Some(index);
                let item = &state.items[index];
                let symbol = self.diagram.parts[&id].bounds.contains(local);
                ui.ctx().set_cursor_icon(if symbol && item.slider().is_some() {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::PointingHand
                });
                if pressed && (response.is_pointer_button_down_on() || response.clicked()) {
                    state.selected = Some(index);
                    self.inspector.reveal_part(&id);
                    if symbol && item.slider().is_some() {
                        state.drag = Some((index, pt, contacts.adc.get(&id).copied().unwrap_or_default()));
                    } else if symbol {
                        item.press(&self.info["interactive"]["inputs"], contacts, mods.shift);
                    }
                }
            }
            if let Some((index, start, initial)) = state.drag
                && let Some(level) = state.items[index].level
            {
                // 200 points cover the whole range of a part.
                let share = f64::from(pt.x - start.x) / 200.;
                let value = level.level(initial) + share * f64::from(level.max - level.min);
                contacts.adc.insert(state.items[index].id.clone(), level.position(value));
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
        }
        if !down || pos.is_none() {
            state.drag = None;
        }
    }
}

impl State {
    /// Solve the loads again if a relay switched since the last frame.
    pub(super) fn switch_loads(&mut self, info: &Value, sample: Sample) {
        let Some(circuit) = &mut self.loads.circuit else { return };
        let outputs = info["interactive"]["outputs"].as_object().into_iter().flatten();
        let on: BTreeSet<_> = outputs
            .filter(|(id, pin)| {
                info["components"][id.as_str()]["kind"] == "Relay"
                    && pin.as_u64().is_some_and(|pin| driven_high(sample, pin))
            })
            .map(|(id, _)| id.clone())
            .collect();
        if self.loads.relays.as_ref() != Some(&on) {
            // The circuit was solved in every such state before it could run.
            self.loads.active = circuit.switch(&on).unwrap_or_default();
            self.loads.relays = Some(on);
        }
    }

    fn focus(&self) -> Option<usize> {
        self.drag.map(|(index, ..)| index).or(self.hovered).or(self.selected)
    }
}

impl Canvas {
    pub(super) fn live_overlay(&self, p: &Painter, view: paint::View, sample: Sample, contacts: &Contacts) {
        let active = self.live.focus();
        for (index, item) in self.live.items.iter().enumerate() {
            let Some(part) = self.diagram.parts.get(&item.part) else { continue };
            let _shaded = paint::Dark::of(p, self.trace.shade_of(&item.part));
            let body = view.rect(part.body()).expand(5.);
            if active != Some(index) {
                if item.adjustable() {
                    let r = view.rect(part.bounds).expand(3.);
                    for (corner, sign) in [(r.left_top(), 1.), (r.right_bottom(), -1.)] {
                        p.line_segment([corner, corner + Vec2::X * 6. * sign], Stroke::new(1.5_f32, FOCUS));
                        p.line_segment([corner, corner + Vec2::Y * 6. * sign], Stroke::new(1.5_f32, FOCUS));
                    }
                }
                continue;
            }
            // A part with several pins has an item for each.
            let states = self.live.items.iter().filter(|other| other.part == item.part).map(|other| {
                let mut status = other.status(sample, contacts);
                if let (Channel::Device(..), Some(level)) = (other.channel, other.level) {
                    let position = contacts.adc.get(&other.id).copied().unwrap_or_default();
                    status = format!("{}  {status}", level.text(level.level(position)));
                }
                other.id.split_once('.').map_or(status.clone(), |(_, pin)| format!("{pin} {status}"))
            });
            let value = states.collect::<Vec<_>>().join("  ");
            if !body.intersects(view.bounds) {
                continue;
            }
            p.rect(body, 5., FOCUS.gamma_multiply(0.08), Stroke::new(2_f32, FOCUS), StrokeKind::Outside);
            let label = p.layout_no_wrap(format!("{}  {value}", item.part), FontId::monospace(13.), INK);
            let size = label.size() + vec2(18., 10.);
            let gap = size * 0.5 + Vec2::splat(8.);
            let candidates = [
                body.center_bottom() + vec2(0., gap.y),
                body.center_top() - vec2(0., gap.y),
                body.right_center() + vec2(gap.x, 0.),
                body.left_center() - vec2(gap.x, 0.),
                body.left_top() - gap,
                body.right_top() + vec2(gap.x, -gap.y),
                body.left_bottom() + vec2(-gap.x, gap.y),
                body.right_bottom() + gap,
            ];
            // Crowded nets still have a readout in the inspector.
            for center in candidates {
                let rect = Rect::from_center_size(center, size);
                if view.bounds.contains_rect(rect)
                    && !self.diagram.parts.values().any(|part| rect.intersects(view.rect(part.body()).expand(3.)))
                    && !self.diagram.marks.values().any(|mark| rect.intersects(view.rect(mark.area)))
                    && !self.routes.paths.iter().any(|path| {
                        path.windows(2).any(|pair| {
                            rect.intersects(
                                Rect::from_two_pos(view.point(pair[0]), view.point(pair[1])).expand(2.),
                            )
                        })
                    })
                {
                    p.rect(rect, 5., rgb(0x22354b), Stroke::new(1_f32, FOCUS), StrokeKind::Inside);
                    p.galley(rect.min + vec2(9., 5.), label, INK);
                    break;
                }
            }
        }
    }
}

/// What a servo or a distance sensor made of its pulses.
pub fn pulse_text(reading: Reading, servo: bool) -> String {
    match reading.signal {
        Signal::None if servo => "No pulses yet".into(),
        Signal::None => "Not triggered yet".into(),
        Signal::Good(us) if servo => format!("{:.0}° · {us:.0} µs", reading.degrees),
        Signal::Good(_) => "Triggered".into(),
        Signal::Bad(us) if servo => format!("Not a servo signal · {us:.0} µs"),
        Signal::Bad(us) => format!("Trigger of {us:.0} µs is too short"),
    }
}

#[cfg(test)]
mod tests;
