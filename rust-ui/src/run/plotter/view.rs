//! What the person sees and does: the curves with their names at the right end, looking back,
//! zooming and measuring.
use super::*;
use std::ops::Range;

const SPANS: [f64; 5] = [2., 5., 10., 30., 60.];
/// Shortest and longest time across the plot in seconds.
const LIMITS: [f64; 2] = [0.001, 3600.];
/// Space around the curves for the scale, the names and the time.
const LEFT: f32 = 46.;
const RIGHT: f32 = 134.;
const BOTTOM: f32 = 22.;
const TOP: f32 = 10.;
const FAINT: Color32 = rgb(0x7d8087);
const GRID: Color32 = rgb(0x212327);
const MARK: Color32 = rgb(0xabc7e6);
const PILL: Color32 = rgb(0x343639);
const BUTTON: Color32 = rgb(0x292a2d);
/// Text of controls and names.
const TEXT: f32 = 12.5;
const EXAMPLE: &str = "Serial.print(\"temp:\");\nSerial.println(temperature);";

type Scale = [f64; 2];

enum Drag {
    Pan { from: f32, end: f64, moved: bool },
    Measure(f64),
    Scale { from: f32, scale: Scale },
}

/// The scale on screen moves softly to the one it should be.
struct Shown {
    curves: Vec<usize>,
    scale: Scale,
}

pub(super) struct View {
    /// Seconds across the plot.
    span: f64,
    /// Time at the right edge, or None to follow the stream.
    end: Option<f64>,
    lanes: bool,
    /// The scale that the person chose.
    lock: Option<Scale>,
    /// The scale of every group of curves. It grows at once but never shrinks by itself, so that a
    /// height keeps its meaning.
    scales: Vec<Option<Scale>>,
    shown: Vec<Shown>,
    /// Where the curves were in the last frame.
    plot: Rect,
    drag: Option<Drag>,
    /// A measured time.
    selection: Option<[f64; 2]>,
    /// The curve whose name is under the pointer.
    hot: Option<usize>,
    /// Names from top to bottom, so that they do not flicker when curves cross.
    order: Vec<usize>,
    /// Take the keys as soon as the plot shows.
    focus: bool,
    /// The keys came by Tab instead of a click.
    ring: bool,
    /// The keys go to the plot.
    keys: bool,
    /// Samples in the clipboard and when to stop saying so.
    copied: Option<(usize, f64)>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            span: 10.,
            end: None,
            lanes: false,
            lock: None,
            scales: vec![],
            shown: vec![],
            plot: Rect::NOTHING,
            drag: None,
            selection: None,
            hot: None,
            order: vec![],
            focus: false,
            ring: false,
            keys: false,
            copied: None,
        }
    }
}

impl View {
    pub(super) fn restart(&self) -> Self {
        Self { span: self.span, lanes: self.lanes, focus: self.focus, ..Self::default() }
    }

    fn refit(&mut self) {
        self.lock = None;
        self.scales.clear();
    }
}

/// A round distance for at most `count` steps over `range`.
fn step(range: f64, count: f32) -> f64 {
    let raw = range / f64::from(count.max(1.));
    let base = 10f64.powf(raw.log10().floor());
    [1., 2., 5.].into_iter().map(|m| m * base).find(|step| *step >= raw * 0.999).unwrap_or(10. * base)
}

fn digits(step: f64) -> usize {
    (-(step.log10() + 1e-9).floor()).clamp(0., 12.) as usize
}

fn clock(at: f64, decimals: usize) -> String {
    // Round first, so that 59.99 does not become 0:60.
    let unit = 10f64.powi(decimals as i32);
    let at = (at.max(0.) * unit).round() / unit;
    let minutes = (at / 60.).floor();
    let width = if decimals == 0 { 2 } else { 3 + decimals };
    format!("{minutes}:{:0width$.decimals$}", at - minutes * 60.)
}

fn duration(seconds: f64) -> String {
    match seconds {
        s if s < 0.001 => format!("{:.0} µs", s * 1e6),
        s if s < 0.1 => format!("{:.2} ms", s * 1e3),
        s if s < 1. => format!("{:.0} ms", s * 1e3),
        s => format!("{s:.2} s"),
    }
}

fn frequency(hz: f64) -> String {
    if hz < 1000. { format!("{hz:.2} Hz") } else { format!("{:.2} kHz", hz / 1000.) }
}

fn figure(value: f64, decimals: usize) -> String {
    if value.abs() >= 1e9 || (value != 0. && value.abs() < 1e-6) {
        format!("{value:.3e}")
    } else {
        format!("{value:.decimals$}")
    }
}

/// `text`, or as much as fits into this many letters.
fn shorten(text: &str, letters: usize) -> String {
    if text.chars().count() <= letters {
        return text.into();
    }
    text.chars().take(letters.saturating_sub(1)).chain(['…']).collect()
}

/// A button that stays quiet until the pointer is over it.
fn quiet(ui: &mut Ui, name: &str, width: f32, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 26.), Sense::click());
    if on || response.hovered() || response.has_focus() {
        let border = if response.has_focus() { Stroke::new(1.5_f32, MARK) } else { BUTTON_BORDER };
        ui.painter().rect(rect, 2., BUTTON, border, StrokeKind::Inside);
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, on, name));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A row of a menu.
fn row(ui: &mut Ui, label: &str, key: &str) -> bool {
    let response = quiet(ui, label, ui.available_width(), false);
    let rect = response.rect.shrink2(vec2(9., 0.));
    text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, label, TEXT, INK);
    text(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, key, TEXT, FAINT);
    response.clicked()
}

fn menu(button: &Response, width: f32, content: impl FnOnce(&mut Ui)) {
    let frame = Frame::NONE.fill(HEADER).stroke(BUTTON_BORDER).corner_radius(3).inner_margin(5).shadow(Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(0x99),
    });
    Popup::menu(button)
        .align(RectAlign::BOTTOM_END)
        .frame(frame)
        .width(width)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(width - 10.);
            ui.spacing_mut().item_spacing.y = 0.;
            content(ui);
        });
}

/// A connected part of a curve: times and values.
type Path = Vec<(f64, f64)>;

/// The samples of one curve in one column of the screen.
#[derive(Clone, Copy)]
struct Column {
    count: usize,
    at: f64,
    first: f64,
    low: f64,
    high: f64,
    last: f64,
}

/// Splits samples into the connected parts of each curve. Samples in the same column of `width`
/// seconds keep their first, lowest, highest and last value, so that short peaks stay visible.
fn paths<'a>(samples: impl Iterator<Item = &'a Sample>, curves: &[usize], width: f64) -> Vec<Vec<Path>> {
    fn flush(path: &mut Path, column: &mut Option<Column>, middle: f64) {
        match column.take() {
            None => {}
            Some(Column { count: 1, at, first, .. }) => path.push((at, first)),
            Some(Column { first, low, high, last, .. }) => {
                for value in [first, low, high, last] {
                    if path.last() != Some(&(middle, value)) {
                        path.push((middle, value));
                    }
                }
            }
        }
    }
    let mut out = vec![vec![Path::new()]; curves.len()];
    let mut columns = vec![None::<Column>; curves.len()];
    // Columns belong to the time and not to the screen. Otherwise curves shimmer as they move.
    let (mut middle, mut end) = (0., f64::NEG_INFINITY);
    for sample in samples {
        if sample.at >= end {
            for (parts, column) in out.iter_mut().zip(&mut columns) {
                flush(parts.last_mut().expect("a path"), column, middle);
            }
            let start = (sample.at / width).floor() * width;
            (middle, end) = (start + width / 2., start + width);
        }
        for ((&curve, parts), column) in curves.iter().zip(&mut out).zip(&mut columns) {
            let value = sample.values[curve];
            if value.is_nan() {
                continue;
            }
            if value == BREAK {
                flush(parts.last_mut().expect("a path"), column, middle);
                parts.push(Path::new());
                continue;
            }
            match column {
                Some(column) => {
                    column.count += 1;
                    column.low = column.low.min(value);
                    column.high = column.high.max(value);
                    column.last = value;
                }
                None => {
                    let (at, first, low, high, last) = (sample.at, value, value, value, value);
                    *column = Some(Column { count: 1, at, first, low, high, last });
                }
            }
        }
    }
    for (parts, column) in out.iter_mut().zip(&mut columns) {
        flush(parts.last_mut().expect("a path"), column, middle);
        parts.retain(|path| !path.is_empty());
    }
    out
}

fn extent(values: impl Iterator<Item = f64>) -> Option<Scale> {
    let [low, high] = values
        .filter(|value| value.is_finite())
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], value| [low.min(value), high.max(value)]);
    (low <= high).then_some([low, high])
}

impl Plotter {
    pub(in crate::run) fn focus(&mut self) {
        self.view.focus = true;
    }

    /// Whether Escape removes the measurement instead of stopping the run.
    pub(in crate::run) fn takes_escape(&self) -> bool {
        self.view.keys && self.view.selection.is_some()
    }

    /// The first sample at or after this time.
    fn at(&self, time: f64) -> usize {
        self.samples.partition_point(|sample| sample.at < time)
    }

    fn near(&self, time: f64) -> Option<usize> {
        let after = self.at(time);
        let distance = |i: &usize| self.samples.get(*i).map_or(f64::INFINITY, |s| (s.at - time).abs());
        let best = [after.saturating_sub(1), after].into_iter().min_by(|a, b| distance(a).total_cmp(&distance(b)));
        best.filter(|i| *i < self.samples.len())
    }

    /// The value of a curve at a sample, which may only mention other curves.
    fn value(&self, sample: usize, curve: usize) -> Option<f64> {
        let known = self.samples.range(..=sample).rev().map(|s| s.values[curve]).find(|v| !v.is_nan())?;
        (known != BREAK).then_some(known)
    }

    fn visible(&self) -> Vec<usize> {
        (0..self.curves.len()).filter(|i| !self.hidden.contains(&self.curves[*i].name)).collect()
    }

    fn scale(&mut self, group: usize, extent: Option<Scale>) -> Scale {
        if let Some(lock) = self.view.lock {
            return lock;
        }
        if self.view.scales.len() <= group {
            self.view.scales.resize(group + 1, None);
        }
        let scale = &mut self.view.scales[group];
        if let Some([low, high]) = extent {
            let room = if high > low { (high - low) * 0.09 } else { (high.abs() * 0.05).max(0.5) };
            let (low, high) = (low - room, high + room);
            *scale = Some(scale.map_or([low, high], |[a, b]| [a.min(low), b.max(high)]));
        }
        scale.unwrap_or([0., 1.])
    }

    fn toggle_pause(&mut self) {
        self.view.end = if self.view.end.is_none() { Some(self.now) } else { None };
        self.view.selection = None;
    }

    fn toggle_lanes(&mut self) {
        self.view.lanes ^= true;
        self.view.refit();
    }

    /// Move the right edge, but not beyond the data.
    fn look(&mut self, end: f64) {
        let first = self.samples.front().map_or(self.now, |s| s.at);
        self.view.end = Some(end.max(first + self.view.span).min(self.now));
    }

    /// Change the time across the plot. `anchor` stays in place, from 0 at the left to 1.
    fn zoom(&mut self, factor: f64, anchor: f64) {
        let old = self.view.span;
        self.view.span = (old * factor).clamp(LIMITS[0], LIMITS[1]);
        if let Some(end) = &mut self.view.end {
            *end = (*end + (self.view.span - old) * (1. - anchor)).min(self.now);
        }
        self.view.scales.clear();
    }

    /// Without numbers there is nothing to control.
    pub(in crate::run) fn is_empty(&self) -> bool {
        self.curves.is_empty()
    }

    /// Width of the controls in the tab bar.
    pub(in crate::run) const CONTROLS: f32 = 274.;

    /// `live` says whether more numbers can arrive.
    pub(in crate::run) fn controls(&mut self, ui: &mut Ui, live: bool) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let more = quiet(ui, "More", 30., false);
            text(ui.painter(), more.rect.center(), Align2::CENTER_CENTER, "⋯", TEXT, INK);
            menu(&more, 262., |ui| self.menu(ui));

            let lanes = quiet(ui, "Lanes", 57., self.view.lanes).on_hover_text("One scale for each value (L)");
            text(ui.painter(), lanes.rect.center(), Align2::CENTER_CENTER, "Lanes", TEXT, INK);
            if lanes.clicked() {
                self.toggle_lanes();
            }

            let span = quiet(ui, "Time across the plot", 74., false).on_hover_text("Time across the plot");
            let seconds = self.view.span;
            let label = match seconds {
                s if s < 1. => format!("{:.0} ms", s * 1e3),
                s if s < 10. && s.fract() > 0.05 => format!("{s:.1} s"),
                s => format!("{s:.0} s"),
            };
            let rect = span.rect.shrink2(vec2(9., 0.));
            text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, &label, TEXT, INK);
            let tip = rect.right_center() + vec2(-4., 2.);
            let arrow = vec![tip + vec2(-4., -4.), tip, tip + vec2(4., -4.)];
            ui.painter().add(Shape::line(arrow, Stroke::new(1.6_f32, INK)));
            menu(&span, 84., |ui| {
                for seconds in SPANS {
                    if row(ui, &format!("{seconds} s"), "") {
                        self.view.span = seconds;
                        self.view.refit();
                        ui.close();
                    }
                }
            });

            let paused = self.view.end.is_some();
            let (name, tip) =
                if paused { ("Paused", "Back to live (Space)") } else { ("Live", "Pause the plot (Space)") };
            let button = quiet(ui, name, 86., false).on_hover_text(tip);
            let left = button.rect.left_center() + vec2(9., 0.);
            if paused {
                for x in [1., 6.] {
                    ui.painter().vline(left.x + x, Rangef::point(left.y).expand(4.5), Stroke::new(2.5_f32, AMBER));
                }
            } else {
                ui.painter().circle_filled(left + vec2(3.5, 0.), 3.5, if live { TEAL } else { FAINT });
            }
            text(ui.painter(), left + vec2(14., 0.), Align2::LEFT_CENTER, name, TEXT, INK);
            if button.clicked() {
                self.toggle_pause();
            }
        });
    }

    fn menu(&mut self, ui: &mut Ui) {
        let time = ui.input(|i| i.time);
        self.view.copied = self.view.copied.filter(|(_, until)| *until > time);
        let label = match self.view.copied {
            Some((count, until)) => {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(until - time));
                format!("Copied {count} samples")
            }
            None => "Copy as CSV".into(),
        };
        if row(ui, &label, "") {
            ui.ctx().copy_text(self.csv());
            self.view.copied = Some((self.samples.len(), time + 1.8));
        }
        if row(ui, "Fit scale", "F") {
            self.view.refit();
            ui.close();
        }
        if row(ui, "Clear", "") {
            self.clear();
            ui.close();
        }
        let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), 11.), Sense::hover());
        ui.painter().hline(space.x_range(), space.top() + 5., SEP);
        for (action, keys) in [
            ("Pause", "Space"),
            ("Look back", "drag"),
            ("Zoom", "scroll"),
            ("Measure", "Shift + drag"),
            ("Set the scale", "drag its numbers"),
            ("Back to live", "double-click"),
        ] {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.), Sense::hover());
            let rect = rect.shrink2(vec2(9., 0.));
            text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, action, 11.5, MUTED);
            text(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, keys, 11.5, INK);
        }
    }

    /// What to do before any numbers arrive. Returns true when the person wants to connect a board.
    fn first_time(&mut self, ui: &mut Ui, offline: bool) -> bool {
        let mut connect = false;
        let area = ui.available_rect_before_wrap().shrink2(vec2(22., 0.));
        ScrollArea::vertical().id_salt("plot-start").auto_shrink([false; 2]).show(
            &mut pane(ui, area, "plot-start"),
            |ui| {
                ui.spacing_mut().item_spacing.y = 12.;
                let line = |ui: &mut Ui, text: &str, color| {
                    ui.add(Label::new(RichText::new(text).size(TEXT).color(color)).wrap());
                };
                ui.add_space(14.);
                if self.untimed {
                    line(ui, "These numbers were saved without times. Press F5 to plot a live run.", AMBER);
                }
                line(ui, "Print a name and a number to see a curve", INK);
                Frame::NONE
                    .fill(PANEL)
                    .stroke(SEP)
                    .corner_radius(2)
                    .inner_margin(Margin::symmetric(13, 11))
                    .show(ui, |ui| {
                        ui.add(Label::new(RichText::new(EXAMPLE).size(TEXT).line_height(Some(20.6))).extend())
                    });
                ui.horizontal(|ui| {
                    let time = ui.input(|i| i.time);
                    self.view.copied = self.view.copied.filter(|(_, until)| *until > time);
                    let label = if let Some((_, until)) = self.view.copied {
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(until - time));
                        "Copied"
                    } else {
                        "Copy example"
                    };
                    let button = |label: &str| Button::new(RichText::new(label).size(TEXT)).fill(PAPER);
                    if ui.add(button(label)).clicked() {
                        ui.ctx().copy_text(EXAMPLE.into());
                        self.view.copied = Some((0, time + 1.6));
                    }
                    connect = offline && ui.add(button("Connect the board")).clicked();
                });
                line(ui, "Plain numbers work too. Other text is never drawn.", MUTED);
                ui.add_space(6.);
            },
        );
        connect
    }

    fn keys(&mut self, ui: &mut Ui) {
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let shifted = |key| ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, key));
        if pressed(Key::Space) {
            self.toggle_pause();
        }
        if pressed(Key::L) {
            self.toggle_lanes();
        }
        if pressed(Key::F) {
            self.view.refit();
        }
        if pressed(Key::Plus) || pressed(Key::Equals) || shifted(Key::Plus) || shifted(Key::Equals) {
            self.zoom(0.7, 1.);
        }
        if pressed(Key::Minus) {
            self.zoom(1.4, 1.);
        }
        if pressed(Key::End) {
            self.view.end = None;
        }
        if self.view.selection.is_some() && pressed(Key::Escape) {
            self.view.selection = None;
        }
        for (key, by) in [(Key::ArrowLeft, -0.1), (Key::ArrowRight, 0.1)] {
            if pressed(key) {
                self.look(self.view.end.unwrap_or(self.now) + by * self.view.span);
            }
        }
    }

    /// `offline` offers to connect a board. Returns true when the person wants to.
    pub(in crate::run) fn show(&mut self, ui: &mut Ui, offline: bool) -> bool {
        if self.curves.is_empty() {
            return self.first_time(ui, offline);
        }
        let area = ui.available_rect_before_wrap();
        let stage = ui.interact(area, ui.id().with("plot"), Sense::click_and_drag());
        stage.widget_info(|| {
            let names: Vec<_> = self.curves.iter().map(|curve| curve.name.as_str()).collect();
            WidgetInfo::labeled(WidgetType::Image, true, format!("Serial plot of {}", names.join(", ")))
        });
        if std::mem::take(&mut self.view.focus) || stage.is_pointer_button_down_on() && !stage.has_focus() {
            stage.request_focus();
            self.view.ring = false;
        } else if stage.gained_focus() {
            self.view.ring = true;
        }
        if stage.has_focus() {
            let filter = EventFilter {
                horizontal_arrows: true,
                escape: self.view.selection.is_some(),
                ..EventFilter::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(stage.id, filter));
        }
        self.view.keys = stage.has_focus() || (stage.hovered() && ui.memory(|m| m.focused().is_none()));
        if self.view.keys {
            self.keys(ui);
        }

        let hidden = self.curves.iter().filter(|curve| self.hidden.contains(&curve.name)).count() as f32;
        let bottom = area.bottom() - if self.view.lanes { BOTTOM.max(20. * hidden) } else { BOTTOM };
        let right = area.right() - RIGHT;
        let on = self.visible();
        let groups: Vec<Vec<usize>> =
            if self.view.lanes { on.iter().map(|i| vec![*i]).collect() } else { vec![on.clone()] };
        let top = area.top() + TOP;
        let height = (bottom - top) / groups.len().max(1) as f32;
        let lane = if self.view.lanes { 6. } else { 0. };

        if self.view.plot.is_positive() {
            self.pointer(ui, &stage, self.view.plot);
        }
        let end = self.view.end.unwrap_or(self.now);
        let start = end - self.view.span;
        // The samples on screen, with one more on each side so that lines reach the edges.
        let latest = self.samples.partition_point(|s| s.at <= end).checked_sub(1);
        let samples = self.at(start).saturating_sub(1)..self.samples.len().min(latest.map_or(0, |n| n + 1) + 1);
        let column = self.view.span / f64::from((right - area.left() - LEFT).max(40.) * ui.pixels_per_point());
        let parts = paths(self.samples.range(samples), &on, column);
        let ease = 1. - (-ui.input(|i| i.stable_dt).min(0.1) * 14.).exp();
        let of = |i: usize| on.iter().position(|o| *o == i).map_or(&[][..], |n| &parts[n][..]);
        let mut shown = Vec::with_capacity(groups.len());
        let mut left = area.left() + LEFT;
        for (n, curves) in groups.into_iter().enumerate() {
            let values = curves.iter().flat_map(|i| of(*i)).flatten().map(|(_, value)| *value);
            let target = self.scale(n, extent(values));
            let before = self.view.shown.get(n).filter(|s| s.curves == curves && self.view.lock.is_none());
            let scale = before.map_or(target, |before| {
                std::array::from_fn(|i| {
                    let rest = target[i] - before.scale[i];
                    if rest.abs() < (target[1] - target[0]) * 0.001 {
                        target[i]
                    } else {
                        ui.ctx().request_repaint();
                        before.scale[i] + rest * f64::from(ease)
                    }
                })
            });
            // Long numbers need more space beside the plot.
            for (_, label) in ticks(scale, (height - lane) / if self.view.lanes { 34. } else { 46. }) {
                left = left.max(area.left() + 14. + 6.7 * label.chars().count() as f32);
            }
            shown.push(Shown { curves, scale });
        }
        self.view.shown = shown;
        let plot = Rect::from_min_max(pos2(left, top), pos2(right.max(left + 40.), bottom));

        self.view.plot = plot;
        let x = |time: f64| plot.left() + ((time - start) / (end - start)) as f32 * plot.width();
        let pointer = stage.hover_pos().filter(|at| self.view.drag.is_none() && plot.x_range().contains(at.x));
        let time = |at: f32| start + f64::from((at - plot.left()) / plot.width()) * (end - start);
        let cross = pointer.and_then(|at| self.near(time(at.x))).filter(|i| self.samples[*i].at >= start);
        let cross_x = cross.map(|i| x(self.samples[i].at));

        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let axis = bottom + BOTTOM / 2.;
        let every = step(self.view.span, plot.width() / 75.);
        for n in 0..=(self.view.span / every) as u64 + 1 {
            let at = ((start / every).ceil() + n as f64) * every;
            let place = x(at);
            let covered = cross_x.is_some_and(|cross| (cross - place).abs() < 52.);
            if at >= 0. && place >= plot.left() + 14. && place <= plot.right() - 14. && !covered {
                text(&p, pos2(place, axis), Align2::CENTER_CENTER, &clock(at, digits(every)), 11., FAINT);
            }
        }
        if let Some([a, b]) = self.view.selection {
            let p = p.with_clip_rect(plot.intersect(ui.clip_rect()));
            let marked = Rect::from_x_y_ranges(x(a)..=x(b), plot.y_range());
            p.rect_filled(marked, 0., MARK.gamma_multiply_u8(0x1c));
            for x in [marked.left(), marked.right()] {
                p.vline(x, plot.y_range(), Stroke::new(1_f32, MARK));
            }
        }

        let mut ends: Vec<(usize, f32, f32)> = vec![];
        for (n, Shown { curves, scale }) in self.view.shown.iter().enumerate() {
            let (top, bottom) = (top + n as f32 * height, top + (n + 1) as f32 * height - lane);
            let y =
                |value: f64| bottom - ((value - scale[0]) / (scale[1] - scale[0])) as f32 * (bottom - top - lane);
            for (value, label) in ticks(*scale, (bottom - top) / if self.view.lanes { 34. } else { 46. }) {
                let place = y(value).round() + 0.5;
                if place >= top + 4. && place <= bottom - 3. {
                    p.hline(plot.x_range(), place, Stroke::new(1_f32, GRID));
                    text(&p, pos2(plot.left() - 7., place), Align2::RIGHT_CENTER, &label, 11., FAINT);
                }
            }
            if self.view.lanes && n > 0 {
                p.hline(area.x_range(), top.round() - 0.5, SEP);
            }
            let clip = Rect::from_min_max(pos2(plot.left(), top - 2.), pos2(plot.right() + 1., bottom + 2.));
            let inside = p.with_clip_rect(clip.intersect(p.clip_rect()));
            for &i in curves {
                let hot = self.view.hot == Some(i);
                let color = COLORS[i].gamma_multiply(if self.view.hot.is_some() && !hot { 0.22 } else { 1. });
                let stroke = Stroke::new(if hot { 2.6_f32 } else { 2. }, color);
                for path in of(i) {
                    let path: Vec<Pos2> = path.iter().map(|&(at, value)| pos2(x(at), y(value))).collect();
                    if let [only] = path[..] {
                        inside.circle_filled(only, 2., color);
                    }
                    inside.add(Shape::line(path, stroke));
                }
                if let (Some(sample), Some(at)) = (cross, cross_x)
                    && let Some(value) = self.value(sample, i)
                {
                    let dot = pos2(at, y(value).clamp(top, bottom));
                    p.circle_filled(dot, 5.5, PAPER);
                    p.circle_filled(dot, 4., COLORS[i]);
                }
                let value = latest.and_then(|sample| self.value(sample, i));
                let place = value.map_or(bottom, y).clamp(top + 4., (bottom - 4.).max(top + 4.));
                ends.push((i, place, if self.view.lanes { (top + bottom) / 2. } else { place }));
            }
        }
        self.notes(&p, plot, x, [start, end], cross_x);
        if let (Some(sample), Some(at)) = (cross, cross_x) {
            p.vline(at, plot.y_range(), Stroke::new(1_f32, INK.gamma_multiply_u8(0x66)));
            let decimals = (2. - (self.view.span / 5.).log10().floor()).clamp(2., 6.) as usize;
            pill(&p, plot, pos2(at, axis), &clock(self.samples[sample].at, decimals));
        }
        if let Some([a, b]) = self.view.selection.filter(|[a, b]| b > a) {
            let label = format!("{} · {}", duration(b - a), frequency(1. / (b - a)));
            // Leave space for the button of a locked scale.
            let left = plot.left() + if self.view.lock.is_some() { 131. } else { 0. };
            pill(&p, plot.with_min_x(left), pos2(x((a + b) / 2.), top + 11.), &label);
        }
        if self.too_many {
            let label = format!("Only the first {MAX_CURVES} values are drawn");
            text(&p, pos2(plot.right() - 6., top + 4.), Align2::RIGHT_CENTER, &label, 11., AMBER);
        }
        self.names(
            ui,
            area,
            bottom,
            plot.right(),
            height - lane,
            ends,
            cross.or(latest),
            self.at(start)..latest.map_or(0, |sample| sample + 1),
        );

        if self.view.lock.is_some() {
            let rect = Rect::from_min_size(pos2(plot.left() + 6., area.top() + 6.), vec2(119., 22.));
            let button = ui.interact(rect, stage.id.with("unlock"), Sense::click());
            button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Unlock the scale"));
            let fill = if button.hovered() { BUTTON } else { rgb(0x1c1d20) };
            ui.painter().rect(rect, 2., fill, BUTTON_BORDER, StrokeKind::Inside);
            text(ui.painter(), rect.center(), Align2::CENTER_CENTER, "Scale locked ×", 11.5, AMBER);
            if button.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.view.refit();
            }
        }
        if stage.has_focus() && self.view.ring {
            ui.painter().rect_stroke(area, 0., Stroke::new(1.5_f32, MARK), StrokeKind::Inside);
        }
        false
    }

    fn pointer(&mut self, ui: &Ui, stage: &Response, plot: Rect) {
        let start = self.view.end.unwrap_or(self.now) - self.view.span;
        let time =
            |span: f64, at: f32| start + f64::from(((at - plot.left()) / plot.width()).clamp(0., 1.)) * span;
        let lanes = self.view.lanes;
        let on_scale = |at: Pos2| at.x < plot.left() && !lanes;
        if let Some(at) = stage.hover_pos() {
            let icon = if on_scale(at) { CursorIcon::ResizeVertical } else { CursorIcon::Crosshair };
            ui.ctx().set_cursor_icon(icon);
            let (scroll, pinch) =
                ui.input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), f64::from(i.zoom_delta())));
            let anchor = f64::from(((at.x - plot.left()) / plot.width()).clamp(0., 1.));
            if scroll.y != 0. || pinch != 1. {
                self.zoom((-f64::from(scroll.y) / 200.).exp() / pinch, anchor);
            }
            if scroll.x != 0. {
                let end = self.view.end.unwrap_or(self.now);
                self.look(end - f64::from(scroll.x / plot.width()) * self.view.span);
            }
        }
        if stage.double_clicked() {
            if stage.interact_pointer_pos().is_some_and(on_scale) {
                self.view.refit();
            } else {
                (self.view.end, self.view.selection, self.view.drag) = (None, None, None);
            }
            return;
        }
        let down = stage.is_pointer_button_down_on();
        let Some(at) = stage.interact_pointer_pos().filter(|_| down) else {
            if let Some(Drag::Pan { moved: false, .. }) = self.view.drag.take() {
                self.view.selection = None;
            }
            return;
        };
        let drag = self.view.drag.take().unwrap_or_else(|| {
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
            if on_scale(from) {
                Drag::Scale { from: from.y, scale: self.view.shown.first().map_or([0., 1.], |s| s.scale) }
            } else if ui.input(|i| i.modifiers.shift) {
                self.view.end.get_or_insert(self.now);
                Drag::Measure(time(self.view.span, from.x))
            } else {
                Drag::Pan { from: from.x, end: self.view.end.unwrap_or(self.now), moved: false }
            }
        });
        self.view.drag = Some(match drag {
            Drag::Scale { from, scale: [low, high] } => {
                if at.y != from {
                    let half = (high - low) / 2. * f64::from((at.y - from) / 90.).exp();
                    let middle = (low + high) / 2.;
                    self.view.lock = Some([middle - half, middle + half]);
                    if let Some(shown) = self.view.shown.first_mut() {
                        shown.scale = [middle - half, middle + half];
                    }
                }
                drag
            }
            Drag::Measure(from) => {
                let to = time(self.view.span, at.x);
                self.view.selection = Some([from.min(to), from.max(to)]);
                drag
            }
            Drag::Pan { from, end, moved } => {
                let moved = moved || (at.x - from).abs() > 3.;
                if moved {
                    self.look(end - f64::from((at.x - from) / plot.width()) * self.view.span);
                }
                Drag::Pan { from, end, moved }
            }
        });
    }

    /// Text between the numbers, as marks on the time axis.
    fn notes(&self, p: &Painter, plot: Rect, x: impl Fn(f64) -> f32, time: [f64; 2], cross: Option<f32>) {
        let first = self.notes.partition_point(|note| note.at < time[0]);
        let last = self.notes.partition_point(|note| note.at <= time[1]);
        let mut before = f32::NEG_INFINITY;
        let mut near: Option<(f32, f32, &str)> = None;
        for note in self.notes.range(first..last.max(first)) {
            let at = x(note.at);
            if let Some(distance) = cross.map(|cross| (cross - at).abs())
                && distance < 9.
                && near.is_none_or(|(best, ..)| distance <= best)
            {
                near = Some((distance, at, &note.text));
            }
            // Many messages stay a row of marks.
            if at - before >= 6. {
                before = at;
                let corners =
                    [vec2(-4., 0.), vec2(4., 0.), vec2(0., -6.)].map(|d| pos2(at, plot.bottom()) + d).to_vec();
                p.add(Shape::convex_polygon(corners, MUTED, Stroke::NONE));
            }
        }
        if let Some((_, at, note)) = near {
            let note = shorten(note, ((plot.width() - 14.) / 6.7) as usize);
            let galley = p.layout_no_wrap(note, FontId::monospace(11.), INK);
            let width = galley.size().x + 14.;
            let left = (at - width / 2.).min(plot.right() - width).max(plot.left());
            let rect = Rect::from_min_size(pos2(left, plot.bottom() - 29.), vec2(width, 19.));
            p.rect_filled(rect, 0., BUTTON);
            p.galley(rect.center() - galley.size() / 2., galley, INK);
        }
    }

    /// Names and values where the curves end.
    #[allow(clippy::too_many_arguments)]
    fn names(
        &mut self,
        ui: &Ui,
        area: Rect,
        bottom: f32,
        right: f32,
        height: f32,
        mut ends: Vec<(usize, f32, f32)>,
        sample: Option<usize>,
        samples: Range<usize>,
    ) {
        let lanes = self.view.lanes;
        // Small lanes only have space for one line.
        let tall = lanes && height >= 50.;
        let off: Vec<usize> = (0..self.curves.len()).filter(|i| ends.iter().all(|end| end.0 != *i)).collect();
        if !lanes {
            let rank = |i: usize| self.view.order.iter().position(|o| *o == i).unwrap_or(i);
            ends.sort_by_key(|end| rank(end.0));
            for _ in 0..ends.len() {
                for k in 1..ends.len() {
                    if ends[k - 1].1 - ends[k].1 >= 14. {
                        ends.swap(k - 1, k);
                    }
                }
            }
            self.view.order = ends.iter().map(|end| end.0).collect();
            let top = area.top() + TOP;
            let gap = 21f32.min((bottom - top) / self.curves.len().max(1) as f32);
            for k in 1..ends.len() {
                ends[k].2 = ends[k].2.max(ends[k - 1].2 + gap);
            }
            let mut limit = bottom - 8. - gap * off.len() as f32;
            for end in ends.iter_mut().rev() {
                end.2 = end.2.min(limit);
                limit = end.2 - gap;
            }
        }
        for (n, &i) in off.iter().enumerate() {
            let place = if lanes { area.bottom() - 10. } else { bottom - 11. } - 21. * n as f32;
            ends.push((i, f32::NAN, place));
        }
        let mut hot = None;
        for (i, from, place) in ends {
            let curve = &self.curves[i];
            let shown = !from.is_nan();
            let size = vec2(126., if tall && shown { 52. } else { 20. });
            let rect = Rect::from_center_size(pos2(area.right() - 4. - size.x / 2., place), size);
            let name = ui.interact(rect, ui.id().with(("plot-name", i)), Sense::click());
            name.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, shown, &curve.name));
            let p = ui.painter();
            if name.hovered() || name.has_focus() {
                p.rect_filled(rect, 2., rgb(0x222326));
                hot = shown.then_some(i);
            }
            if name.has_focus() {
                p.rect_stroke(rect, 2., Stroke::new(1.5_f32, MARK), StrokeKind::Inside);
            }
            let faded = if self.view.hot.is_some_and(|hot| hot != i) { 0.22 } else { 0.7 };
            if shown && !lanes {
                let line = [pos2(right + 1., from), pos2(right + 10., place)];
                p.line_segment(line, Stroke::new(1.2_f32, COLORS[i].gamma_multiply(faded)));
            }
            let dim = |color: Color32| if shown { color } else { color.gamma_multiply(0.5) };
            let row = |y: f32| pos2(rect.left() + 19., rect.top() + y);
            let first = row(if tall && shown { 10. } else { 10.5 });
            let dot = pos2(rect.left() + 8., first.y);
            if shown {
                p.circle_filled(dot, 4., COLORS[i]);
            } else {
                p.circle_stroke(dot, 3.25, Stroke::new(1.5_f32, dim(COLORS[i])));
            }
            let mut value = String::new();
            if shown && let Some(sample) = sample {
                value = match self.view.selection {
                    Some([a, b]) => {
                        let at = |time| self.near(time).and_then(|sample| self.value(sample, i));
                        at(a).zip(at(b)).map_or("—".into(), |(a, b)| {
                            let sign = if b < a { "−" } else { "+" };
                            format!("{sign}{}", figure((b - a).abs(), curve.decimals))
                        })
                    }
                    None => self.value(sample, i).map_or("—".into(), |v| figure(v, curve.decimals)),
                };
            }
            let bold = |size| FontId::new(size, bold_family());
            let mut letters = 13;
            if tall && shown {
                p.text(row(28.5), Align2::LEFT_CENTER, &value, bold(17.), INK);
                let part = match self.view.selection {
                    Some([a, b]) => self.at(a)..self.at(b).max(self.at(a)),
                    None => samples.clone(),
                };
                if let Some([low, high]) = extent(self.samples.range(part).map(|s| s.values[i])) {
                    let range = format!("{} to {}", figure(low, curve.decimals), figure(high, curve.decimals));
                    text(p, row(45.), Align2::LEFT_CENTER, &range, 10.5, FAINT);
                }
            } else {
                let at = pos2(rect.right() - 4., first.y);
                let used = p.text(at, Align2::RIGHT_CENTER, &value, bold(TEXT), INK);
                letters = ((used.left() - 6. - first.x) / 7.6).max(1.) as usize;
            }
            text(p, first, Align2::LEFT_CENTER, &shorten(&curve.name, letters), TEXT, dim(MUTED));
            let tip = format!("{}\nClick to {}", curve.name, if shown { "hide" } else { "show" });
            if name.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                let name = curve.name.clone();
                if !self.hidden.remove(&name) {
                    self.hidden.insert(name);
                }
                self.view.refit();
            }
        }
        if self.view.hot != hot {
            self.view.hot = hot;
            ui.ctx().request_repaint();
        }
    }
}

/// Round values of the scale and their labels.
fn ticks([low, high]: Scale, count: f32) -> Vec<(f64, String)> {
    let step = step(high - low, count);
    let decimals = digits(step);
    let first = (low / step).ceil();
    let values = (0..60).map(|n| (first + f64::from(n)) * step).take_while(|value| *value <= high);
    let plain = step >= 1e-6 && low.abs().max(high.abs()) < 1e8;
    let label = |value: f64| {
        // Not -0.
        let value = if value.abs() < step / 2. { 0. } else { value };
        if plain { format!("{value:.decimals$}") } else { format!("{value:.2e}") }
    };
    values.map(|value| (value, label(value))).collect()
}

/// A short label that stays inside the plot.
fn pill(p: &Painter, plot: Rect, at: Pos2, label: &str) {
    let galley = p.layout_no_wrap(label.into(), FontId::monospace(11.), INK);
    let width = galley.size().x + 12.;
    let x = at.x.max(plot.left() + width / 2.).min(plot.right() - width / 2.);
    let rect = Rect::from_center_size(pos2(x, at.y), vec2(width, 18.));
    p.rect_filled(rect, 0., PILL);
    p.galley(rect.center() - galley.size() / 2., galley, INK);
}

#[cfg(test)]
mod tests;
