//! Every pin and part with its load now and at most, and what to do about each problem.
use super::*;
use embedded_lab::desktop::analog::{Finding, Load, quantity};

const ROW: f32 = 25.;
const SIZE: f32 = 12.;

struct Row<'a> {
    subject: &'a str,
    now: Option<&'a Load>,
    most: Option<&'a Load>,
    findings: Vec<&'a Finding>,
}

impl Row<'_> {
    fn severity(&self) -> Option<Severity> {
        let found = self.findings.iter().map(|finding| finding.severity);
        found.chain(self.most.and_then(Load::severity)).max()
    }

    fn change(&self) -> Option<(&Change, &str)> {
        self.findings.iter().find_map(|finding| Some((finding.change.as_ref()?, finding.fix.as_str())))
    }
}

/// Problems first, then what is closest to its limit.
fn rows<'a>(values: Option<&'a Values>, check: &'a Check) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = check
        .loads
        .iter()
        .map(|most| {
            let now = values.and_then(|values| values.loads.iter().find(|load| load.subject == most.subject));
            Row { subject: &most.subject, now, most: Some(most), findings: vec![] }
        })
        .collect();
    for finding in &check.findings {
        match rows.iter_mut().find(|row| row.subject == finding.subject) {
            Some(row) => row.findings.push(finding),
            None => rows.push(Row { subject: &finding.subject, now: None, most: None, findings: vec![finding] }),
        }
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row.severity()));
    rows
}

/// Words for the button of a repair.
fn action(change: &Change) -> String {
    match change {
        Change::Ohms { ohms, .. } => format!("Use {}", quantity(f64::from(*ohms), "Ω")),
        Change::Wire { to, .. } => format!("Connect to {}", title(to)),
        Change::Drive { drive: Drive::PullDown, .. } => "Use pull-down".into(),
        Change::Drive { .. } => "Use pull-up".into(),
    }
}

/// The problem of a row that has no load to show.
fn trouble(finding: &Finding) -> &'static str {
    match finding.problem {
        Problem::Unwired if finding.subject.contains('.') => "Not connected",
        Problem::Unwired => "Not wired",
        Problem::Short => "Short circuit",
        Problem::Unsolved => "No values",
        Problem::Floating => "Floats",
        _ => "",
    }
}

fn quantity_kind(unit: &str) -> &'static str {
    match unit {
        "A" => "Current",
        "W" => "Power",
        _ => "Voltage",
    }
}

fn amount(load: &Load) -> String {
    // Leakage of an ideal diode is no news.
    let value = if load.value.abs() < 1e-7 { 0. } else { load.value.abs() };
    if load.unit == "V" { quantity(load.value, "V") } else { quantity(value, load.unit) }
}

fn width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), FontId::monospace(SIZE), INK).size().x
}

/// The columns and buttons take no more than this.
const WIDEST: f32 = 1040.;

/// Where each column is. Narrow panels leave out the less important ones.
struct Columns {
    part: Rangef,
    what: Option<Rangef>,
    volts: Option<Rangef>,
    now: Option<Rangef>,
    most: Option<Rangef>,
    limit: Option<Rangef>,
    load: Option<Rangef>,
    when: Option<Rangef>,
    ask: bool,
}

impl Columns {
    /// `part` and `fix` are the widths of the longest name and the longest button.
    fn new(area: Rangef, part: f32, fix: f32) -> Self {
        let part = part.clamp(36., 110.) + 12.;
        let mut left = area.span() - part - fix;
        // In the order of importance.
        let widths = [64., 94., 86., 68., 104., 44., 74., 68.];
        let [most, load, limit, now, when, ask, what, volts] = widths.map(|width| {
            let fits = left >= width;
            left -= if fits { width } else { 0. };
            fits.then_some(width)
        });
        let mut x = area.min;
        let mut place = |width: f32| {
            let column = Rangef::new(x, x + width);
            x += width;
            column
        };
        Self {
            part: place(part),
            what: what.map(&mut place),
            volts: volts.map(&mut place),
            now: now.map(&mut place),
            most: most.map(&mut place),
            limit: limit.map(&mut place),
            load: load.map(&mut place),
            when: when.map(|width| place(width + left.max(0.))),
            ask: ask.is_some(),
        }
    }
}

/// What the person clicked in the table.
enum Press {
    Pick(String),
    Repair(Change),
    Ask(String),
}

impl Circuit {
    /// How the values came about, in words, in fewer words, and explained.
    pub(super) fn note(&self) -> (String, &'static str, &'static str) {
        const TIP: &str = "Calculated from the wiring with ideal parts. Real ones differ, so this does not prove that a circuit is safe.";
        let Some(check) = self.check.value().filter(|_| self.check.fresh() && self.values.fresh()) else {
            let failed = self.check.fresh() && self.check.value().is_none();
            return if failed { (String::new(), "", TIP) } else { ("Calculating…".into(), "Solving…", TIP) };
        };
        if check.complete {
            ("Ideal parts, every state tried".into(), "Ideal parts", TIP)
        } else {
            let tip = "Calculated from the wiring with ideal parts. There are too many states to try them all, so a problem can be missed.";
            (format!("Ideal parts, {} states tried", check.states), "Not every state", tip)
        }
    }

    /// More about the selected row: what is wrong, what to do, the voltages around it and its limits.
    fn details(&self, row: &Row) -> Vec<(String, Color32)> {
        let mut lines = vec![];
        for finding in &row.findings {
            lines.push((format!("{} {}", finding.text, finding.fix), color(finding.severity)));
        }
        let mut facts = vec![];
        if let Some(values) = self.values.value()
            && let Some(id) = part_of(row.subject)
        {
            let prefix = format!("{id}.");
            for net in &values.nets {
                let Some(volts) = net.volts else { continue };
                let against =
                    net.zero.as_ref().map(|zero| format!(" against {}", title(zero))).unwrap_or_default();
                for terminal in net.pins.iter().filter_map(|pin| pin.strip_prefix(&prefix)) {
                    facts.push(format!("{terminal} at {}{against}", quantity(volts, "V")));
                }
            }
            facts.sort();
        }
        if let Some(most) = row.most {
            let limits = [("Recommended", most.recommended), ("Maximum", most.maximum)];
            for (name, limit) in limits {
                facts.extend(limit.map(|limit| format!("{name} {}", quantity(limit, most.unit))));
            }
            if !most.source.is_empty() {
                facts.push(most.source.to_owned());
            }
        }
        if !facts.is_empty() {
            lines.push((facts.join(" · "), MUTED));
        }
        lines
    }
}

impl Canvas {
    pub(super) fn circuit_table(&mut self, ui: &mut Ui, g: &mut Value, locked: bool, ask: bool) -> Option<String> {
        let check = match &self.circuit.check.result {
            Some(Ok(check)) => check,
            Some(Err(error)) => {
                ui.colored_label(AMBER, format!("No values. {error}"));
                return None;
            }
            None => {
                ui.colored_label(MUTED, "Calculating…");
                return None;
            }
        };
        let rows = rows(self.circuit.values.value(), check);
        if rows.is_empty() {
            ui.colored_label(MUTED, "Connect parts to the board to see their voltages and currents.");
            return None;
        }
        // A repair belongs to the circuit it was found for.
        let ready = !locked && self.circuit.check.fresh();
        let button = |text: &str| width(ui, text) + 16.;
        let fix = rows
            .iter()
            .filter(|row| row.most.is_some())
            .filter_map(|row| row.change().map(|(change, _)| button(&action(change)) + 6.))
            .fold(0., f32::max);
        let longest = rows.iter().map(|row| width(ui, title(row.subject))).fold(0., f32::max);
        let area = ui.max_rect();
        // The scroll bar is beside the rows, so that no button lies under it. In a wide window the
        // buttons stay near their text.
        let end = (area.right() - 14.).min(area.left() + WIDEST);
        let columns = Columns::new(Rangef::new(area.left(), end), longest, fix);
        header(ui, &columns);
        let mut event = None;
        let mut hovered = None;
        let picked = self.circuit.picked.clone();
        let reveal = std::mem::take(&mut self.circuit.reveal);
        ScrollArea::vertical().id_salt("circuit-rows").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for row in &rows {
                let on = match &picked {
                    Some(picked) => picked == row.subject,
                    None => part_of(row.subject).is_some_and(|id| self.selected.contains(id)),
                };
                let size = vec2(ui.available_width(), ROW);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::SelectableLabel, true, on, title(row.subject))
                });
                if on && reveal {
                    ui.scroll_to_rect(rect, None);
                }
                let change = row.change().map(|(change, tip)| (change, action(change), tip));
                let asks = ask && columns.ask && !row.findings.is_empty();
                if ui.is_rect_visible(rect) {
                    let used = change.as_ref().map_or(0., |(_, name, _)| button_width(ui, name) + 4.);
                    let room = end - used - if asks { button_width(ui, "Ask") + 4. } else { 0. };
                    self.circuit_row(ui, rect, row, &columns, room, on, &response);
                }
                if response.contains_pointer() {
                    hovered = Some(row.subject.to_owned());
                }
                if response.clicked() {
                    event = Some(Press::Pick(row.subject.to_owned()));
                }
                let mut right = end;
                let mut push = |ui: &mut Ui, text: &str, enabled: bool, tip: &str| {
                    let size = vec2(button_width(ui, text), 20.);
                    let place = Rect::from_min_size(pos2(right - size.x, rect.center().y - 10.), size);
                    right -= size.x + 4.;
                    let label = Button::new(RichText::new(text).font(FontId::monospace(SIZE)));
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = vec2(4., 0.);
                        ui.spacing_mut().interact_size.y = 20.;
                        ui.add_enabled_ui(enabled, |ui| ui.put(place, label).on_hover_text(tip).clicked()).inner
                    })
                    .inner
                };
                let question = || {
                    let texts: Vec<_> = row.findings.iter().map(|finding| finding.text.as_str()).collect();
                    format!("{} What should I change?", texts.join(" "))
                };
                if asks && push(ui, "Ask", true, "Put this into the chat, without sending it") {
                    event = Some(Press::Ask(question()));
                }
                if let Some((change, name, tip)) = change
                    && push(ui, &name, ready, tip)
                {
                    event = Some(Press::Repair(change.clone()));
                }
                if on {
                    Frame::new()
                        .fill(rgb(0x1d1f22))
                        .inner_margin(Margin { left: 10, right: 14, top: 4, bottom: 6 })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for (line, color) in self.circuit.details(row) {
                                ui.add(Label::new(RichText::new(line).size(SIZE).color(color)).wrap());
                            }
                            if ask && !columns.ask && !row.findings.is_empty() && ui.small_button("Ask").clicked()
                            {
                                event = Some(Press::Ask(question()));
                            }
                        });
                }
            }
        });
        if self.circuit.hovered != hovered {
            self.circuit.hovered = hovered;
            ui.ctx().request_repaint();
        }
        match event {
            Some(Press::Pick(subject)) => self.pick(&subject),
            Some(Press::Repair(change)) => self.repair(g, change),
            Some(Press::Ask(question)) => return Some(question),
            None => (),
        }
        None
    }

    /// `room` is where the buttons of the row begin.
    #[allow(clippy::too_many_arguments)]
    fn circuit_row(
        &self,
        ui: &Ui,
        rect: Rect,
        row: &Row,
        columns: &Columns,
        room: f32,
        on: bool,
        response: &Response,
    ) {
        let p = ui.painter();
        if on || response.contains_pointer() || response.has_focus() {
            p.rect_filled(rect, 0., rgb(if on { 0x292c31 } else { 0x202226 }));
        }
        if response.has_focus() {
            p.rect_stroke(rect.shrink(0.5), 0., Stroke::new(1_f32, rgb(0x8da8ba)), StrokeKind::Inside);
        }
        p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1_f32, rgb(0x222427)));
        let middle = rect.center().y;
        let cell = |column: Rangef, right: bool, content: &str, color: Color32| {
            let font = FontId::monospace(SIZE);
            let shown = fit_label(p, content, &font, column.span() - 10.);
            let (at, align) = if right {
                (pos2(column.max - 10., middle), Align2::RIGHT_CENTER)
            } else {
                (pos2(column.min + 2., middle), Align2::LEFT_CENTER)
            };
            p.text(at, align, shown, font, color);
        };
        let ink = |severity: Option<Severity>| severity.map_or(INK, color);
        cell(columns.part, false, title(row.subject), INK);
        let Some(most) = row.most else {
            // Nothing to measure, so the problem takes the whole row.
            if let Some(finding) = row.findings.first() {
                cell(Rangef::new(columns.part.max, room), false, trouble(finding), color(finding.severity));
            }
            return;
        };
        if let Some(column) = columns.what {
            cell(column, false, quantity_kind(most.unit), MUTED);
        }
        if let Some(column) = columns.volts {
            let volts = row.now.and_then(|now| now.volts);
            cell(column, true, &volts.map_or("–".into(), |volts| quantity(volts, "V")), INK);
        }
        if let Some(column) = columns.now {
            let color = ink(row.now.and_then(Load::severity));
            cell(column, true, &row.now.map_or("–".into(), amount), color);
        }
        if let Some(column) = columns.most {
            cell(column, true, &amount(most), ink(most.severity()));
        }
        if let Some(limit) = most.limit() {
            if let Some(column) = columns.limit {
                let recommended = most.recommended == Some(limit);
                let limit = quantity(limit, most.unit);
                let shown = if recommended { format!("{limit} rec") } else { limit };
                cell(column, true, &shown, if recommended { MUTED } else { INK });
            }
            if let Some(column) = columns.load {
                let share = most.share().unwrap_or_default();
                let bar = Rect::from_min_size(pos2(column.min + 2., middle - 2.5), vec2(38., 5.));
                p.rect_filled(bar, 1., rgb(0x303236));
                if most.value.abs() > 1e-7 {
                    let filled = bar.width() * (share.min(1.) as f32).max(0.04);
                    let color = most.severity().map_or(rgb(0x8fb8a4), color);
                    p.rect_filled(bar.with_max_x(bar.left() + filled), 1., color);
                }
                // At a limit of 0 V any amount is too much.
                if share.is_finite() {
                    let percent = (share * 100.).round();
                    let shown = if percent > 999. { "> 999 %".into() } else { format!("{percent:.0} %") };
                    cell(Rangef::new(bar.right() + 2., column.max), true, &shown, ink(most.severity()));
                }
            }
        } else if let Some(column) = columns.load
            && let Some(volts) = row.now.and_then(|now| now.volts)
            && let Some((reads, _)) = plot::reading(&self.info, row.subject, volts)
        {
            let from = columns.limit.map_or(column.min, |limit| limit.min + 12.);
            cell(Rangef::new(from, column.max), false, &reads, MUTED);
        }
        if let Some(column) = columns.when {
            let floats = row.findings.iter().any(|finding| finding.problem == Problem::Floating);
            let (shown, color) = if floats { ("floats", AMBER) } else { (most.when.as_str(), MUTED) };
            cell(column, false, shown, color);
        }
    }
}

fn button_width(ui: &Ui, text: &str) -> f32 {
    width(ui, text) + 12.
}

fn header(ui: &mut Ui, columns: &Columns) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, SEP);
    for (column, right, name, tip) in [
        (Some(columns.part), false, "Part", "Closest to its limit first"),
        (columns.what, false, "What", "What has a limit, or matters most"),
        (columns.volts, true, "Voltage", "Across a part, or at a pin, in the states above"),
        (columns.now, true, "Now", "In the states above"),
        (columns.most, true, "Highest", "In the worst of all states"),
        (columns.limit, true, "Limit", "rec: what is recommended. Otherwise the maximum."),
        (columns.load, false, "Load", "The highest value as a part of its limit"),
        (columns.when, false, "Highest when", "The states with the highest value"),
    ] {
        let Some(column) = column else { continue };
        let cell = Rect::from_x_y_ranges(column, rect.y_range());
        ui.interact(cell, ui.id().with(("column", name)), Sense::hover()).on_hover_text(tip);
        let (at, align) = if right {
            (cell.right_center() - vec2(10., 0.), Align2::RIGHT_CENTER)
        } else {
            (cell.left_center() + vec2(2., 0.), Align2::LEFT_CENTER)
        };
        text(ui.painter(), at, align, name, 11., MUTED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_tables_keep_the_problem_and_its_repair() {
        let shown = |width: f32| {
            let columns = Columns::new(Rangef::new(0., width), 40., 82.);
            let Columns { part, what, volts, now, most, limit, load, when, ask: _ } = columns;
            let optional = [what, volts, now, most, limit, load, when];
            let count = optional.iter().flatten().count();
            let last = optional.iter().flatten().fold(part.max, |last, column| last.max(column.max));
            // Buttons have their room at the right, and columns never overlap.
            assert!(last <= width - 82. - if columns.ask { 44. } else { 0. } + 0.1, "{width}: {last}");
            (count, columns.ask)
        };
        assert_eq!(shown(140.), (0, false), "the part and its repair");
        assert_eq!(shown(200.), (1, false), "and its highest value");
        assert_eq!(shown(330.), (2, false));
        assert_eq!(shown(596.), (5, true), "the default window");
        assert_eq!(shown(900.), (7, true));
    }
}
