//! The editor and simulator share one index of the validated wiring snapshot.
//! Direct nets are distinct from the device that a digital plan drives through a resistor.
//!
//! Sections: signal rows and formatting (`Row`, `paint_scrub_bar`, `paint_group_header`);
//! `Inspector` state (`refresh`, `reveal`); `Canvas` integration and panel rendering
//! (`pin_outline`, `inspect_at`, `pins`, `render_signal_row`, `render_drawer`,
//! `render_extra_control_row`); unit tests.
use super::*;
mod diagnostics;
use crate::{run::analyzer::Analyzer, shell::item, theme::context_menu};
use embedded_lab::desktop::Signal;

const DIM: Color32 = rgb(0x767980);
const ROW_HOVER: Color32 = rgb(0x25272b);
const ROW_SELECTED: Color32 = rgb(0x1f2d3c);
const BTN_BG: Color32 = rgb(0x25262a);
const BTN_HOVER: Color32 = rgb(0x323439);
const SOFT_BORDER: Color32 = rgb(0x2a2c30);
const ROW_H: f32 = 28.;

const MAIN_GROUPS: usize = 4;
const GROUPS: [&str; 7] = [
    "Analog inputs",
    "Digital inputs",
    "Outputs",
    "Other connections",
    "Power & ground",
    "Internal nets",
    "Unwired pins",
];
const ADC: usize = 0;
const INPUT: usize = 1;
const OUTPUT: usize = 2;
const OTHER: usize = 3;
const POWER: usize = 4;
const NET: usize = 5;
const UNUSED: usize = 6;

struct Row {
    group: usize,
    pin: String,
    /// What the board prints beside the pin.
    name: String,
    ends: Vec<String>,
    devices: Vec<String>,
    number: usize,
    mode: String,
    detail: String,
    title: String,
    search: String,
    led: Option<Color32>,
    kind: String,
}

fn part(end: &str) -> &str {
    end.split_once('.').map_or(end, |p| p.0)
}

fn describe_part(info: &Value, id: &str) -> String {
    let desc = part_description(info, id);
    if desc.is_empty() { id.into() } else { format!("{id} · {desc}") }
}

fn part_description(info: &Value, id: &str) -> String {
    let c = &info["components"][part(id)];
    let kind = c["kind"].as_str().unwrap_or_default();
    let value = property(kind).map(|p| p.display(c)).unwrap_or_default();
    if value.is_empty() { kind.into() } else { format!("{kind} · {value}") }
}

fn compact_level(level: Level, value: f64) -> String {
    if level.unit == "%" {
        format!("{:.0}%", value.round())
    } else if (value - value.round()).abs() < 0.05 {
        format!("{:.0} {}", value.round(), level.unit)
    } else {
        format!("{value:.1} {}", level.unit)
    }
}

fn adc_code(info: &Value, number: usize, mv: u16) -> Option<(u64, u64, u64)> {
    let adc = &info["interactive"]["adc"];
    let reference = adc["reference_mv"].as_u64().filter(|&n| n > 0)?;
    let esp = adc["gpios"][number].is_u64();
    let max = if !esp {
        1023
    } else if info["graph"]["parts"]["uno"] == "ESP esp32s2" {
        8191
    } else {
        4095
    };
    let code = (u64::from(mv) * max + if esp { reference / 2 } else { 0 }) / reference;
    Some((code, max, reference))
}

impl Row {
    fn new(info: &Value, pin: &str, ends: Vec<String>, items: &[Item]) -> Self {
        let label = pin.strip_prefix("uno.").unwrap_or(pin);
        let adc = &info["interactive"]["adc"];
        let index = (0..16).find(|&i| {
            adc["mask"].as_u64().unwrap_or_default() & (1 << i) != 0
                && adc["gpios"][i].as_u64().map_or_else(|| format!("A{i}"), |n| format!("GPIO{n}")) == label
        });
        let mut devices = vec![];
        let mut number = 0;
        let mut mode = String::new();
        let mut detail = String::new();
        let mut group = if !pin.starts_with("uno.") {
            NET
        } else if matches!(label, "GND" | "3V3" | "5V") {
            POWER
        } else if ends.is_empty() {
            UNUSED
        } else {
            OTHER
        };
        if let Some(i) = index {
            group = ADC;
            number = i;
            mode = "ADC".into();
            detail = "Analog input · analogRead".into();
        }
        for item in items {
            match item.channel {
                Channel::Analog => {
                    if group == ADC && ends.iter().any(|s| part(s) == item.id) {
                        devices.push(item.id.clone());
                    }
                }
                Channel::Input(n) | Channel::Output(n) if label == format!("{}{n}", digital_prefix(info)) => {
                    devices.push(item.id.clone());
                    number = n as usize;
                    if matches!(item.channel, Channel::Input(_)) {
                        group = INPUT;
                        let v = &info["interactive"]["inputs"][&item.id];
                        let (name, wiring) = input_mode(v);
                        mode = if v["driven"] == true {
                            "Driven"
                        } else if v["active_high"] == true {
                            "Pull-down"
                        } else {
                            "Pull-up"
                        }
                        .into();
                        detail = format!("{name} · {wiring}");
                    } else {
                        group = OUTPUT;
                        mode = "Output".into();
                        detail = "OUTPUT · active-high".into();
                    }
                }
                Channel::Device(output, input) => {
                    let named = |pin: u64| label == format!("{}{pin}", digital_prefix(info));
                    let terminal = |name: &str| format!("{}.{name}", item.id);
                    if named(output) {
                        let name = if input.is_some() { terminal("TRIG") } else { item.id.clone() };
                        devices.push(name);
                        number = output as usize;
                        group = OUTPUT;
                        mode = "Pulses".into();
                        detail = "OUTPUT · pulses".into();
                    } else if input.is_some_and(named) {
                        devices.push(terminal("ECHO"));
                        number = input.unwrap_or_default() as usize;
                        group = INPUT;
                        mode = "Driven".into();
                        detail = "INPUT · driven by the sensor".into();
                    }
                }
                Channel::Display(names, pins) => {
                    for (terminal, pin) in names.iter().zip(pins) {
                        if label == digital_name(info, pin) {
                            devices.push(format!("{}.{terminal}", item.id));
                            number = pin as usize;
                            group = OUTPUT;
                            (mode, detail) = if names == I2C {
                                ("I2C".into(), "I2C · Wire library".into())
                            } else {
                                ("Data".into(), "OUTPUT · display data".into())
                            };
                        }
                    }
                }
                _ => {}
            }
        }
        // Version 1 has a fixed, independently validated kit and no interactive plan.
        if info["graph"]["version"] == 1 && info["ready"] == true {
            match label {
                "D2" => {
                    group = INPUT;
                    number = 2;
                    devices.push("sw".into());
                    mode = "Pull-up".into();
                    detail = "INPUT · external pull-up, active-low".into();
                }
                "D13" => {
                    group = OUTPUT;
                    number = 13;
                    devices.push("led".into());
                    mode = "Output".into();
                    detail = "OUTPUT · active-high".into();
                }
                _ => {}
            }
        }
        let adjacent: Vec<_> =
            ends.iter().filter(|p| p.as_str() != pin).map(|p| part(p)).filter(|&id| id != "uno").collect();
        let title = if !devices.is_empty() {
            devices.join(", ")
        } else if group == NET {
            ends.join(" · ")
        } else if !adjacent.is_empty() {
            adjacent.join(", ")
        } else if ends.is_empty() {
            "Unwired".into()
        } else {
            ends.iter().filter(|p| p.as_str() != pin).cloned().collect::<Vec<_>>().join(", ")
        };
        let mut search = format!(
            "{label} {} {title} {mode} {detail} {} {}",
            printed(info, label),
            GROUPS[group],
            ends.join(" ")
        );
        for id in devices.iter().map(String::as_str).chain(adjacent) {
            search.push(' ');
            search.push_str(&describe_part(info, id));
        }
        let kind = devices
            .first()
            .and_then(|id| info["components"][part(id)]["kind"].as_str())
            .unwrap_or_default()
            .to_owned();
        let led = devices.first().and_then(|id| {
            match (info["components"][part(id)]["kind"].as_str()?, id.split_once('.')) {
                ("LED", _) => Some(paint::symbol_state(info, id, None).tint),
                ("RGB LED", Some((_, color))) => Some(symbol::rgb_tint(color)),
                _ => None,
            }
        });
        Self {
            group,
            name: if pin.starts_with("uno.") { printed(info, label) } else { "Net" }.into(),
            pin: pin.into(),
            ends,
            devices,
            number,
            mode,
            detail,
            title,
            led,
            kind,
            search: search.to_lowercase(),
        }
    }

    /// Whether this is a pin of an item. Those of a device carry the name of their terminal.
    fn names(&self, item: &Item) -> bool {
        let device = matches!(item.channel, Channel::Device(..) | Channel::Display(..));
        self.devices.iter().any(|name| *name == item.id || device && part(name) == item.id)
    }

    fn output_state(&self, sample: Sample, contacts: &Contacts, device: Option<&Item>) -> (String, Color32, bool) {
        if !sample.ready {
            return (self.mode.clone(), DIM, false);
        }
        if let Some(item) = device
            && let Channel::Display(..) = item.channel
        {
            let picture = contacts.pictures.get(&item.id);
            let good = picture.and_then(Picture::good);
            let tone = good.map_or(DIM, |good| if good { TEAL } else { GOLD });
            return (picture.map_or("No data", Picture::short).into(), tone, good == Some(true));
        }
        if let Some(item) = device
            && matches!(item.channel, Channel::Device(..))
        {
            let reading = contacts.readings.get(&item.id).copied().unwrap_or_default();
            if item.level.is_none() {
                return match reading.signal {
                    Signal::Good(_) => (format!("{:.0}°", reading.degrees), TEAL, true),
                    Signal::Bad(_) => ("Bad pulse".into(), GOLD, false),
                    Signal::None => ("No pulses".into(), DIM, false),
                };
            }
            return match reading.signal {
                Signal::Good(_) => ("Triggered".into(), TEAL, true),
                Signal::Bad(_) => ("Short".into(), GOLD, false),
                Signal::None => ("Idle".into(), DIM, false),
            };
        }
        if sample.outputs & (1 << self.number) == 0 {
            return ("Undriven".into(), GOLD, false);
        }
        let high = sample.levels & (1 << self.number) != 0;
        let label = match self.kind.as_str() {
            "LED" | "RGB LED" => {
                if high {
                    "Lit"
                } else {
                    "Off"
                }
            }
            "Buzzer" => {
                if high {
                    "Sound"
                } else {
                    "Off"
                }
            }
            "Relay" => {
                if high {
                    "On"
                } else {
                    "Off"
                }
            }
            _ => {
                if high {
                    "HIGH"
                } else {
                    "LOW"
                }
            }
        };
        (label.into(), if high { TEAL } else { DIM }, high)
    }

    fn digital_reading(&self, sample: Sample) -> (String, Color32, bool) {
        if !sample.ready {
            return (self.mode.clone(), DIM, false);
        }
        match self.group {
            ADC => sample.adc_mv.map_or_else(
                || ("Waiting".into(), DIM, false),
                |mv| (format!("{:.2} V", f64::from(mv[self.number]) / 1000.), FOCUS, false),
            ),
            INPUT => {
                let high = sample.levels & (1 << self.number) != 0;
                (if high { "HIGH" } else { "LOW" }.into(), if high { FOCUS } else { DIM }, high)
            }
            _ => (String::new(), DIM, false),
        }
    }
}

/// Paints a single-row A2 bar (filled left-to-right with bottom accent line).
/// When `interactive` is false, paints without consuming pointer hover so the parent row keeps its hitbox.
#[allow(clippy::too_many_arguments)]
fn paint_scrub_bar(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    share: f32,
    left_label: Option<&str>,
    right_label: &str,
    interactive: bool,
    tooltip: &str,
) -> (Option<Response>, Option<f32>) {
    let mut res = if interactive {
        let r = ui.interact(rect, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
        r.widget_info(|| WidgetInfo::labeled(WidgetType::Slider, true, right_label));
        Some(r)
    } else {
        None
    };

    let hovered = res.as_ref().is_some_and(|r| r.hovered() || r.has_focus());
    let active = res.as_ref().is_some_and(|r| r.dragged() || r.is_pointer_button_down_on());
    let p = ui.painter();
    let border = if active {
        Stroke::new(1_f32, FOCUS)
    } else if hovered {
        Stroke::new(1_f32, rgb(0x6b7280))
    } else {
        BUTTON_BORDER
    };
    p.rect(rect, 2., FIELD, border, StrokeKind::Inside);

    let inner = rect.shrink(1.);
    let clamped = share.clamp(0., 1.);
    let fill_w = inner.width() * clamped;
    if fill_w > 0.5 {
        let fill_rect = Rect::from_min_size(inner.min, vec2(fill_w, inner.height()));
        p.rect_filled(fill_rect, 0., FOCUS.gamma_multiply(0.18));
        p.rect_filled(
            Rect::from_min_max(
                pos2(inner.left(), inner.bottom() - 2.),
                pos2(inner.left() + fill_w, inner.bottom()),
            ),
            0.,
            FOCUS,
        );
    }

    let right_w = p.layout_no_wrap(right_label.to_owned(), FontId::monospace(11.5), FOCUS).size().x;
    let show_left = left_label.filter(|left| {
        let left_w = p.layout_no_wrap((*left).to_owned(), FontId::monospace(10.5), MUTED).size().x;
        left_w + right_w + 16. <= inner.width()
    });
    let clip = p.with_clip_rect(inner.intersect(ui.clip_rect()));
    if let Some(left) = show_left {
        text(&clip, pos2(inner.left() + 5., rect.center().y), Align2::LEFT_CENTER, left, 10.5, MUTED);
    }
    text(&clip, pos2(inner.right() - 5., rect.center().y), Align2::RIGHT_CENTER, right_label, 11.5, FOCUS);

    let mut next_share = if let Some(r) = &res
        && (r.dragged() || r.clicked() || r.is_pointer_button_down_on())
    {
        r.interact_pointer_pos().map(|pos| ((pos.x - inner.left()) / inner.width().max(1.)).clamp(0., 1.))
    } else {
        None
    };
    if next_share.is_none()
        && let Some(r) = &res
        && r.has_focus()
    {
        let step = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 0.02 };
        if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
            next_share = Some((clamped - step).clamp(0., 1.));
        } else if ui.input(|i| i.key_pressed(Key::ArrowRight)) {
            next_share = Some((clamped + step).clamp(0., 1.));
        }
    }
    if !tooltip.is_empty() {
        res = res.map(|r| r.on_hover_text(tooltip));
    }
    (res, next_share)
}

/// Paints a compact inline toggle button (blueish when active, quiet outline when idle).
fn paint_inline_toggle(ui: &mut Ui, rect: Rect, id: Id, label: &str, active: bool, tooltip: &str) -> Response {
    let res =
        ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tooltip);
    res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, label));
    let hovered = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = if active {
        (
            FOCUS.gamma_multiply(if hovered { 0.24 } else { 0.16 }),
            Stroke::new(1_f32, FOCUS.gamma_multiply(if hovered { 0.75 } else { 0.55 })),
            FOCUS,
        )
    } else if hovered {
        (BTN_HOVER, Stroke::new(1_f32, rgb(0x5c5f66)), INK)
    } else {
        (BTN_BG, BUTTON_BORDER, MUTED)
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11., fg);
    res
}

fn paint_drawer_button(ui: &mut Ui, label: &str, accent: bool, wave: bool) -> Response {
    let font = FontId::monospace(11.);
    let text_w = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), INK).size().x;
    let icon_w = if wave { 17. } else { 0. };
    let w = (text_w + icon_w + 14.).ceil();
    let (rect, res) = ui.allocate_exact_size(vec2(w, 22.), Sense::click());
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hovered = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = if accent {
        (
            FOCUS.gamma_multiply(if hovered { 0.18 } else { 0.10 }),
            Stroke::new(1_f32, FOCUS.gamma_multiply(if hovered { 0.65 } else { 0.42 })),
            FOCUS,
        )
    } else if hovered {
        (BTN_HOVER, Stroke::new(1_f32, rgb(0x5c5f66)), Color32::WHITE)
    } else {
        (BTN_BG, BUTTON_BORDER, INK)
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    let mut x = rect.left() + 7.;
    if wave {
        paint_wave_icon(p, pos2(x + 6., rect.center().y), fg);
        x += 17.;
    }
    text(p, pos2(x, rect.center().y), Align2::LEFT_CENTER, label, 11., fg);
    res
}

fn paint_group_header(ui: &mut Ui, title: &str, count: usize, open: Option<bool>) -> bool {
    ui.add_space(5.);
    let w = ui.available_width();
    let (rect, res) =
        ui.allocate_exact_size(vec2(w, 20.), if open.is_some() { Sense::click() } else { Sense::hover() });
    let prefix = match open {
        Some(true) => "− ",
        Some(false) => "+ ",
        None => "",
    };
    let full = format!("{prefix}{title}");
    if open.is_some() {
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &full));
    }
    let res = if open.is_some() { res.on_hover_cursor(CursorIcon::PointingHand) } else { res };
    let color = if open.is_some() && (res.hovered() || res.has_focus()) { MUTED } else { DIM };
    let p = ui.painter();
    let font = FontId::monospace(10.5);
    let count_str = count.to_string();
    let count_w = p.layout_no_wrap(count_str.clone(), font.clone(), DIM).size().x;
    let max_title_w = (rect.width() - count_w - 16.).max(20.);
    let shown = fit_label(p, &full, &font, max_title_w);
    text(p, pos2(rect.left() + 4., rect.center().y), Align2::LEFT_CENTER, &shown, 10.5, color);
    text(p, pos2(rect.right() - 4., rect.center().y), Align2::RIGHT_CENTER, &count_str, 10.5, DIM);
    res.clicked()
}

pub(crate) struct Inspector {
    rows: Vec<Row>,
    query: String,
    filter: usize,
    issues: Vec<diagnostics::Issue>,
    selected: Option<usize>,
    hovered: Option<usize>,
    reveal: bool,
    collapsed: [bool; MAIN_GROUPS],
    show_plumbing: bool,
    show_unwired: bool,
    pub(crate) locate: Option<Pos2>,
}

impl Default for Inspector {
    fn default() -> Self {
        Self {
            rows: vec![],
            query: String::new(),
            filter: 0,
            issues: vec![],
            selected: None,
            hovered: None,
            reveal: false,
            collapsed: [false; MAIN_GROUPS],
            show_plumbing: false,
            show_unwired: false,
            locate: None,
        }
    }
}

impl Inspector {
    pub(crate) fn new(info: &Value) -> Self {
        let mut this = Self::default();
        this.refresh(info);
        this
    }

    pub(crate) fn refresh(&mut self, info: &Value) {
        let items = Item::list(info);
        self.clear();
        self.rows.clear();
        let nets: Vec<Vec<String>> = info["nets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|net| net.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect())
            .collect();
        for name in info["pins"]["uno"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let pin = format!("uno.{name}");
            let ends = nets.iter().find(|n| n.contains(&pin)).cloned().unwrap_or_default();
            self.rows.push(Row::new(info, &pin, ends, &items));
        }
        for net in nets {
            if let Some(pin) = net.first().cloned()
                && !net.iter().any(|p| p.starts_with("uno."))
            {
                self.rows.push(Row::new(info, &pin, net, &[]));
            }
        }
        self.issues = diagnostics::inspect(info, &self.rows);
        self.rows.sort_by_key(|r| {
            (
                r.group,
                r.pin.starts_with("uno.D"),
                r.pin.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<usize>().unwrap_or_default(),
            )
        });
    }

    pub(super) fn begin_live(&mut self) {
        self.query.clear();
        self.filter = 0;
    }

    pub(crate) fn clear(&mut self) {
        self.hovered = None;
        self.selected = None;
        self.reveal = false;
        self.locate = None;
    }

    fn reveal(&mut self, index: Option<usize>) {
        self.selected = index;
        if index.is_some() {
            self.reveal = true;
            self.filter = 0;
            self.query.clear();
        }
    }

    pub(super) fn reveal_part(&mut self, id: &str) {
        self.reveal(
            self.rows
                .iter()
                .position(|r| r.devices.iter().any(|d| part(d) == id))
                .or_else(|| self.rows.iter().position(|r| r.ends.iter().any(|p| part(p) == id))),
        );
    }
}

impl Canvas {
    pub fn locating(&self) -> bool {
        self.inspector.locate.is_some()
    }

    pub fn clear_inspection(&mut self) -> bool {
        let active =
            self.inspector_visible && (self.inspector.selected.is_some() || !self.inspector.query.is_empty());
        if active {
            self.inspector.clear();
            self.inspector.query.clear();
            self.live.selected = None;
        }
        active
    }

    pub(in crate::canvas) fn inspection_seed(&self) -> Option<&str> {
        if !self.inspector_visible {
            return None;
        }
        let i = self.inspector.hovered.or(self.inspector.selected)?;
        Some(&self.inspector.rows[i].pin)
    }

    pub(in crate::canvas) fn pin_outline(&self, p: &Painter, view: paint::View) {
        if let Some(pin) = self.inspection_seed()
            && let Some((at, _)) = self.diagram.pins.get(pin)
        {
            if self.live.editor.is_none()
                && let Some(i) = self.inspector.hovered.or(self.inspector.selected)
            {
                for id in &self.inspector.rows[i].devices {
                    if let Some(device) = self.diagram.parts.get(part(id)) {
                        p.rect_stroke(
                            view.rect(device.body()).expand(4.),
                            4.,
                            Stroke::new(1.5_f32, FOCUS),
                            StrokeKind::Outside,
                        );
                    }
                }
            }
            p.circle_stroke(view.point(*at), (7. * view.z).max(6.), Stroke::new(2_f32, FOCUS));
        }
    }

    pub(in crate::canvas) fn inspect_at(&mut self, pt: Pos2, z: f32, running: bool) {
        // A click never opens the inspector: the user may be at work on something else.
        if !running && !self.inspector_visible {
            self.inspector.clear();
            self.live.selected = None;
            return;
        }
        if let Some(pin) = self.diagram.hit(pt) {
            self.inspector.reveal(
                self.inspector
                    .rows
                    .iter()
                    .position(|r| r.pin == pin)
                    .or_else(|| self.inspector.rows.iter().position(|r| r.ends.contains(&pin))),
            );
        } else if let Some(id) = self.diagram.body(pt) {
            if id == "uno" {
                return;
            }
            self.inspector.reveal_part(&id);
        } else if let Some(end) = trace::wire_at(self, pt, z) {
            let index = self.inspector.rows.iter().position(|r| r.ends.iter().any(|p| p == end));
            self.inspector.reveal(index);
        } else {
            self.inspector.clear();
            self.live.selected = None;
        }
        if running {
            self.live.selected = self.inspector.selected.and_then(|i| {
                let row = &self.inspector.rows[i];
                self.live.items.iter().position(|it| row.names(it)).or_else(|| {
                    self.live.selected.filter(|&n| row.ends.iter().any(|p| part(p) == self.live.items[n].part))
                })
            });
        }
    }

    fn row_target(&self, row: &Row) -> Option<Pos2> {
        let device = row.devices.first().or_else(|| (row.group == NET).then(|| row.ends.first()).flatten());
        device
            .and_then(|d| self.diagram.parts.get(part(d)))
            .map(|p| p.mid)
            .or_else(|| self.diagram.pins.get(&row.pin).map(|v| v.0))
            .or_else(|| {
                let name = row.pin.strip_prefix("uno.")?;
                let alias = self.info["pin_aliases"][name].as_str();
                alias
                    .and_then(|a| self.diagram.pins.get(&format!("uno.{a}")).map(|v| v.0))
                    .or_else(|| self.diagram.parts.get("uno").map(|p| p.mid))
            })
    }

    pub fn pins(
        &mut self,
        ui: &mut Ui,
        sample: Sample,
        contacts: &mut Contacts,
        stale: bool,
        analyzer: &mut Analyzer,
    ) {
        let board = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default().to_owned();
        let live = sample.ready;
        let (state_text, state_color) = if live && stale {
            ("Previous snapshot", GOLD)
        } else if live && contacts.paused {
            ("Paused", GOLD)
        } else if live {
            ("Live", TEAL)
        } else {
            ("Design", MUTED)
        };

        let io_count =
            self.inspector.rows.iter().filter(|r| matches!(r.group, ADC | INPUT | OUTPUT | OTHER)).count();
        let adc_count = self.inspector.rows.iter().filter(|r| r.group == ADC).count();
        let summary = if adc_count > 0 {
            format!("{io_count} I/O · {adc_count} ADC")
        } else if io_count > 0 {
            format!("{io_count} I/O")
        } else {
            let connected = self.inspector.rows.iter().filter(|r| r.group != NET && !r.ends.is_empty()).count();
            format!("{connected} wired")
        };

        // Compact header: board + status on the left, I/O summary on the right only when it fits cleanly.
        let avail_w = ui.available_width();
        let show_summary = {
            let p = ui.painter();
            let bw = p.layout_no_wrap(board.clone(), FontId::monospace(13.), INK).size().x;
            let sw = p.layout_no_wrap(state_text.to_owned(), FontId::monospace(13.), state_color).size().x;
            let sum_w = p.layout_no_wrap(summary.clone(), FontId::monospace(11.), DIM).size().x;
            bw + sw + sum_w + if live { 38. } else { 26. } <= avail_w
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.strong(&board);
            if live {
                let (dot_rect, _) = ui.allocate_exact_size(vec2(6., 14.), Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 3., state_color);
            }
            ui.colored_label(state_color, state_text);
            if show_summary {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(&summary).size(11.).color(DIM)).on_hover_text(
                        "Counts wired signal pins. Analog and digital aliases can share a physical pin.",
                    );
                });
            }
        });

        let notes = self.model_notes();
        self.inspector.hovered = None;
        self.live.hovered = None;
        let hint = if avail_w < 210. { "Find pin…" } else { "Find pin or part…" };
        let search = search_field(
            ui,
            ui.id().with("pin-search"),
            &mut self.inspector.query,
            hint,
            vec2(ui.available_width(), 26.),
        );
        if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.inspector.query.clear();
        }

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = vec2(7., 2.);
            ui.spacing_mut().item_spacing.x = 3.;
            for (i, label) in ["All", "Inputs", "Outputs"].into_iter().enumerate() {
                if choice_value(ui, &mut self.inspector.filter, i, label).changed() {
                    self.inspector.clear();
                    self.live.selected = None;
                }
            }
        });
        if search.changed() {
            self.inspector.clear();
            self.live.selected = None;
        }

        // Subtle separator between fixed header and scrollable list.
        let (sep_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.), Sense::hover());
        ui.painter().hline(sep_rect.x_range(), sep_rect.center().y, Stroke::new(1_f32, SOFT_BORDER));

        // Compute primary item ownership per row so extra/secondary analog controls have accurate
        // counts and canvas-to-inspector reveal sync.
        let primary_items: Vec<Option<usize>> = self
            .inspector
            .rows
            .iter()
            .map(|row| {
                self.live
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| row.names(item))
                    // Of several displays on a pin, the one with a problem matters.
                    .min_by_key(|(_, item)| {
                        let good = contacts.pictures.get(&item.id).is_none_or(|p| p.good() != Some(false));
                        (item.slider().is_none(), good)
                    })
                    .map(|(idx, _)| idx)
            })
            .collect();
        let extra_analog_all: Vec<(usize, String)> = if live {
            self.live
                .items
                .iter()
                .enumerate()
                .filter(|(idx, item)| item.channel == Channel::Analog && !primary_items.contains(&Some(*idx)))
                .map(|(idx, item)| {
                    let pin = self
                        .inspector
                        .rows
                        .iter()
                        .find(|r| r.group == ADC && r.names(item))
                        .map_or_else(|| "Net".to_owned(), |r| r.name.clone());
                    (idx, pin)
                })
                .collect()
        } else {
            vec![]
        };

        if self.inspector.reveal {
            if let Some(live_idx) = self.live.selected
                && extra_analog_all.iter().any(|(idx, _)| *idx == live_idx)
            {
                self.inspector.selected = None;
                self.inspector.collapsed[ADC] = false;
            } else if let Some(i) = self.inspector.selected {
                match self.inspector.rows[i].group {
                    g if g < MAIN_GROUPS => self.inspector.collapsed[g] = false,
                    POWER | NET => self.inspector.show_plumbing = true,
                    UNUSED => self.inspector.show_unwired = true,
                    _ => {}
                }
            }
        }
        let query = self.inspector.query.trim().to_lowercase();
        let reveal = std::mem::take(&mut self.inspector.reveal);
        let mut visible = 0usize;

        let gutter = ui.spacing().scroll.bar_width;
        ScrollArea::vertical().id_salt("pin-list").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width((ui.available_width() - gutter).max(1.));
            ui.spacing_mut().item_spacing.y = 1.;
            if live && contacts.paused {
                ui.label(RichText::new("Paused · input changes apply on resume.").size(11.).color(MUTED));
            }
            if self.standalone_only {
                ui.colored_label(GOLD, crate::project::ESP_ADC_SIMULATION_LIMIT);
            }
            if let Some(target) = diagnostics::show(ui, &self.inspector, sample, stale) {
                let idx =
                    self.inspector.rows.iter().position(|row| row.pin == target || row.ends.contains(&target));
                self.inspector.reveal(idx);
                self.inspector.locate = self
                    .diagram
                    .pins
                    .get(&target)
                    .map(|v| v.0)
                    .or_else(|| self.diagram.parts.get(&target).map(|p| p.mid));
                ui.ctx().request_repaint();
            }

            // Main signal groups: Analog inputs, Digital inputs, Outputs, Other connections.
            for (group, name) in GROUPS.iter().enumerate().take(MAIN_GROUPS) {
                if self.inspector.filter == 1 && !matches!(group, ADC | INPUT)
                    || self.inspector.filter == 2 && group != OUTPUT
                {
                    continue;
                }
                let indices: Vec<usize> = self
                    .inspector
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.group == group && r.search.contains(&query))
                    .map(|(i, _)| i)
                    .collect();

                // Divider controls and secondary controls sharing an ADC pin.
                let extra_analog: Vec<(usize, String)> = if live && group == ADC && self.inspector.filter < 2 {
                    extra_analog_all
                        .iter()
                        .filter(|(idx, pin)| {
                            let item = &self.live.items[*idx];
                            format!("{pin} {} {} {}", item.id, item.kind, item.detail)
                                .to_lowercase()
                                .contains(&query)
                        })
                        .cloned()
                        .collect()
                } else {
                    vec![]
                };

                let count = indices.len() + extra_analog.len();
                if count == 0 {
                    continue;
                }
                visible += count;

                let open = !self.inspector.collapsed[group] || !query.is_empty();
                let header_title = match group {
                    ADC if live => {
                        if let Some(mv) = self.info["interactive"]["adc"]["reference_mv"].as_u64() {
                            format!("ANALOG INPUTS · {} V", mv as f64 / 1000.)
                        } else {
                            "ANALOG INPUTS".into()
                        }
                    }
                    INPUT if live => "CONTROLS · DIGITAL INPUTS".into(),
                    _ => name.to_uppercase(),
                };
                if paint_group_header(ui, &header_title, count, query.is_empty().then_some(open)) {
                    self.inspector.collapsed[group] = open;
                    if open {
                        if self.inspector.selected.is_some_and(|i| self.inspector.rows[i].group == group) {
                            self.inspector.selected = None;
                            self.live.selected = None;
                        } else if group == ADC
                            && self
                                .live
                                .selected
                                .is_some_and(|idx| extra_analog_all.iter().any(|(e, _)| *e == idx))
                        {
                            self.live.selected = None;
                        }
                    }
                }
                if !open {
                    continue;
                }

                for i in indices {
                    self.render_signal_row(ui, i, primary_items[i], sample, contacts, stale, analyzer, reveal);
                }

                for (item_idx, pin_tag) in extra_analog {
                    self.render_extra_control_row(ui, item_idx, &pin_tag, contacts, reveal);
                }
            }

            // Tucked-away sections (only under "All" filter).
            if self.inspector.filter == 0 {
                let plumbing: Vec<usize> = self
                    .inspector
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| matches!(r.group, POWER | NET) && r.search.contains(&query))
                    .map(|(i, _)| i)
                    .collect();
                if !plumbing.is_empty() {
                    visible += plumbing.len();
                    ui.add_space(4.);
                    let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.), Sense::hover());
                    ui.painter().hline(sep.x_range(), sep.center().y, Stroke::new(1_f32, SOFT_BORDER));
                    let open = self.inspector.show_plumbing || !query.is_empty();
                    if paint_group_header(
                        ui,
                        "POWER & INTERNAL NETS",
                        plumbing.len(),
                        query.is_empty().then_some(open),
                    ) {
                        self.inspector.show_plumbing = !open;
                        if open
                            && self
                                .inspector
                                .selected
                                .is_some_and(|i| matches!(self.inspector.rows[i].group, POWER | NET))
                        {
                            self.inspector.selected = None;
                            self.live.selected = None;
                        }
                    }
                    if open {
                        for i in plumbing {
                            self.render_signal_row(
                                ui,
                                i,
                                primary_items[i],
                                sample,
                                contacts,
                                stale,
                                analyzer,
                                reveal,
                            );
                        }
                    }
                }

                let unwired: Vec<usize> = self
                    .inspector
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.group == UNUSED && r.search.contains(&query))
                    .map(|(i, _)| i)
                    .collect();
                if !unwired.is_empty() {
                    visible += unwired.len();
                    let open = self.inspector.show_unwired || !query.is_empty();
                    if paint_group_header(ui, "UNWIRED PINS", unwired.len(), query.is_empty().then_some(open)) {
                        self.inspector.show_unwired = !open;
                        if open && self.inspector.selected.is_some_and(|i| self.inspector.rows[i].group == UNUSED)
                        {
                            self.inspector.selected = None;
                            self.live.selected = None;
                        }
                    }
                    if open {
                        for i in unwired {
                            self.render_signal_row(
                                ui,
                                i,
                                primary_items[i],
                                sample,
                                contacts,
                                stale,
                                analyzer,
                                reveal,
                            );
                        }
                    }
                }
            }

            if visible == 0 {
                ui.add_space(10.);
                ui.label(RichText::new("No matching pins").size(11.5).color(DIM));
            }

            if live || !notes.is_empty() || (self.info["interactive"].is_object() && !self.standalone_only) {
                ui.add_space(8.);
                let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.), Sense::hover());
                ui.painter().hline(sep.x_range(), sep.center().y, Stroke::new(1_f32, SOFT_BORDER));
                ui.add_space(4.);
                for note in notes {
                    ui.label(RichText::new(note).size(11.).color(MUTED));
                }
                if live {
                    ui.label(RichText::new("Qualitative GPIO · pulses may be missed.").size(10.5).color(DIM));
                    if self.info["interactive"]["adc"].is_object() {
                        ui.label(
                            RichText::new(
                                "ADC solver estimates · 100 µs step. Light, moisture and water are relative.",
                            )
                            .size(10.5)
                            .color(DIM),
                        );
                    }
                } else if self.info["interactive"].is_object() && !self.standalone_only {
                    ui.label(RichText::new("Press Run to simulate").size(11.).color(DIM));
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_signal_row(
        &mut self,
        ui: &mut Ui,
        i: usize,
        primary_item: Option<usize>,
        sample: Sample,
        contacts: &mut Contacts,
        stale: bool,
        analyzer: &mut Analyzer,
        reveal: bool,
    ) {
        let live = sample.ready;
        let row_pin = self.inspector.rows[i].pin.clone();
        let row_group = self.inspector.rows[i].group;
        let selected = self.inspector.selected == Some(i);

        let target = self.row_target(&self.inspector.rows[i]);
        let pin_short = self.inspector.rows[i].name.clone();
        let analyzer_avail = !stale && analyzer.contains(&pin_short);
        let pin_col_w = if pin_short.starts_with("GPIO") { 48. } else { 32. };

        ui.push_id(&row_pin, |ui| {
            let w = ui.available_width();
            let (_, area) = ui.allocate_space(vec2(w, ROW_H));
            let pointer_busy = ui.ctx().is_using_pointer();
            let row_hovered = ui.rect_contains_pointer(area) && !pointer_busy;

            // Determine right control kind in Live mode.
            let slider_level = if live {
                primary_item.and_then(|idx| {
                    let item = &self.live.items[idx];
                    if matches!(item.channel, Channel::Device(..)) && row_group != INPUT {
                        return None;
                    }
                    item.slider().map(|lvl| (idx, lvl))
                })
            } else {
                None
            };
            let toggle_item = if live && slider_level.is_none() {
                primary_item.filter(|&idx| {
                    let item = &self.live.items[idx];
                    !matches!(item.channel, Channel::Device(..)) && item.adjustable()
                })
            } else {
                None
            };

            let narrow = w < 228.;
            let right_w = if slider_level.is_some() {
                if narrow { 66. } else { 104. }
            } else if let Some(idx) = toggle_item {
                let (lbl, _) = self.live.items[idx].toggle_label(contacts);
                let lw = ui.painter().layout_no_wrap(lbl.to_owned(), FontId::monospace(11.), INK).size().x;
                (lw + 14.).clamp(48., 96.)
            } else if live && row_group == ADC {
                if narrow { 58. } else { 72. }
            } else {
                0.
            };

            // Determine row active styling before painting background.
            let (is_active_input, is_active_output) = if live {
                if let Some(idx) = toggle_item {
                    (self.live.items[idx].input_active(contacts), false)
                } else if row_group == OUTPUT {
                    let (_, _, active) = self.inspector.rows[i].output_state(
                        sample,
                        contacts,
                        primary_item.map(|idx| &self.live.items[idx]),
                    );
                    (false, active)
                } else {
                    (false, false)
                }
            } else {
                (false, false)
            };

            // Split area into clickable body on left and optional interactive control on right.
            let min_left = area.left() + 7. + pin_col_w + 6.;
            let (body_area, ctrl_area) = if right_w > 0. && (slider_level.is_some() || toggle_item.is_some()) {
                let (left, right) = area.split_left_right_at_x((area.right() - right_w - 6.).max(min_left));
                (
                    left,
                    Some(Rect::from_min_max(
                        pos2(right.left(), area.center().y - 10.),
                        pos2(area.right() - 4., area.center().y + 10.),
                    )),
                )
            } else {
                (area, None)
            };

            // Optional hover wave button just left of right control / value.
            let show_wave = analyzer_avail && !narrow && (row_hovered || selected);
            let (body_rect, wave_rect) = if show_wave && ctrl_area.is_some() {
                let (b, wr) =
                    body_area.split_left_right_at_x((body_area.right() - 22.).max(body_area.left() + 30.));
                (b, Some(Rect::from_center_size(wr.center(), vec2(18., 18.))))
            } else {
                (body_area, None)
            };

            let res = ui.interact(body_rect, ui.id().with("row"), Sense::click());
            let row = &self.inspector.rows[i];
            let (val_text, val_color) = if !live {
                (row.mode.clone(), DIM)
            } else if row_group == OUTPUT {
                let (t, c, _) = row.output_state(sample, contacts, primary_item.map(|idx| &self.live.items[idx]));
                (t, c)
            } else if row_group == ADC || (row_group == INPUT && toggle_item.is_none()) {
                let (t, c, _) = row.digital_reading(sample);
                (t, c)
            } else {
                (String::new(), DIM)
            };

            res.widget_info(|| {
                WidgetInfo::selected(
                    WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    selected,
                    format!("{pin_short} {} {val_text}", row.title),
                )
            });
            if res.gained_focus() && !res.clicked() {
                res.scroll_to_me(None);
            }

            if ui.is_rect_visible(area) {
                let p = ui.painter();
                // Background & left accent bar.
                if selected {
                    p.rect_filled(area, 2., ROW_SELECTED);
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS));
                } else if row_hovered || res.has_focus() {
                    let bg = if is_active_input {
                        FOCUS.gamma_multiply(0.12)
                    } else if is_active_output {
                        TEAL.gamma_multiply(0.11)
                    } else {
                        ROW_HOVER
                    };
                    p.rect_filled(area, 2., bg);
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS.gamma_multiply(0.45)));
                } else if is_active_input {
                    p.rect_filled(area, 2., FOCUS.gamma_multiply(0.07));
                } else if is_active_output {
                    p.rect_filled(area, 2., TEAL.gamma_multiply(0.06));
                }

                let y = area.center().y;
                let pin_color = if selected { FOCUS } else { DIM };
                text(p, pos2(area.left() + 7., y), Align2::LEFT_CENTER, &pin_short, 11.5, pin_color);

                let pin_col_w = if pin_short.starts_with("GPIO") { 48. } else { 32. };
                let mut x = area.left() + 7. + pin_col_w;

                // Unified single indicator dot for outputs (LED tint or generic output dot).
                if let Some(tint) = row.led {
                    let at = pos2(x + 4., y);
                    if !live {
                        p.circle_filled(at, 3.5, tint.gamma_multiply(0.85));
                    } else if is_active_output {
                        p.circle_filled(at, 6.0, tint.gamma_multiply(0.22));
                        p.circle_filled(at, 3.8, tint);
                    } else {
                        p.circle_stroke(at, 3.5, Stroke::new(1.4_f32, tint.gamma_multiply(0.48)));
                    }
                    x += 14.;
                } else if live && row_group == OUTPUT {
                    let at = pos2(x + 4., y);
                    if is_active_output {
                        p.circle_filled(at, 5.8, TEAL.gamma_multiply(0.20));
                        p.circle_filled(at, 3.5, TEAL);
                    } else {
                        p.circle_stroke(at, 3.5, Stroke::new(1.2_f32, DIM.gamma_multiply(0.65)));
                    }
                    x += 14.;
                }

                // Right-side non-interactive readout (Design mode, outputs, read-only ADC).
                let mut right_edge = body_rect.right() - 4.;
                if ctrl_area.is_none() {
                    if !val_text.is_empty() {
                        if live && row_group == ADC {
                            let bar_rect = Rect::from_min_max(
                                pos2(area.right() - right_w - 4., area.center().y - 10.),
                                pos2(area.right() - 4., area.center().y + 10.),
                            );
                            let share = sample
                                .adc_mv
                                .and_then(|mv| {
                                    let (_, _, reference) = adc_code(&self.info, row.number, mv[row.number])?;
                                    Some(f32::from(mv[row.number]) / reference as f32)
                                })
                                .unwrap_or(0.);
                            paint_scrub_bar(
                                ui,
                                bar_rect,
                                ui.id().with("adc-ro"),
                                share,
                                None,
                                &val_text,
                                false,
                                "",
                            );
                            right_edge = bar_rect.left() - 6.;
                        } else {
                            let p = ui.painter();
                            let vw =
                                p.layout_no_wrap(val_text.clone(), FontId::monospace(11.5), val_color).size().x;
                            text(p, pos2(area.right() - 6., y), Align2::RIGHT_CENTER, &val_text, 11.5, val_color);
                            right_edge = area.right() - vw - 12.;
                        }
                    }

                    // Hover wave button on rows without an interactive right control.
                    if show_wave && right_edge - x > 36. {
                        let wrect = Rect::from_center_size(pos2(right_edge - 9., y), vec2(18., 18.));
                        let wres = ui
                            .interact(wrect, ui.id().with("wave-ro"), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Show in logic analyzer");
                        let wh = wres.hovered() || wres.has_focus();
                        let p = ui.painter();
                        if wh {
                            p.rect_filled(wrect, 2., BTN_HOVER);
                        }
                        paint_wave_icon(p, wrect.center(), if wh { TEAL } else { MUTED });
                        if wres.clicked() {
                            analyzer.select(&pin_short);
                        }
                        right_edge = wrect.left() - 4.;
                    }
                }

                // Hover wave button for rows that have an interactive right control.
                if let Some(wrect) = wave_rect {
                    let wres = ui
                        .interact(wrect, ui.id().with("wave"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Show in logic analyzer");
                    let wh = wres.hovered() || wres.has_focus();
                    let p = ui.painter();
                    if wh {
                        p.rect_filled(wrect, 2., BTN_HOVER);
                    }
                    paint_wave_icon(p, wrect.center(), if wh { TEAL } else { MUTED });
                    if wres.clicked() {
                        analyzer.select(&pin_short);
                    }
                }

                // Row component/net title (clipped cleanly before controls; skip when space is exhausted).
                if right_edge > x + 6. {
                    let name_color = if matches!(row_group, POWER | NET | UNUSED)
                        || (live && row_group == OUTPUT && !is_active_output && val_color == DIM)
                    {
                        MUTED
                    } else {
                        INK
                    };
                    let p = ui.painter();
                    let clip = Rect::from_min_max(pos2(x, area.top()), pos2(right_edge, area.bottom()));
                    let title_p = p.with_clip_rect(clip.intersect(ui.clip_rect()));
                    let mut job =
                        text::LayoutJob::simple_singleline(row.title.clone(), FontId::monospace(12.), name_color);
                    job.wrap = text::TextWrapping::truncate_at_width(clip.width().max(1.));
                    let line = title_p.layout_job(job);
                    title_p.galley(pos2(x, y - line.size().y * 0.5), line, name_color);
                }
            }

            // Interactive right controls (A2 draggable bar or blueish inline toggle button).
            let mut dragging_this = false;
            if let Some(crect) = ctrl_area {
                if let Some((idx, level)) = slider_level {
                    let item_id = self.live.items[idx].id.clone();
                    let pos = *contacts.adc.entry(item_id.clone()).or_default();
                    let value = level.level(pos);
                    let span = f64::from(level.max - level.min).max(1.);
                    let share = ((value - f64::from(level.min)) / span) as f32;
                    let setting_text = compact_level(level, value);
                    let (left_lbl, right_lbl) = if row_group == ADC {
                        let v_str = sample.adc_mv.map_or_else(
                            || "Waiting".into(),
                            |mv| format!("{:.2} V", f64::from(mv[self.inspector.rows[i].number]) / 1000.),
                        );
                        (Some(setting_text.as_str()), v_str)
                    } else {
                        (None, setting_text.clone())
                    };
                    let tip = format!("{}: {}\nDrag horizontally to adjust", level.name, level.text(value));
                    let (bar_res, next_share) =
                        paint_scrub_bar(ui, crect, ui.id().with("scrub"), share, left_lbl, &right_lbl, true, &tip);
                    dragging_this = bar_res.as_ref().is_some_and(|r| r.dragged() || r.is_pointer_button_down_on());
                    if let Some(s) = next_share {
                        let next_val = f64::from(level.min) + f64::from(s) * span;
                        contacts.adc.insert(item_id, level.position(next_val));
                        self.live.selected = Some(idx);
                    }
                    if dragging_this || bar_res.as_ref().is_some_and(|r| r.hovered() && !pointer_busy) {
                        self.inspector.hovered = Some(i);
                        self.live.hovered = Some(idx);
                    }
                } else if let Some(idx) = toggle_item {
                    let (lbl, active) = self.live.items[idx].toggle_label(contacts);
                    let tip = if control::momentary(&self.live.items[idx].kind) {
                        if active { "Click to release" } else { "Click to latch pressed" }
                    } else {
                        "Click to toggle"
                    };
                    let btn = paint_inline_toggle(ui, crect, ui.id().with("toggle"), lbl, active, tip);
                    if btn.clicked() {
                        self.live.items[idx].press(&self.info["interactive"]["inputs"], contacts, true);
                        self.live.selected = Some(idx);
                    }
                }
            }

            let tip = {
                let row = &self.inspector.rows[i];
                if row.detail.is_empty() {
                    format!("{pin_short} · {}\nDouble-click to locate", row.title)
                } else {
                    format!("{pin_short} · {}\n{}\nDouble-click to locate", row.title, row.detail)
                }
            };
            let res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);

            if row_hovered || dragging_this {
                self.inspector.hovered = Some(i);
                if self.live.hovered.is_none() {
                    self.live.hovered = primary_item;
                }
            }
            if res.clicked() {
                self.inspector.selected =
                    if self.inspector.selected == Some(i) && !res.double_clicked() { None } else { Some(i) };
                self.live.selected = self.inspector.selected.and(primary_item);
            }
            if res.double_clicked() {
                self.inspector.locate = target;
            }

            let row = &self.inspector.rows[i];
            let copy_name = if row.pin.starts_with("uno.") { &row.name } else { &row.pin }.clone();
            context_menu(&res, |ui| {
                if analyzer_avail && item(ui, "Show in logic analyzer", "", true) {
                    analyzer.select(&pin_short);
                }
                if item(ui, "Show in circuit", "", true) {
                    self.inspector.locate = target;
                    self.inspector.selected = Some(i);
                    self.live.selected = primary_item;
                }
                if item(ui, "Copy pin name", "", true) {
                    ui.ctx().copy_text(copy_name.clone());
                }
            });

            if self.inspector.selected == Some(i) {
                if reveal {
                    res.scroll_to_me_animation(Some(Align::Min), style::ScrollAnimation::none());
                }
                self.render_drawer(ui, i, sample, contacts, stale, analyzer, primary_item, target);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_drawer(
        &mut self,
        ui: &mut Ui,
        i: usize,
        sample: Sample,
        contacts: &mut Contacts,
        stale: bool,
        analyzer: &mut Analyzer,
        primary_item: Option<usize>,
        target: Option<Pos2>,
    ) {
        let live = sample.ready;
        let pin_short = self.inspector.rows[i].name.clone();
        let analyzer_avail = !stale && analyzer.contains(&pin_short);

        let outer = Frame::NONE
            .fill(FIELD)
            .stroke(Stroke::new(1_f32, SOFT_BORDER))
            .corner_radius(CornerRadius { ne: 2, se: 2, ..Default::default() })
            .outer_margin(Margin { left: 10, right: 2, top: 2, bottom: 5 })
            .inner_margin(Margin::symmetric(9, 7))
            .show(ui, |ui| {
                ui.set_width((ui.available_width()).max(1.));
                ui.spacing_mut().item_spacing.y = 4.;
                ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);

                let row = &self.inspector.rows[i];
                // Part description & wiring plan.
                for id in &row.devices {
                    let desc = part_description(&self.info, id);
                    if !desc.is_empty() {
                        ui.label(RichText::new(desc).size(11.).color(MUTED));
                    }
                    if self.info["components"][part(id)]["kind"] == "Buzzer" {
                        ui.label(RichText::new("Sounds when HIGH").size(11.).color(MUTED));
                    }
                }
                if !row.detail.is_empty() {
                    ui.label(RichText::new(&row.detail).size(11.).color(INK));
                }
                for line in
                    gpio_details(&self.info, &row.pin, self.standalone_only || live).into_iter().flatten().skip(1)
                {
                    ui.label(RichText::new(line).size(11.).color(MUTED));
                }
                let board = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
                if embedded_lab::desktop::analog_only(board, &row.pin) {
                    ui.label(RichText::new("Analog only").size(11.).color(MUTED));
                }

                // Live ADC exact readout & code.
                if live
                    && row.group == ADC
                    && let Some(mv) = sample.adc_mv
                {
                    let reading_mv = mv[row.number];
                    let exact = if let Some((code, max, _)) = adc_code(&self.info, row.number, reading_mv) {
                        format!("{:.3} V  ·  ≈ {code}/{max}", f64::from(reading_mv) / 1000.)
                    } else {
                        format!("{:.3} V", f64::from(reading_mv) / 1000.)
                    };
                    ui.label(RichText::new(exact).size(11.).color(FOCUS));
                }

                // Live exact DragValue for slider items (ADC pot/sensor or HC-SR04 distance).
                if live && let Some(idx) = primary_item {
                    let is_device_trig = matches!(self.live.items[idx].channel, Channel::Device(..))
                        && self.inspector.rows[i].group != INPUT;
                    if !is_device_trig && let Some(level) = self.live.items[idx].slider() {
                        let id = self.live.items[idx].id.clone();
                        let pos = contacts.adc.entry(id).or_default();
                        let mut val = level.level(*pos);
                        let range = f64::from(level.min)..=f64::from(level.max);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(level.name).size(11.).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let field = ui.add(
                                    DragValue::new(&mut val)
                                        .speed(0.1)
                                        .fixed_decimals(1)
                                        .range(range)
                                        .suffix(level.suffix()),
                                );
                                if field.changed() || field.has_focus() || field.dragged() {
                                    self.live.selected = Some(idx);
                                }
                            });
                        });
                        *pos = level.position(val);
                    }
                    let row = &self.inspector.rows[i];
                    let followed = |item: &&Item| {
                        row.names(item) && matches!(item.channel, Channel::Device(..) | Channel::Display(..))
                    };
                    let several = self.live.items.iter().filter(followed).count() > 1;
                    for item in self.live.items.iter().filter(followed) {
                        let mut status = item.status(sample, contacts);
                        if several {
                            status = format!("{} · {status}", item.id);
                        }
                        ui.label(RichText::new(status).size(11.).color(item.tone(contacts)));
                    }
                }

                // Live pinMode mismatch warning if any.
                if let Some(msg) = diagnostics::row_mismatch(&self.inspector.rows[i], sample, stale) {
                    ui.label(RichText::new(msg).size(11.).color(GOLD));
                }

                if !live
                    && self.inspector.rows[i].pin.starts_with("uno.")
                    && !self.diagram.pins.contains_key(&self.inspector.rows[i].pin)
                {
                    ui.label(
                        RichText::new("Right-click the board to add a pin. Aliases share one terminal.")
                            .size(11.)
                            .color(MUTED),
                    );
                }

                // Direct net summary.
                let row = &self.inspector.rows[i];
                if !row.ends.is_empty() {
                    let net_line = row
                        .ends
                        .iter()
                        .map(|end| {
                            let id = part(end);
                            if id == "uno" || row.devices.iter().any(|d| part(d) == id) {
                                end.clone()
                            } else {
                                let desc = part_description(&self.info, id);
                                if desc.is_empty() { end.clone() } else { format!("{end} ({desc})") }
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    ui.label(RichText::new(net_line).size(10.5).color(DIM));
                } else {
                    ui.label(RichText::new("No wire on this label").size(10.5).color(DIM));
                }

                // Action buttons row.
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    if paint_drawer_button(ui, "Locate", false, false).clicked() {
                        self.inspector.locate = target;
                    }
                    if analyzer_avail && paint_drawer_button(ui, "Analyzer", true, true).clicked() {
                        analyzer.select(&pin_short);
                    }
                });
            });

        // Paint crisp 2px blue left accent bar on the drawer.
        let r = outer.response.rect;
        ui.painter().vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, FOCUS));
    }

    /// Renders an interactive analog control that does not own a dedicated ADC pin row
    /// (for example a potentiometer in a divider network or a secondary button on an ADC pin).
    fn render_extra_control_row(
        &mut self,
        ui: &mut Ui,
        item_idx: usize,
        pin_tag: &str,
        contacts: &mut Contacts,
        reveal: bool,
    ) {
        let item_id = self.live.items[item_idx].id.clone();
        let item_part = self.live.items[item_idx].part.clone();
        let item_detail = self.live.items[item_idx].detail.clone();
        let selected = self.live.selected == Some(item_idx) && self.inspector.selected.is_none();
        let pin_col_w = if pin_tag.starts_with("GPIO") { 48. } else { 32. };
        ui.push_id(("extra", &item_id), |ui| {
            let w = ui.available_width();
            let (_, area) = ui.allocate_space(vec2(w, ROW_H));
            let pointer_busy = ui.ctx().is_using_pointer();
            let row_hovered = ui.rect_contains_pointer(area) && !pointer_busy;
            let slider = self.live.items[item_idx].slider();
            let narrow = w < 228.;
            let right_w = if slider.is_some() {
                if narrow { 66. } else { 96. }
            } else {
                let (lbl, _) = self.live.items[item_idx].toggle_label(contacts);
                let lw = ui.painter().layout_no_wrap(lbl.to_owned(), FontId::monospace(11.), INK).size().x;
                (lw + 14.).clamp(48., 96.)
            };
            let min_left = area.left() + 7. + pin_col_w + 6.;
            let (body_rect, right_area) = area.split_left_right_at_x((area.right() - right_w - 6.).max(min_left));
            let ctrl_rect = Rect::from_min_max(
                pos2(right_area.left(), area.center().y - 10.),
                pos2(area.right() - 4., area.center().y + 10.),
            );
            let res = ui
                .interact(body_rect, ui.id().with("row"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{pin_tag} · {item_id}\n{item_detail}\nDouble-click to locate"));
            res.widget_info(|| {
                WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), selected, &item_id)
            });
            let active_in = slider.is_none() && self.live.items[item_idx].input_active(contacts);

            if ui.is_rect_visible(area) {
                let p = ui.painter();
                if selected {
                    p.rect_filled(area, 2., ROW_SELECTED);
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS));
                } else if row_hovered || res.has_focus() {
                    p.rect_filled(area, 2., if active_in { FOCUS.gamma_multiply(0.12) } else { ROW_HOVER });
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS.gamma_multiply(0.45)));
                } else if active_in {
                    p.rect_filled(area, 2., FOCUS.gamma_multiply(0.07));
                }
                let y = area.center().y;
                text(
                    p,
                    pos2(area.left() + 7., y),
                    Align2::LEFT_CENTER,
                    pin_tag,
                    11.5,
                    if selected { FOCUS } else { DIM },
                );
                let x = area.left() + 7. + pin_col_w;
                let right_edge = body_rect.right() - 4.;
                if right_edge > x + 6. {
                    let clip = Rect::from_min_max(pos2(x, area.top()), pos2(right_edge, area.bottom()));
                    let tp = p.with_clip_rect(clip.intersect(ui.clip_rect()));
                    let mut job = text::LayoutJob::simple_singleline(item_id.clone(), FontId::monospace(12.), INK);
                    job.wrap = text::TextWrapping::truncate_at_width(clip.width().max(1.));
                    let line = tp.layout_job(job);
                    tp.galley(pos2(x, y - line.size().y * 0.5), line, INK);
                }
            }

            let mut dragging_this = false;
            if let Some(level) = slider {
                let pos = *contacts.adc.entry(item_id.clone()).or_default();
                let value = level.level(pos);
                let span = f64::from(level.max - level.min).max(1.);
                let share = ((value - f64::from(level.min)) / span) as f32;
                let text_val = compact_level(level, value);
                let tip = format!("{}: {}\nDrag horizontally to adjust", level.name, level.text(value));
                let (bar_res, next_share) =
                    paint_scrub_bar(ui, ctrl_rect, ui.id().with("scrub"), share, None, &text_val, true, &tip);
                dragging_this = bar_res.as_ref().is_some_and(|r| r.dragged() || r.is_pointer_button_down_on());
                if let Some(s) = next_share {
                    let next_val = f64::from(level.min) + f64::from(s) * span;
                    contacts.adc.insert(item_id.clone(), level.position(next_val));
                    self.live.selected = Some(item_idx);
                }
            } else {
                let (lbl, active) = self.live.items[item_idx].toggle_label(contacts);
                let tip = if control::momentary(&self.live.items[item_idx].kind) {
                    if active { "Click to release" } else { "Click to latch pressed" }
                } else {
                    "Click to toggle"
                };
                let btn = paint_inline_toggle(ui, ctrl_rect, ui.id().with("toggle"), lbl, active, tip);
                if btn.clicked() {
                    self.live.items[item_idx].press(&self.info["interactive"]["inputs"], contacts, true);
                    self.live.selected = Some(item_idx);
                }
            }

            if row_hovered || dragging_this {
                self.live.hovered = Some(item_idx);
            }
            if res.clicked() {
                self.inspector.selected = None;
                self.live.selected = if selected && !res.double_clicked() { None } else { Some(item_idx) };
            }
            if res.double_clicked() {
                self.inspector.locate = self.diagram.parts.get(&item_part).map(|p| p.mid);
            }
            if selected {
                if reveal {
                    res.scroll_to_me_animation(Some(Align::Min), style::ScrollAnimation::none());
                }
                let outer = Frame::NONE
                    .fill(FIELD)
                    .stroke(Stroke::new(1_f32, SOFT_BORDER))
                    .corner_radius(CornerRadius { ne: 2, se: 2, ..Default::default() })
                    .outer_margin(Margin { left: 10, right: 2, top: 2, bottom: 5 })
                    .inner_margin(Margin::symmetric(9, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.));
                        ui.spacing_mut().item_spacing.y = 4.;
                        ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
                        let desc = part_description(&self.info, &item_id);
                        if !desc.is_empty() {
                            ui.label(RichText::new(desc).size(11.).color(MUTED));
                        }
                        ui.label(RichText::new(&item_detail).size(11.).color(DIM));
                        if let Some(level) = slider {
                            let pos = contacts.adc.entry(item_id.clone()).or_default();
                            let mut val = level.level(*pos);
                            let range = f64::from(level.min)..=f64::from(level.max);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(level.name).size(11.).color(MUTED));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add(
                                        DragValue::new(&mut val)
                                            .speed(0.1)
                                            .fixed_decimals(1)
                                            .range(range)
                                            .suffix(level.suffix()),
                                    );
                                });
                            });
                            *pos = level.position(val);
                        }
                        ui.add_space(2.);
                        if paint_drawer_button(ui, "Locate", false, false).clicked() {
                            self.inspector.locate = self.diagram.parts.get(&item_part).map(|p| p.mid);
                        }
                    });
                let r = outer.response.rect;
                ui.painter().vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, FOCUS));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_hit_and_row_highlight_follow_the_direct_wire_only() {
        let g = serde_json::from_str(include_str!("../../../../fixtures/multi.json")).unwrap();
        let mut canvas = Canvas::load(&g).unwrap();
        while canvas.routes.advance(&canvas.diagram) {}
        canvas.inspector_visible = true;
        let i = canvas.diagram.wires.iter().position(|w| w.iter().any(|end| end == "uno.D13")).unwrap();
        let pt = canvas.routes.paths[i]
            .windows(2)
            .map(|s| s[0].lerp(s[1], 0.5))
            .find(|&p| trace::wire_at(&canvas, p, 1.).is_some())
            .unwrap();
        canvas.inspect_at(pt, 1., false);
        assert_eq!(canvas.inspection_seed(), Some("uno.D13"));
        let row = &canvas.inspector.rows[canvas.inspector.selected.unwrap()];
        assert!(row.ends.iter().any(|p| p == "r1.1"));
        assert!(!row.ends.iter().any(|p| p == "red.A"));
        assert_eq!(row.devices, ["red"]);
        let mut trace = trace::Trace::default();
        for step in 0..100 {
            let input = RawInput { time: Some(f64::from(step) / 100.), ..Default::default() };
            let _ = Context::default().run(input, |ctx| trace.update(ctx, &canvas, None, 1.));
        }
        assert_eq!((trace.glow("r1.1"), trace.glow("red.A")), (1., 0.));
        assert!(canvas.clear_inspection());
        assert!(canvas.inspection_seed().is_none());
    }

    #[test]
    fn fixed_kit_requires_a_complete_graph_before_showing_modes() {
        let mut g: Value = serde_json::from_str(include_str!("../../../../fixtures/button.json")).unwrap();
        let complete = Canvas::load(&g).unwrap();
        assert_eq!(complete.inspector.rows[0].detail, "INPUT · external pull-up, active-low");
        assert_eq!(complete.inspector.rows[1].devices, ["led"]);
        g["wires"] = json!([]);
        let incomplete = Canvas::load(&g).unwrap();
        assert!(incomplete.inspector.rows.iter().all(|r| r.mode.is_empty()));
    }

    #[test]
    fn invalid_wiring_never_displays_a_sampled_level() {
        let g = json!({"version":2,"parts":{"uno":"Uno Rev3","led":"LED"},"layout":{"uno":[0,0],"led":[210,0]},"wires":[["led.A","uno.D4"]]});
        let canvas = Canvas::load(&g).unwrap();
        assert!(canvas.info["issue"].is_string());
        let d4 = canvas.inspector.rows.iter().find(|r| r.pin == "uno.D4").unwrap();
        assert_eq!(d4.title, "led");
        assert_eq!(d4.group, OTHER);
        assert_eq!(d4.digital_reading(Sample { ready: true, levels: 16, outputs: 16, adc_mv: None }).0, "");
    }
}
