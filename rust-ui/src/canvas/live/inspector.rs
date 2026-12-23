//! The editor and simulator share one index of the validated wiring snapshot.
//! Direct nets are distinct from the device that a digital plan drives through a resistor.
use super::*;
mod diagnostics;
use crate::run::analyzer::Analyzer;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinPrefs {
    pub watch: BTreeSet<String>,
    collapsed: [bool; 7],
}
impl Default for PinPrefs {
    fn default() -> Self {
        Self { watch: BTreeSet::new(), collapsed: [false, false, false, false, true, true, true] }
    }
}

impl PinPrefs {
    fn star(&mut self, ui: &mut Ui, r: Rect, key: String) {
        let on = self.watch.contains(&key);
        let enabled = on || self.watch.len() < 64;
        let res = ui.interact(r, ui.id().with("watch"), Sense::click());
        let label = if on {
            "Remove from Watch"
        } else if enabled {
            "Add to Watch"
        } else {
            "Watch is full · remove a pin first"
        };
        res.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, on, &key));
        let color = if on {
            GOLD
        } else if res.hovered() || res.has_focus() {
            INK
        } else {
            MUTED
        };
        let mut star: Vec<_> = (0..10)
            .map(|i| {
                r.center()
                    + Vec2::angled(std::f32::consts::PI * (i as f32 / 5. - 0.5))
                        * if i % 2 == 0 { 7. } else { 3.4 }
            })
            .collect();
        star.push(star[0]);
        ui.painter().add(Shape::line(star, Stroke::new(if on { 2_f32 } else { 1_f32 }, color)));
        if res.on_hover_text(label).clicked() && enabled {
            if on {
                self.watch.remove(&key);
            } else {
                self.watch.insert(key);
            }
        }
    }
}

const GROUPS: [&str; 7] = [
    "Analog inputs",
    "Digital inputs",
    "Digital outputs",
    "Other connections",
    "Power & ground",
    "Internal nets",
    "Unwired labels",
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
    ends: Vec<String>,
    devices: Vec<String>,
    number: usize,
    mode: String,
    detail: String,
    title: String,
    search: String,
    led: Option<Color32>,
}

fn part(end: &str) -> &str {
    end.split_once('.').map_or(end, |p| p.0)
}

fn describe_part(info: &Value, id: &str) -> String {
    format!("{id} · {}", part_description(info, id))
}
fn part_description(info: &Value, id: &str) -> String {
    let c = &info["components"][part(id)];
    let kind = c["kind"].as_str().unwrap_or_default();
    let value = property(kind).map(|p| p.display(c)).unwrap_or_default();
    if value.is_empty() { kind.into() } else { format!("{kind} · {value}") }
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
            ends.join("  ·  ")
        } else if !adjacent.is_empty() {
            adjacent.join(", ")
        } else if ends.is_empty() {
            "Unwired".into()
        } else {
            ends.iter().filter(|p| p.as_str() != pin).cloned().collect::<Vec<_>>().join(", ")
        };
        let mut search = format!("{label} {title} {mode} {detail} {} {}", GROUPS[group], ends.join(" "));
        for id in devices.iter().map(String::as_str).chain(adjacent) {
            search.push_str(&describe_part(info, id));
        }
        let led = devices.first().and_then(|id| {
            match (info["components"][part(id)]["kind"].as_str()?, id.split_once('.')) {
                ("LED", _) => Some(paint::symbol_state(info, id, None).tint),
                ("RGB LED", Some((_, color))) => Some(symbol::rgb_tint(color)),
                _ => None,
            }
        });
        Self {
            group,
            pin: pin.into(),
            ends,
            devices,
            number,
            mode,
            detail,
            title,
            led,
            search: search.to_lowercase(),
        }
    }

    /// Whether this is a pin of an item. Those of a device carry the name of their terminal.
    fn names(&self, item: &Item) -> bool {
        let device = matches!(item.channel, Channel::Device(..));
        self.devices.iter().any(|name| *name == item.id || device && part(name) == item.id)
    }

    fn reading(&self, sample: Sample) -> (String, Color32) {
        if sample.ready {
            match self.group {
                ADC => {
                    return sample.adc_mv.map_or_else(
                        || ("Waiting".into(), MUTED),
                        |mv| (format!("{:.3} V", f64::from(mv[self.number]) / 1000.), FOCUS),
                    );
                }
                OUTPUT if sample.outputs & (1 << self.number) == 0 => return ("Undriven".into(), GOLD),
                INPUT | OUTPUT => {
                    return if sample.levels & (1 << self.number) != 0 {
                        ("HIGH".into(), TEAL)
                    } else {
                        ("LOW".into(), INK)
                    };
                }
                _ => {}
            }
        }
        (self.mode.clone(), if self.group == ADC { FOCUS } else { MUTED })
    }

    fn details(&self, ui: &mut Ui, info: &Value, standalone: bool, live: bool) -> bool {
        Frame::NONE
            .fill(FIELD)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
                if !self.detail.is_empty() {
                    ui.small(format!("Plan · {}", self.detail));
                }
                for line in gpio_details(info, &self.pin, standalone || live).into_iter().flatten().skip(1) {
                    ui.small(line);
                }
                let board = info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
                if embedded_lab::desktop::analog_only(board, &self.pin) {
                    ui.small("Analog only");
                }
                for id in &self.devices {
                    if !live {
                        ui.label(describe_part(info, id));
                    }
                    if info["components"][id]["kind"] == "Buzzer" {
                        ui.small("Sounds when HIGH");
                    }
                }
                if !self.ends.is_empty() {
                    ui.small("Direct net");
                    for end in &self.ends {
                        let id = part(end);
                        if id == "uno" || self.devices.iter().any(|d| part(d) == id) {
                            ui.label(end);
                        } else {
                            ui.label(format!("{end} · {}", part_description(info, id)));
                        }
                    }
                } else {
                    ui.small("No wire on this label");
                }
                ui.button("Locate").clicked()
            })
            .inner
    }

    fn adc_bar(&self, ui: &mut Ui, info: &Value, mv: u16) {
        let adc = &info["interactive"]["adc"];
        let Some(reference) = adc["reference_mv"].as_u64().filter(|&n| n > 0) else { return };
        let esp = adc["gpios"][self.number].is_u64();
        let max = if !esp {
            1023
        } else if info["graph"]["parts"]["uno"] == "ESP esp32s2" {
            8191
        } else {
            4095
        };
        let code = (u64::from(mv) * max + if esp { reference / 2 } else { 0 }) / reference;
        ui.add(
            ProgressBar::new(f32::from(mv) / reference as f32)
                .fill(rgb(0x37577b))
                .desired_height(17.)
                .text(format!("≈ {code}/{max}")),
        );
    }

    fn header(&self, ui: &mut Ui, selected: bool, sample: Sample, prefs: &mut PinPrefs, key: String) -> Response {
        let w = ui.available_width();
        let (value, color) = self.reading(sample);
        let narrow = w < 222. && !value.is_empty();
        let (_, area) = ui.allocate_space(vec2(w, if narrow { 44. } else { 30. }));
        let r = if self.group != NET {
            let (body, star) = area.split_left_right_at_x(area.right() - 22.);
            prefs.star(ui, star, key);
            body
        } else {
            area
        };
        let res = ui.interact(r, ui.id().with("row"), Sense::click());
        let pin = self.pin.strip_prefix("uno.").unwrap_or("Net");
        res.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::SelectableLabel,
                ui.is_enabled(),
                selected,
                format!("{pin} {} {value}", self.title),
            )
        });
        if res.gained_focus() && !res.clicked() {
            res.scroll_to_me(None);
        }
        if !ui.is_rect_visible(r) {
            return res;
        }
        let p = ui.painter();
        if selected || res.hovered() || res.has_focus() {
            p.rect_filled(r, 3., if selected { rgb(0x233345) } else { rgb(0x2a2c30) });
            p.vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, FOCUS));
        }
        let y = r.top() + 15.;
        text(p, pos2(r.left() + 7., y), Align2::LEFT_CENTER, pin, 13., if selected { FOCUS } else { INK });
        let mut x = r.left() + if pin.starts_with("GPIO") { 62. } else { 43. };
        if let Some(tint) = self.led {
            p.circle_filled(pos2(x + 4., y), 4., tint);
            x += 14.;
        }
        let end = if value.is_empty() || narrow {
            r.right() - 5.
        } else {
            r.right() - (14. + value.len() as f32 * 8.).max(60.)
        };
        let clip = Rect::from_min_max(pos2(x, r.top()), pos2(end, r.bottom()));
        let title = p.with_clip_rect(clip.intersect(ui.clip_rect()));
        let mut job =
            eframe::egui::text::LayoutJob::simple_singleline(self.title.clone(), FontId::monospace(13.), INK);
        job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(clip.width().max(1.));
        let line = title.layout_job(job);
        title.galley(pos2(x, y - line.size().y * 0.5), line, INK);
        if narrow {
            text(p, pos2(x, y + 18.), Align2::LEFT_CENTER, &value, 12., color);
        } else {
            if matches!(value.as_str(), "HIGH" | "LOW") {
                let at = pos2(r.right() - 50., y);
                if value == "HIGH" {
                    p.circle_filled(at, 3.5, TEAL);
                } else {
                    p.circle_stroke(at, 3.5, Stroke::new(1_f32, MUTED));
                }
            }
            text(p, pos2(r.right() - 6., y), Align2::RIGHT_CENTER, &value, 13., color);
        }
        res.on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("{pin} · {}\n{}\nDouble-click to locate", self.title, self.detail))
    }
}

#[derive(Default)]
pub(crate) struct Inspector {
    rows: Vec<Row>,
    query: String,
    filter: usize,
    issues: Vec<diagnostics::Issue>,
    selected: Option<usize>,
    hovered: Option<usize>,
    reveal: bool,
    pub(crate) locate: Option<Pos2>,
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
        if self.filter != 3 {
            self.filter = 0;
        }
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
        if let Some(pin) = self.diagram.hit(pt) {
            if running || self.inspector_visible {
                self.inspector.reveal(
                    self.inspector
                        .rows
                        .iter()
                        .position(|r| r.pin == pin)
                        .or_else(|| self.inspector.rows.iter().position(|r| r.ends.contains(&pin))),
                );
            }
        } else if let Some(id) = self.diagram.body(pt) {
            if id == "uno" {
                return;
            }
            let label = self.diagram.parts[&id].label.contains(pt);
            if label || self.inspector_visible {
                self.inspector.reveal_part(&id);
                self.show_inspector = label && self.inspector.selected.is_some();
            }
        } else if let Some(end) = trace::wire_at(self, pt, z) {
            let index = self.inspector.rows.iter().position(|r| r.ends.iter().any(|p| p == end));
            self.inspector.reveal(index);
            self.show_inspector = index.is_some();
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
}

impl Canvas {
    pub fn pins(
        &mut self,
        ui: &mut Ui,
        sample: Sample,
        contacts: &mut Contacts,
        stale: bool,
        prefs: &mut PinPrefs,
        analyzer: &mut Analyzer,
    ) {
        let board = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
        let profile = embedded_lab::desktop::wiring_board(board).unwrap_or_default();
        let key = |r: &Row| format!("{profile}/{}", r.pin.trim_start_matches("uno."));
        let live = sample.ready;
        let state = if live && stale {
            "Previous snapshot"
        } else if live && contacts.paused {
            "Paused"
        } else if live {
            "Live"
        } else {
            "Design"
        };
        ui.horizontal_wrapped(|ui| {
            ui.strong(board);
            ui.colored_label(
                if live && (stale || contacts.paused) {
                    GOLD
                } else if live {
                    TEAL
                } else {
                    MUTED
                },
                state,
            );
        });
        let connected = self.inspector.rows.iter().filter(|r| r.group != NET && !r.ends.is_empty()).count();
        ui.small(format!("{connected} wired · {}", if live { "Simulated samples" } else { "Expected modes" }))
            .on_hover_text(
                "Counts board labels with connections. Analog and digital aliases can share a physical pin.",
            );
        let notes = self.model_notes();
        let s = &mut self.inspector;
        s.hovered = None;
        self.live.hovered = None;
        let hint = if ui.available_width() < 220. { "Find pin…" } else { "Find pin or component…" };
        let search =
            search_field(ui, ui.id().with("pin-search"), &mut s.query, hint, vec2(ui.available_width(), 30.));
        if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            s.query.clear();
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 5.;
            for (i, label) in ["All", "Inputs", "Outputs", "Watch"].into_iter().enumerate() {
                if ui.selectable_value(&mut s.filter, i, label).changed() {
                    s.clear();
                    self.live.selected = None;
                }
            }
        });
        if search.changed() {
            s.clear();
            self.live.selected = None;
        }
        if s.reveal
            && let Some(i) = s.selected
        {
            prefs.collapsed[s.rows[i].group] = false;
        }
        let query = s.query.trim().to_lowercase();
        let reveal = std::mem::take(&mut s.reveal);
        let mut visible = 0;

        // Keep the expanded handle inside the gutter beside the watch stars.
        let gutter = ui.spacing().scroll.bar_width;
        ScrollArea::vertical().id_salt("pin-list").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width((ui.available_width() - gutter).max(1.));
            ui.spacing_mut().item_spacing.y = 2.;
            if live && contacts.paused {
                ui.small("Samples paused. Input settings apply on resume.");
            }
            if self.standalone_only {
                ui.colored_label(GOLD, crate::project::ESP_ADC_SIMULATION_LIMIT);
            }
            if let Some(target) = diagnostics::show(ui, s, sample, stale) {
                s.reveal(s.rows.iter().position(|row| row.pin == target || row.ends.contains(&target)));
                s.locate = self
                    .diagram
                    .pins
                    .get(&target)
                    .map(|v| v.0)
                    .or_else(|| self.diagram.parts.get(&target).map(|p| p.mid));
                ui.ctx().request_repaint();
            }
            for (group, name) in GROUPS.iter().enumerate() {
                if s.filter == 1 && !matches!(group, ADC | INPUT) || s.filter == 2 && group != OUTPUT {
                    continue;
                }
                let rows: Vec<_> = s
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| {
                        r.group == group
                            && r.search.contains(&query)
                            && (s.filter != 3 || prefs.watch.contains(&key(r)))
                    })
                    .collect();
                let count = rows.len();
                if count == 0 {
                    continue;
                }
                visible += count;
                ui.add_space(5.);
                let open = !prefs.collapsed[group] || !query.is_empty() || s.filter == 3;
                let title = format!("{}  {count}", name.to_uppercase());
                if !query.is_empty() || s.filter == 3 {
                    ui.small(title);
                } else if ui
                    .add(
                        Button::new(
                            RichText::new(format!("{} {title}", if open { "−" } else { "+" }))
                                .size(12.)
                                .color(MUTED),
                        )
                        .frame(false),
                    )
                    .clicked()
                {
                    prefs.collapsed[group] = open;
                    if open && s.selected.is_some_and(|i| s.rows[i].group == group) {
                        s.selected = None;
                        self.live.selected = None;
                    }
                }
                if !open {
                    continue;
                }
                for (i, row) in rows {
                    ui.push_id(&row.pin, |ui| {
                        let res = row.header(ui, s.selected == Some(i), sample, prefs, key(row));
                        let device =
                            row.devices.first().or_else(|| (row.group == NET).then(|| row.ends.first()).flatten());
                        let target = device
                            .and_then(|d| self.diagram.parts.get(part(d)))
                            .map(|p| p.mid)
                            .or_else(|| self.diagram.pins.get(&row.pin).map(|v| v.0))
                            .or_else(|| {
                                let name = row.pin.strip_prefix("uno.")?;
                                let alias = self.info["pin_aliases"][name].as_str();
                                alias
                                    .and_then(|a| self.diagram.pins.get(&format!("uno.{a}")).map(|v| v.0))
                                    .or_else(|| self.diagram.parts.get("uno").map(|p| p.mid))
                            });
                        let item = self.live.items.iter().position(|item| row.names(item));
                        if res.hovered() {
                            s.hovered = Some(i);
                            self.live.hovered = item;
                        }
                        if res.clicked() {
                            s.selected =
                                if s.selected == Some(i) && !res.double_clicked() { None } else { Some(i) };
                            self.live.selected = s.selected.and(item);
                        }
                        if res.double_clicked() {
                            s.locate = target;
                        }
                        let pin = row.pin.trim_start_matches("uno.");
                        let available = !stale && analyzer.contains(pin);
                        res.context_menu(|ui| {
                            if available && ui.button("Show in logic analyzer").clicked() {
                                analyzer.select(pin);
                                ui.close();
                            }
                            if ui.button("Locate").clicked() {
                                s.locate = target;
                                s.selected = Some(i);
                                self.live.selected = item;
                                ui.close();
                            }
                            if ui.button("Copy pin name").clicked() {
                                ui.ctx().copy_text(row.pin.trim_start_matches("uno.").to_owned());
                                ui.close();
                            }
                        });
                        let selected = s.selected == Some(i);
                        if selected {
                            if reveal {
                                res.scroll_to_me_animation(Some(Align::Min), style::ScrollAnimation::none());
                            }
                            if available && ui.button("Show in logic analyzer").clicked() {
                                analyzer.select(pin);
                            }
                            if !live && row.pin.starts_with("uno.") && !self.diagram.pins.contains_key(&row.pin) {
                                ui.small("Right-click the board to add a pin. Aliases share one terminal.");
                            }
                            if row.details(ui, &self.info, self.standalone_only, live) {
                                s.locate = target;
                            }
                        }
                        if live
                            && group == ADC
                            && let Some(mv) = sample.adc_mv
                        {
                            row.adc_bar(ui, &self.info, mv[row.number]);
                        }
                        if live {
                            // What slides or turns is always in view, beside the pin that shows its answer.
                            let shown = |item: &Item| match item.channel {
                                Channel::Device(_, echo) => (group == INPUT) == echo.is_some(),
                                _ => selected || group == ADC,
                            };
                            for (index, item) in
                                self.live.items.iter().enumerate().filter(|(_, it)| row.names(it) && shown(it))
                            {
                                let card =
                                    ui.push_id(&item.id, |ui| item.card(ui, sample, contacts, &self.live.loads.active, &self.info)).inner;
                                if card.response.contains_pointer() {
                                    s.hovered = Some(i);
                                    self.live.hovered = Some(index);
                                }
                                if card.inner.selected {
                                    self.live.selected = Some(index);
                                }
                                if card.inner.locate {
                                    s.locate = self.diagram.parts.get(&item.part).map(|p| p.mid);
                                }
                            }
                        }
                    });
                }
                if live
                    && group == ADC
                    && let Some(mv) = self.info["interactive"]["adc"]["reference_mv"].as_u64()
                {
                    ui.small(format!("ADC inputs · {} V reference", mv as f64 / 1000.));
                    ui.small("Solver estimates. Firmware may sample a different instant.");
                }
            }
            if live && s.filter < 2 {
                for (index, item) in self.live.items.iter().enumerate() {
                    if item.channel != Channel::Analog
                        || s.rows.iter().any(|r| r.names(item))
                        || !format!("{} {}", item.id, item.kind).to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    visible += 1;
                    let card = ui.push_id(&item.id, |ui| item.card(ui, sample, contacts, &self.live.loads.active, &self.info)).inner;
                    if reveal && self.live.selected == Some(index) {
                        card.response.scroll_to_me_animation(None, style::ScrollAnimation::none());
                    }
                    if card.response.contains_pointer() {
                        self.live.hovered = Some(index);
                    }
                    if card.inner.selected {
                        self.live.selected = Some(index);
                    }
                    if card.inner.locate {
                        s.locate = self.diagram.parts.get(&item.part).map(|p| p.mid);
                    }
                }
            }
            if visible == 0 {
                ui.weak(if s.filter == 3 && query.is_empty() {
                    "Star a pin in All to watch it on this board."
                } else {
                    "No matching pins"
                });
            }
            ui.add_space(6.);
            ui.separator();
            if !notes.is_empty() {
                ui.small("Digital model");
                for note in notes {
                    ui.label(note);
                }
            }
            if live {
                ui.small("Qualitative GPIO · pulses may be missed.");
                if self.info["interactive"]["adc"].is_object() {
                    ui.small("ADC solver · 100 µs step. Levels are requested settings. Light, moisture and water are relative.");
                }
            } else if self.info["interactive"].is_object() && !self.standalone_only {
                ui.small("F5 to simulate");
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
        trace.update(&Context::default(), &canvas, None, 1.);
        assert!(trace.pins.contains_key("r1.1"));
        assert!(!trace.pins.contains_key("red.A"));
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
        assert_eq!(d4.reading(Sample { ready: true, levels: 16, outputs: 16, adc_mv: None }).0, "");
    }
}
