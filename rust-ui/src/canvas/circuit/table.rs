//! Every pin with its parts, the switch for each, and what they take. The line at the bottom says
//! what is wrong and offers a repair.
use super::rows::{Row, Rows, rows};
use super::*;
use embedded_lab::desktop::analog::{Finding, Load, quantity, reads_high};

/// What the table shows and how far to trust it.
pub(super) const ABOUT: &str = "Every pin with its parts, problems first. Calculated from the wiring with ideal parts. Real ones differ, so this does not prove that a circuit is safe.";

const ROW: f32 = 26.;
const HEADER: f32 = 22.;
const SIZE: f32 = 12.;
/// Between two columns, and beside the outer ones.
const GAP: f32 = 10.;
/// Two words such as LOW and HIGH, with the arrow of a menu.
const DRIVE: f32 = 128.;
/// The word beside the arrow of an input.
const MODE: f32 = 64.;
const READS: f32 = 66.;
const VOLTS: f32 = 56.;
/// Enough to tell parts apart.
const NAME: f32 = 24.;
/// Outputs take no more than this. Values stay near their names in a wide window.
const WIDEST: f32 = 780.;
/// Outputs and inputs have a side each from here on.
const TWO: f32 = 730.;

/// The name of its part. A supply or all pins together have none.
fn label<'a>(row: &Row<'a>) -> &'a str {
    match row.part {
        Some("uno") => "All pins",
        Some(name) if part_of(name).is_none() => "Supply",
        Some(name) => name,
        None if row.sum => "together",
        None => "",
    }
}

/// Words for the button of a repair.
fn action(info: &Value, change: &Change) -> String {
    match change {
        Change::Ohms { ohms, .. } => format!("Use {}", quantity(f64::from(*ohms), "Ω")),
        Change::Wire { to, .. } => format!("Connect to {}", title(info, to)),
        Change::Drive { drive: Drive::PullDown, .. } => "Use pull-down".into(),
        Change::Drive { .. } => "Use pull-up".into(),
    }
}

/// The problem of a row that has no load to show.
fn trouble(finding: &Finding) -> &'static str {
    match finding.problem {
        Problem::Unwired => "Not wired",
        Problem::Short => "Short circuit",
        _ => "No values",
    }
}

fn amount(load: &Load) -> String {
    // Leakage of an ideal diode is no news.
    let value = if load.value.abs() < 1e-7 { 0. } else { load.value.abs() };
    if load.unit == "V" { quantity(load.value, "V") } else { quantity(value, load.unit) }
}

fn level(volts: f64) -> String {
    // The same goes for what is left over a closed contact.
    quantity(if volts.abs() < 1e-5 { 0. } else { volts }, "V")
}

fn percent(load: &Load) -> Option<String> {
    // At a limit of 0 V any amount is too much.
    let share = load.share().filter(|share| share.is_finite())?;
    let percent = (share * 100.).round();
    Some(if percent > 999. { "> 999 %".into() } else { format!("{percent:.0} %") })
}

fn width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), FontId::monospace(SIZE), INK).size().x
}

/// Where each column is. Narrow panels leave out the less important ones.
#[derive(Clone, Copy)]
struct Columns {
    pin: Rangef,
    /// Beside an input: how the pin reads it.
    mode: Option<Rangef>,
    part: Rangef,
    /// The switch. A panel without room for it still has the names.
    control: Option<Rangef>,
    volts: Option<Rangef>,
    now: Option<Rangef>,
    most: Option<Rangef>,
    bar: Option<Rangef>,
    /// The percentage of an output, or what an input reads.
    last: Option<Rangef>,
}

impl Columns {
    /// `pin` and `part` are the widths of the longest names. `values` leaves only names and switches
    /// if it is false.
    fn outputs(area: Rangef, pin: f32, part: f32, values: bool) -> Self {
        let control = Some(DRIVE).filter(|width| area.span() >= 4. * GAP + pin + width + NAME);
        let mut left = area.span() - 4. * GAP - pin - control.unwrap_or(-GAP) - part;
        let mut take = |width: f32| {
            let fits = values && left >= width + GAP;
            left -= if fits { width + GAP } else { 0. };
            fits.then_some(width)
        };
        // In the order of importance.
        let now = take(58.);
        let load = take(44. + GAP + 38.);
        let volts = take(VOLTS);
        let most = take(58.);
        let longer = if load.is_some() { left.clamp(0., 160.) } else { 0. };
        let mut x = area.min + GAP;
        let mut place = |width: f32| {
            let column = Rangef::new(x, x + width);
            x += width + GAP;
            column
        };
        Self {
            pin: place(pin),
            mode: None,
            control: control.map(&mut place),
            part: place((part + left - longer).max(NAME)),
            volts: volts.map(&mut place),
            now: now.map(&mut place),
            most: most.map(&mut place),
            bar: load.map(|_| place(38. + longer)),
            last: load.map(|_| place(44.)),
        }
    }

    /// `control` is the width of the longest switch.
    fn inputs(area: Rangef, pin: f32, part: f32, control: f32, values: bool) -> Self {
        let fixed = 4. * GAP + 4. + pin + switch::ARROW;
        let control = Some(control).filter(|width| area.span() >= fixed + width + NAME);
        let mut left = area.span() - fixed - control.unwrap_or(-GAP) - part;
        let mut take = |width: f32| {
            let fits = values && left >= width;
            left -= if fits { width } else { 0. };
            fits.then_some(width)
        };
        let last = take(READS + GAP);
        let mode = switch::ARROW + take(MODE).unwrap_or_default();
        let volts = take(VOLTS + GAP);
        let mut x = area.min + GAP;
        let mut place = |width: f32, gap: f32| {
            let column = Rangef::new(x, x + width);
            x += width + gap;
            column
        };
        Self {
            pin: place(pin, 4.),
            mode: Some(place(mode, GAP)),
            part: place((part + left.min(0.)).max(NAME), GAP),
            control: control.map(|width| place(width, GAP + left.max(0.))),
            volts: volts.map(|_| place(VOLTS, GAP)),
            now: None,
            most: None,
            bar: None,
            last: last.map(|_| place(READS, GAP)),
        }
    }

    /// All that inputs have to show.
    fn inputs_width(pin: f32, part: f32, control: f32) -> f32 {
        pin + 4. + switch::ARROW + MODE + part + control + VOLTS + READS + 7. * GAP
    }
}

/// Rows with the same columns, below each other.
struct Side<'a> {
    rows: &'a [Row<'a>],
    input: bool,
    columns: Columns,
    area: Rangef,
}

/// What the person did in the table.
enum Press {
    /// The row to select, and its part. None takes the selection back.
    Pick(Option<(String, Option<String>)>),
    Set(String, Setting),
    Repair(Change),
    Ask(String),
}

#[derive(Default)]
struct Events {
    press: Option<Press>,
    hovered: Vec<String>,
}

impl Circuit {
    /// What to know before relying on the values, and why: they are old, or not every state was tried.
    pub(super) fn note(&self) -> Option<(&'static str, &'static str)> {
        if !self.check.fresh() || !self.values.fresh() {
            return Some(("Calculating…", "The wiring or a state changed. New values follow."));
        }
        let sampled = self.check.value().is_some_and(|check| !check.complete);
        sampled.then_some((
            "Not every state",
            "There are too many states to try them all, so a problem can be missed.",
        ))
    }

    /// The state of a pin or part that the rows show.
    fn setting(&self, key: &str) -> Option<Setting> {
        let usual = self.values.value()?.states.get(key)?;
        if self.over_time && self.plot.pulses.contains(key) {
            return Some(Setting::Drive(Drive::Pulse));
        }
        // The chosen state follows the hand at once, before the values arrive.
        Some(*self.chosen.get(key).unwrap_or(usual))
    }

    /// What is wrong with a row and what to do. A selected one also has its voltages and limits.
    fn details(&self, info: &Value, row: &Row, input: bool, selected: bool) -> Vec<(String, Color32)> {
        let mut lines: Vec<(String, Color32)> = vec![];
        for (at, finding) in row.findings.iter().enumerate() {
            let repeated = row.findings[..at].iter().any(|other| other.fix == finding.fix);
            let fix = if repeated { String::new() } else { format!(" {}", finding.fix) };
            lines.push((format!("{}{fix}", finding.text), color(finding.severity)));
        }
        if !selected {
            // The worst is enough until someone asks for more.
            lines.truncate(1);
            return lines;
        }
        let parts: Vec<_> = row.names.iter().copied().filter(|name| part_of(name).is_some()).collect();
        let mut facts = vec![];
        match row.pin {
            Some(pin) if !parts.is_empty() => {
                let (sign, between) = if input { ("←", ", ") } else { ("→", " → ") };
                facts.push(format!("{} {sign} {}", title(info, pin), parts.join(between)));
            }
            _ if parts.len() > 1 => facts.push(parts.join(" → ")),
            _ => (),
        }
        if let Some(most) = row.most.filter(|most| !most.when.is_empty()) {
            facts.push(format!("Highest {} ({})", amount(most), most.when));
        }
        if let Some(values) = self.values.value()
            && let Some(id) = row.part.and_then(part_of)
        {
            let prefix = format!("{id}.");
            let mut levels = vec![];
            for net in &values.nets {
                let Some(volts) = net.volts else { continue };
                let against =
                    net.zero.as_ref().map(|zero| format!(" against {}", title(info, zero))).unwrap_or_default();
                for terminal in net.pins.iter().filter_map(|pin| pin.strip_prefix(&prefix)) {
                    levels.push(format!("{terminal} at {}{against}", level(volts)));
                }
            }
            levels.sort();
            facts.extend(levels);
        }
        if let Some(most) = row.most {
            let limits = [("Recommended", most.recommended), ("Maximum", most.maximum)];
            for (name, limit) in limits {
                facts.extend(limit.map(|limit| format!("{name} {}", quantity(limit, most.unit))));
            }
            if !most.source.is_empty() {
                facts.push(most.source.to_owned());
            }
            // The same current goes through the others. Only another kind of limit is worth a word.
            let loads = self.check.value().into_iter().flat_map(|check| &check.loads);
            for load in loads.filter(|load| load.unit != most.unit && row.names.contains(&load.subject.as_str())) {
                if let Some(limit) = load.limit() {
                    let name = title(info, &load.subject);
                    facts.push(format!("{name} {} of {}", amount(load), quantity(limit, load.unit)));
                }
            }
        }
        if !facts.is_empty() {
            lines.push((facts.join(" · "), MUTED));
        }
        lines
    }

    /// The line at the bottom while no row is selected and nothing is wrong.
    fn summary(&self, info: &Value) -> String {
        let loads = self.values.value().map(|values| &values.loads[..]).unwrap_or_default();
        let total = |subject: &str| {
            let load = loads.iter().find(|load| load.subject == subject)?;
            let of = format!("{} of {}", amount(load), quantity(load.limit()?, load.unit));
            Some(match subject {
                "uno" if load.value < 0. => format!("All pins together take in {of}."),
                "uno" => format!("All pins together give {of}."),
                _ => format!("{} supplies {of}.", title(info, subject)),
            })
        };
        let totals = ["uno", "uno.5V", "uno.3V3"].into_iter().filter_map(total);
        totals.chain(["Select a row for its limits.".into()]).collect::<Vec<_>>().join(" ")
    }
}

impl Canvas {
    fn rows<'a>(&'a self, check: &'a Check) -> Rows<'a> {
        rows(check, self.circuit.values.value(), &self.info, |key| self.circuit.setting(key))
    }

    /// The widths of the longest pin, part and switch.
    fn widths(&self, ui: &Ui, rows: &[Row]) -> [f32; 3] {
        let longest = |names: &mut dyn Iterator<Item = f32>, least: f32| names.fold(least, f32::max);
        let control = |row: &Row| match row.setting {
            Some((part, Setting::Closed(_))) => {
                control::states(self.kind(part)).map(|state| switch::width(ui, state) + 14.).iter().sum()
            }
            Some(_) => 128_f32,
            None => 0.,
        };
        [
            longest(&mut rows.iter().filter_map(|row| row.pin).map(|pin| width(ui, title(&self.info, pin))), 24.),
            longest(&mut rows.iter().map(|row| width(ui, label(row))), 36.).min(120.),
            longest(&mut rows.iter().map(control), 96.),
        ]
    }

    fn kind(&self, part: &str) -> &str {
        self.info["components"][part]["kind"].as_str().unwrap_or_default()
    }

    pub(super) fn circuit_table(&mut self, ui: &mut Ui, g: &mut Value, locked: bool, ask: bool) -> Option<String> {
        let reveal = std::mem::take(&mut self.circuit.reveal);
        let check = match &self.circuit.check.result {
            Some(Ok(check)) => check,
            Some(Err(error)) => {
                notice(ui, &format!("No values. {error}"), AMBER);
                return None;
            }
            None => {
                notice(ui, "Calculating…", MUTED);
                return None;
            }
        };
        let rows = self.rows(check);
        if rows.outputs.is_empty() && rows.inputs.is_empty() {
            notice(ui, "Connect parts to the board to see their voltages and currents.", MUTED);
            return None;
        }
        let mut events = Events::default();
        let area = ui.max_rect();
        let selected = rows.outputs.iter().chain(&rows.inputs).position(|row| self.is_on(row));
        // Without a selection the worst problem is there to solve.
        let all = || rows.outputs.iter().map(|row| (row, false)).chain(rows.inputs.iter().map(|row| (row, true)));
        let worst = || {
            let found = all().filter(|(row, _)| !row.findings.is_empty());
            // The first of equals.
            found.reduce(|a, b| if b.0.severity() > a.0.severity() { b } else { a })
        };
        let subject = selected.and_then(|at| all().nth(at)).or_else(worst);
        let top = self.circuit_foot(ui, area, subject, selected.is_some(), locked, ask, &mut events);

        // The scroll bar is beside the rows, so that no value lies under it.
        let across = Rangef::new(area.left(), area.right() - 10.);
        let body = area.with_max_y(top);
        let fits = ((body.height() - HEADER) / ROW).floor().max(1.) as usize;
        let sides = self.sides(ui, &rows, across, fits);
        let mut inner = pane(ui, body, "circuit-rows");
        let ui = &mut inner;
        ui.spacing_mut().item_spacing.y = 0.;
        let beside = sides.len() > 1 && sides[0].area != sides[1].area;
        let (head, _) = ui.allocate_exact_size(vec2(area.width(), HEADER), Sense::hover());
        for side in if beside { &sides[..] } else { &sides[..1] } {
            header(ui, side, head.y_range());
        }
        ui.painter().hline(area.x_range(), head.bottom() - 0.5, SEP);
        ScrollArea::vertical().id_salt("circuit-rows").auto_shrink([false, false]).show(ui, |ui| {
            let heights = sides.iter().map(|side| side.rows.len() as f32 * ROW);
            let height = if beside {
                heights.fold(0., f32::max)
            } else {
                heights.sum::<f32>() + HEADER * (sides.len() - 1) as f32
            };
            let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            let mut y = space.top();
            for (at, side) in sides.iter().enumerate() {
                if beside {
                    y = space.top();
                } else if at > 0 {
                    header(ui, side, Rangef::new(y, y + HEADER));
                    ui.painter().hline(side.area, y + HEADER - 0.5, SEP);
                    y += HEADER;
                }
                for row in side.rows {
                    let rect = Rect::from_x_y_ranges(side.area, y..=y + ROW);
                    y += ROW;
                    let on =
                        selected.and_then(|at| all().nth(at)).is_some_and(|(first, _)| std::ptr::eq(first, row));
                    if on && reveal {
                        ui.scroll_to_rect(rect, None);
                    }
                    if ui.is_rect_visible(rect) {
                        self.circuit_row(ui, rect, row, side, on, locked, &mut events);
                    }
                }
            }
        });
        if beside {
            ui.painter().vline(sides[1].area.min, body.y_range(), SEP);
        }
        self.answer(ui.ctx(), g, events)
    }

    /// Outputs on the left and inputs on the right, or below each other if there is no room. One kind
    /// alone takes both sides if it is long.
    fn sides<'a>(&self, ui: &Ui, rows: &'a Rows<'a>, across: Rangef, fits: usize) -> Vec<Side<'a>> {
        let side = |rows: &'a [Row<'a>], input: bool, area: Rangef| {
            let [pin, part, control] = self.widths(ui, rows);
            let columns = if input {
                Columns::inputs(area, pin, part, control, true)
            } else {
                Columns::outputs(area, pin, part, true)
            };
            Side { rows, input, columns, area }
        };
        let (outputs, inputs) = (&rows.outputs[..], &rows.inputs[..]);
        let two = across.span() >= TWO;
        let halves = |first: f32, second: f32| {
            let middle = across.min + first.round();
            [Rangef::new(across.min, middle), Rangef::new(middle, (middle + second).min(across.max))]
        };
        if outputs.is_empty() || inputs.is_empty() {
            let input = outputs.is_empty();
            let all = if input { inputs } else { outputs };
            let half = (across.span() / 2.).min(WIDEST);
            if two && all.len() > fits {
                let (first, second) = all.split_at(all.len().div_ceil(2));
                let [left, right] = halves(half, half);
                return vec![side(first, input, left), side(second, input, right)];
            }
            let area = Rangef::new(across.min, across.max.min(across.min + WIDEST));
            return vec![side(all, input, area)];
        }
        if !two {
            return vec![side(outputs, false, across), side(inputs, true, across)];
        }
        let [pin, part, control] = self.widths(ui, inputs);
        let right = Columns::inputs_width(pin, part, control).min(across.span() * 0.45);
        let [left, right] = halves((across.span() - right).min(WIDEST), right);
        vec![side(outputs, false, left), side(inputs, true, right)]
    }

    /// The switches alone, beside the plot.
    pub(super) fn circuit_switches(&mut self, ui: &mut Ui, g: &mut Value, locked: bool) {
        let Some(check) = self.circuit.check.value() else { return };
        let mut events = Events::default();
        let mut rows = self.rows(check);
        rows.outputs.retain(|row| row.drive.is_some());
        rows.inputs.retain(|row| row.drive.is_some() || row.setting.is_some());
        let area = ui.max_rect().x_range();
        let across = Rangef::new(area.min, area.max - 8.);
        ScrollArea::vertical().id_salt("circuit-switches").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for (rows, input) in [(&rows.outputs, false), (&rows.inputs, true)] {
                let [pin, part, control] = self.widths(ui, rows);
                let columns = if input {
                    Columns::inputs(across, pin, part, control, false)
                } else {
                    Columns::outputs(across, pin, part, false)
                };
                let side = Side { rows, input, columns, area: across };
                for row in side.rows {
                    let (rect, _) = ui.allocate_exact_size(vec2(across.span(), ROW), Sense::hover());
                    let on = self.is_on(row);
                    self.circuit_row(ui, rect, row, &side, on, locked, &mut events);
                }
            }
        });
        self.answer(ui.ctx(), g, events);
    }

    fn is_on(&self, row: &Row) -> bool {
        match &self.circuit.picked {
            Some(picked) => row.has(picked),
            None => row.names.iter().filter_map(|name| part_of(name)).any(|id| self.selected.contains(id)),
        }
    }

    fn answer(&mut self, ctx: &Context, g: &mut Value, events: Events) -> Option<String> {
        if self.circuit.hovered != events.hovered {
            self.circuit.hovered = events.hovered;
            ctx.request_repaint();
        }
        match events.press? {
            Press::Pick(row) => self.pick(row),
            Press::Set(key, setting) => self.circuit.choose(&key, setting),
            Press::Repair(change) => self.repair(g, change),
            Press::Ask(question) => return Some(question),
        }
        None
    }

    /// Says what is wrong with a row, or how much all pins take. Returns where it begins.
    #[allow(clippy::too_many_arguments)]
    fn circuit_foot(
        &self,
        ui: &mut Ui,
        area: Rect,
        subject: Option<(&Row, bool)>,
        selected: bool,
        locked: bool,
        ask: bool,
        events: &mut Events,
    ) -> f32 {
        const BUTTON: f32 = 22.;
        let lines = match subject {
            Some((row, input)) => self.circuit.details(&self.info, row, input, selected),
            None => vec![(self.circuit.summary(&self.info), MUTED)],
        };
        let row = subject.map(|(row, _)| row);
        let change = row.and_then(Row::change).map(|(change, tip)| (change, action(&self.info, change), tip));
        let asks = ask && row.is_some_and(|row| !row.findings.is_empty());
        let wide = |ui: &Ui, text: &str| width(ui, text) + 16.;
        let buttons = change.as_ref().map_or(0., |(_, name, _)| wide(ui, name) + 6.)
            + if asks { wide(ui, "Ask") + 6. } else { 0. };
        // In a narrow panel the buttons have a line of their own.
        let inside = area.width() - 2. * GAP;
        let below = buttons > 0. && inside - buttons < 190.;
        let room = if below { inside } else { inside - buttons };
        let font = FontId::monospace(SIZE);
        let height: f32 = lines
            .iter()
            .map(|(line, _)| ui.painter().layout(line.clone(), font.clone(), INK, room - 8.).size().y + 2.)
            .sum();
        let extra = if below { BUTTON + 4. } else { 0. };
        let least = if buttons > 0. && !below { BUTTON } else { 0. };
        // The rows keep at least half of the panel.
        let height = height.max(least).min((area.height() / 2. - extra - 10.).max(16.));
        let foot = area.with_min_y(area.bottom() - height - extra - 10.);
        ui.painter().rect_filled(foot, 0., PANEL);
        ui.painter().hline(foot.x_range(), foot.top() + 0.5, SEP);
        let space = Rect::from_min_size(foot.min + vec2(GAP, 6.), vec2(room, height));
        let mut inner = pane(ui, space, "circuit-foot");
        inner.spacing_mut().item_spacing.y = 2.;
        ScrollArea::vertical().id_salt("circuit-foot").auto_shrink([false, false]).show(&mut inner, |ui| {
            // One short line sits in the middle beside its buttons.
            if least > 0. && lines.len() == 1 {
                ui.add_space(((height - 16.) / 2.).clamp(0., 4.));
            }
            for (line, color) in &lines {
                ui.add(Label::new(RichText::new(line).font(font.clone()).color(*color)).wrap());
            }
        });
        let mut right = foot.right() - GAP;
        let y = if below { space.bottom() + 2. } else { foot.top() + 5. };
        let mut push = |ui: &mut Ui, text: &str, enabled: bool, tip: &str| {
            let size = vec2(wide(ui, text), BUTTON);
            let place = Rect::from_min_size(pos2(right - size.x, y), size);
            right -= size.x + 6.;
            let label = Button::new(RichText::new(text).font(font.clone()));
            ui.scope(|ui| {
                ui.spacing_mut().button_padding = vec2(4., 0.);
                ui.spacing_mut().interact_size.y = BUTTON;
                ui.add_enabled_ui(enabled, |ui| ui.put(place, label).on_hover_text(tip).clicked()).inner
            })
            .inner
        };
        if asks
            && let Some(row) = row
            && push(ui, "Ask", true, "Put this into the chat, without sending it")
        {
            let texts: Vec<_> = row.findings.iter().map(|finding| finding.text.as_str()).collect();
            events.press = Some(Press::Ask(format!("{} What should I change?", texts.join(" "))));
        }
        // A repair belongs to the circuit it was found for.
        let ready = !locked && self.circuit.check.fresh();
        if let Some((change, name, tip)) = change
            && push(ui, &name, ready, tip)
        {
            events.press = Some(Press::Repair(change.clone()));
        }
        foot.top()
    }

    #[allow(clippy::too_many_arguments)]
    fn circuit_row(
        &self,
        ui: &mut Ui,
        rect: Rect,
        row: &Row,
        side: &Side,
        on: bool,
        locked: bool,
        events: &mut Events,
    ) {
        let columns = &side.columns;
        let response = ui.interact(rect, ui.id().with((row.key, side.input, "row")), Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, on, title(&self.info, row.key))
        });
        if response.clicked() {
            let row = (row.key.to_owned(), row.part.map(str::to_owned));
            events.press = Some(Press::Pick((!on).then_some(row)));
        }
        if response.contains_pointer() {
            events.hovered = row.names.iter().map(|name| (*name).to_owned()).collect();
        }
        let p = ui.painter().clone();
        if on || response.contains_pointer() || response.has_focus() {
            p.rect_filled(rect, 0., rgb(if on { 0x292c31 } else { 0x202226 }));
        }
        if on {
            p.rect_filled(rect.with_max_x(rect.left() + 2.), 0., rgb(0xd6d8db));
        }
        if response.has_focus() {
            p.rect_stroke(rect.shrink(0.5), 0., Stroke::new(1_f32, rgb(0x8da8ba)), StrokeKind::Inside);
        }
        p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1_f32, rgb(0x222427)));

        let middle = rect.center().y;
        let cell = |column: Rangef, right: bool, content: &str, color: Color32| {
            let font = FontId::monospace(SIZE);
            let shown = fit_label(&p, content, &font, column.span());
            let (at, align) = if right {
                (pos2(column.max, middle), Align2::RIGHT_CENTER)
            } else {
                (pos2(column.min, middle), Align2::LEFT_CENTER)
            };
            p.text(at, align, shown, font, color);
        };
        let ink = |severity: Option<Severity>, usual: Color32| {
            severity.filter(|severity| *severity > Severity::Note).map_or(usual, color)
        };
        let field = |column: Rangef| {
            Rect::from_x_y_ranges(column, middle - switch::HEIGHT / 2.0..=middle + switch::HEIGHT / 2.)
        };

        if let Some(pin) = row.pin {
            cell(columns.pin, false, title(&self.info, pin), INK);
        }
        let usual = if row.sum { MUTED } else { INK };
        cell(columns.part, false, label(row), ink(row.severity(), usual));

        let board = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
        if let Some((pin, drive)) = row.pin.zip(row.drive) {
            let mut options = drives(board, pin).to_vec();
            // In a plot it can pulse as well.
            if self.circuit.over_time && options.contains(&Drive::High) {
                options.push(Drive::Pulse);
            }
            let place = columns.mode.or(columns.control).map(field);
            let name = title(&self.info, pin);
            let chosen = if let Some(place) = place
                && matches!(drive, Drive::Low | Drive::High)
                && place.width() > switch::ARROW + 1.
            {
                let (pair, menu) = place.split_left_right_at_x(place.right() - switch::ARROW);
                let high = drive == Drive::High;
                let flipped = switch::pair(ui, pair, name, ["LOW", "HIGH"], high, true, !locked);
                let flipped = flipped.map(|high| if high { Drive::High } else { Drive::Low });
                flipped.or(switch::mode(ui, menu, name, drive, &options, true, !locked))
            } else {
                let framed = columns.mode.is_none();
                place.and_then(|place| switch::mode(ui, place, name, drive, &options, framed, !locked))
            };
            if let Some(drive) = chosen {
                events.press = Some(Press::Set(pin.to_owned(), Setting::Drive(drive)));
            }
        }
        if let Some(((part, setting), column)) = row.setting.zip(columns.control) {
            let place = field(column);
            let new = match setting {
                Setting::Closed(closed) => {
                    let states = control::states(self.kind(part));
                    switch::pair(ui, place, part, states, closed, false, !locked).map(Setting::Closed)
                }
                Setting::Level(level) => Level::of(&self.info["components"][part])
                    .and_then(|range| switch::slider(ui, place, part, range, level, !locked))
                    .map(Setting::Level),
                Setting::Drive(_) => None,
            };
            if let Some(new) = new {
                events.press = Some(Press::Set(part.to_owned(), new));
            }
        }

        // Nothing to measure, so the problem takes the place of the values.
        if let Some(finding) = row.trouble() {
            let first = [columns.volts, columns.now, columns.last].into_iter().flatten().next();
            if let Some((first, last)) = first.zip(columns.last.or(columns.now)) {
                let place = Rangef::new(first.min, last.max);
                cell(place, side.input, trouble(finding), color(finding.severity));
            }
            return;
        }
        let values = self.circuit.values.value();
        let load = |name: &str| values.and_then(|values| values.loads.iter().find(|load| load.subject == name));
        let at_pin = row.pin.and_then(load);
        let volts = at_pin.or(row.now).and_then(|load| load.volts);
        if let Some(column) = columns.volts {
            let beyond = at_pin.filter(|load| load.unit == "V").and_then(Load::severity);
            cell(column, true, &volts.map_or("–".into(), level), ink(beyond, MUTED));
        }
        if side.input {
            if let Some((column, pin)) = columns.last.zip(row.pin) {
                let reads = volts.map(|volts| match (row.setting, plot::reading(&self.info, pin, volts)) {
                    // What only switches is read as a digital input.
                    (Some((_, Setting::Closed(_))), _) | (_, None) => match reads_high(board, volts) {
                        Some(true) => "HIGH".into(),
                        Some(false) => "LOW".into(),
                        None => "unclear".into(),
                    },
                    (_, Some((code, _))) => code,
                });
                let color = if reads.is_some() { INK } else { ink(row.severity(), MUTED) };
                cell(column, true, reads.as_deref().unwrap_or("floats"), color);
            }
            return;
        }
        let Some(most) = row.most else { return };
        let severity = row.now.and_then(Load::severity);
        if let Some(column) = columns.now {
            cell(column, true, &row.now.map_or("–".into(), amount), ink(severity, INK));
        }
        if let Some(column) = columns.most {
            cell(column, true, &amount(most), ink(most.severity(), MUTED));
        }
        if let Some((share, column)) = most.share().zip(columns.bar) {
            let bar = Rect::from_x_y_ranges(column, middle - 2.5..=middle + 2.5);
            p.rect_filled(bar, 1., rgb(0x303236));
            // The pale part is what it can get to.
            let fill = |load: &Load, share: f64, faint: bool| {
                if load.value.abs() > 1e-7 {
                    let color = load.severity().map_or(rgb(0x8fb8a4), color);
                    let filled = (bar.width() * share.min(1.) as f32).max(2.);
                    let color = if faint { color.gamma_multiply(0.35) } else { color };
                    p.rect_filled(bar.with_max_x(bar.left() + filled), 1., color);
                }
            };
            fill(most, share, true);
            if let Some((now, share)) = row.now.and_then(|now| Some((now, now.share()?))) {
                fill(now, share, false);
            }
        }
        if let Some(column) = columns.last
            && let Some(percent) = row.now.and_then(percent)
        {
            cell(column, true, &percent, ink(severity, INK));
        }
    }
}

/// A sentence instead of the table.
fn notice(ui: &mut Ui, words: &str, color: Color32) {
    let area = ui.max_rect().shrink2(vec2(GAP, 8.));
    pane(ui, area, "circuit-notice").colored_label(color, words);
}

fn header(ui: &Ui, side: &Side, height: Rangef) {
    let Columns { pin, mode, part, control, volts, now, most, bar, last } = side.columns;
    let volts = (volts, true, "Voltage", "At the pin, or across a part");
    let names = [(Some(pin), false, "Pin", "Problems first, then by number"), (Some(part), false, "Part", "")];
    let others = if side.input {
        let reads = "What the pin makes of the voltage. Between HIGH and LOW it is unclear.";
        let mode =
            mode.filter(|mode| mode.span() > switch::ARROW + 1.).map(|mode| Rangef::new(mode.min + 4., mode.max));
        vec![
            (mode, false, "Mode", "The sketch sets this with pinMode"),
            (control, false, "State", "Changes the calculation only, not the project"),
            volts,
            (last, true, "Reads", reads),
        ]
    } else {
        vec![
            (control, false, "Output", "Changes the calculation only, not the project"),
            volts,
            (now, true, "Now", "In the states shown"),
            (most, true, "Highest", "In the worst of all states"),
            (
                bar,
                false,
                "Load",
                "How much of the limit it takes now. The pale part is the highest of all states.",
            ),
        ]
    };
    for (column, right, name, tip) in names.into_iter().chain(others) {
        let Some(column) = column else { continue };
        let cell = Rect::from_x_y_ranges(column, height);
        if !tip.is_empty() {
            ui.interact(cell, ui.id().with(("column", side.input, name)), Sense::hover()).on_hover_text(tip);
        }
        let (at, align) = if right {
            (cell.right_center(), Align2::RIGHT_CENTER)
        } else {
            (cell.left_center(), Align2::LEFT_CENTER)
        };
        text(ui.painter(), at, align, name, 11., MUTED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many values there is room for. No column is outside the area or in another one.
    fn count(columns: &Columns, area: Rangef) -> usize {
        let Columns { pin, mode, part, control, volts, now, most, bar, last } = *columns;
        let optional = [mode, control, volts, now, most, bar, last];
        let mut all: Vec<Rangef> = [pin, part].into_iter().chain(optional.into_iter().flatten()).collect();
        all.sort_by(|a, b| a.min.total_cmp(&b.min));
        assert!(all.windows(2).all(|pair| pair[0].max < pair[1].min), "{all:?}");
        assert!(all[0].min >= area.min && all[all.len() - 1].max <= area.max, "{all:?} in {area:?}");
        [volts, now, most, bar, last].iter().flatten().count()
    }

    #[test]
    fn narrow_tables_keep_the_switches_and_what_matters_most() {
        let area = |width: f32| Rangef::new(100., 100. + width);
        let outputs = |width| count(&Columns::outputs(area(width), 24., 60., true), area(width));
        assert_eq!([255., 325., 430., 560., 780.].map(outputs), [0, 1, 3, 5, 5]);
        let inputs = |width| count(&Columns::inputs(area(width), 24., 60., 128., true), area(width));
        assert_eq!([285., 360., 420., 490.].map(inputs), [0, 1, 1, 2]);
        // The name of the part gives way first, and then the switch.
        let switches = |width: f32| {
            let outputs = Columns::outputs(area(width), 24., 60., true).control.is_some();
            (outputs, Columns::inputs(area(width), 24., 60., 128., true).control.is_some())
        };
        assert_eq!([200., 220., 240.].map(switches), [(false, false), (true, false), (true, true)]);
        assert_eq!([outputs(160.), outputs(220.), inputs(160.), inputs(240.)], [0; 4]);
        let wide = Columns::inputs_width(24., 60., 128.);
        let columns = Columns::inputs(area(wide), 24., 60., 128., true);
        assert_eq!(count(&columns, area(wide)), 2);
        assert!(columns.mode.unwrap().span() > switch::ARROW + 1.);
    }
}
