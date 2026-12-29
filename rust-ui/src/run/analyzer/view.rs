//! What the person sees and does: signals below each other on one time axis, a strip with the whole
//! run above them, looking back, zooming and measuring. It works like the plotter.
//!
//! Sections: view/time-axis types and column mapping (`Drag`, `View`, `Columns`); waveform
//! geometry and mesh rendering (`Track`, `Pen`, `Column`); `impl Analyzer` interaction and
//! painting (`controls`, `keys`, `show`, `pointer`, `strip`, `grid`, `note`, `lanes`, `arrows`,
//! `foot`).
use super::*;
use crate::run::{axis::*, controls::*};

const SPANS: [(f64, &str); 6] =
    [(0.001, "1 ms"), (0.01, "10 ms"), (0.1, "100 ms"), (1., "1 s"), (10., "10 s"), (60., "60 s")];
/// Shortest and longest time across the plot in seconds.
const LIMITS: [f64; 2] = [1e-6, 3600.];
const TOP: f32 = 8.;
/// Height of the whole run, of the time and of the line with the signals that are not shown.
const STRIP: f32 = 22.;
const AXIS: f32 = 22.;
const FOOT: f32 = 24.;
const RIGHT: f32 = 14.;
/// Lowest and highest signals. More signals than fit scroll.
const LANE: [f32; 2] = [24., 56.];
const SMALL: f32 = 11.;
const GRID: Color32 = rgb(0x1e2023);
/// The line of a signal between its pulses.
const REST: Color32 = rgb(0x4b4e54);
const PILL: Color32 = rgb(0x343639);

enum Drag {
    Pan { from: f32, end: f64, moved: bool },
    Measure(u64),
    Strip,
}

struct Places {
    plot: Rect,
    strip: Rect,
    /// The first signal, which can be scrolled out of sight.
    top: f32,
    lane: f32,
}

pub(super) struct View {
    /// Seconds across the plot.
    span: f64,
    /// The whole run instead, however long it takes.
    whole: bool,
    /// Time at the right edge, or None to follow the run.
    end: Option<f64>,
    /// A measured time.
    selection: Option<[u64; 2]>,
    /// Pause when this signal rises or falls.
    waiting: Option<(usize, bool)>,
    /// Where that happened.
    found: Option<u64>,
    drag: Option<Drag>,
    /// The last click hit the plot, and not a button on it.
    clicked: bool,
    /// The signal under the pointer.
    hot: Option<usize>,
    /// Bring this signal into view and mark it until the pointer comes.
    reveal: Option<usize>,
    scroll: bool,
    /// Where things were in the last frame.
    places: Places,
    keys: Keys,
}

impl Default for View {
    fn default() -> Self {
        Self {
            span: 10.,
            whole: false,
            end: None,
            selection: None,
            waiting: None,
            found: None,
            drag: None,
            clicked: false,
            hot: None,
            reveal: None,
            scroll: false,
            places: Places { plot: Rect::NOTHING, strip: Rect::NOTHING, top: 0., lane: LANE[0] },
            keys: Keys::default(),
        }
    }
}

impl View {
    /// `replay` showed all of a finished check.
    pub(super) fn restart(&self, replay: bool) -> Self {
        Self { span: self.span, whole: self.whole && !replay, keys: self.keys.again(), ..Self::default() }
    }

    pub(super) fn fit(&mut self) {
        self.whole = true;
    }

    pub(super) fn reveal(&mut self, signal: usize) {
        (self.reveal, self.scroll) = (Some(signal), true);
    }
}

/// Four digits, without zeros at the end.
fn figure(value: f64) -> String {
    let decimals = (3. - value.abs().max(1e-9).log10().floor()).clamp(0., 4.) as usize;
    let text = format!("{value:.decimals$}");
    if decimals == 0 { text } else { text.trim_end_matches('0').trim_end_matches('.').into() }
}

fn duration(seconds: f64) -> String {
    match seconds {
        s if s < 999.95e-6 => format!("{} µs", figure(s * 1e6)),
        s if s < 0.99995 => format!("{} ms", figure(s * 1e3)),
        s => format!("{} s", figure(s)),
    }
}

fn frequency(hz: f64) -> String {
    match hz {
        f if f < 999.95 => format!("{} Hz", figure(f)),
        f if f < 999.95e3 => format!("{} kHz", figure(f / 1e3)),
        f => format!("{} MHz", figure(f / 1e6)),
    }
}

/// Pixels of the screen that belong to fixed times. Everything moves in whole pixels, so that pulses
/// keep their width while they move.
struct Columns {
    /// The first column, counted from the start of time.
    start: f64,
    count: usize,
    /// Seconds in a column.
    width: f64,
    left: f32,
    /// Size of a column in points.
    pixel: f32,
}

impl Columns {
    fn new(plot: Rect, start: f64, span: f64, pixels_per_point: f32) -> Self {
        let count = (plot.width() * pixels_per_point).round().max(1.);
        let width = span / f64::from(count);
        let start = (start / width).round();
        Self { start, count: count as usize, width, left: plot.left(), pixel: 1. / pixels_per_point }
    }

    /// Columns from the left edge.
    fn column(&self, seconds: f64) -> f64 {
        seconds / self.width - self.start
    }

    fn place(&self, column: f64) -> f32 {
        self.left + column.floor() as f32 * self.pixel
    }

    fn x(&self, seconds: f64) -> f32 {
        self.place(self.column(seconds).clamp(-9e3, self.count as f64 + 9e3))
    }

    fn time(&self, x: f32) -> f64 {
        (f64::from((x - self.left) / self.pixel) + self.start) * self.width
    }
}

/// How much of every column these times fill, from 0 to 1.
fn fill(shares: &mut [f32], from: f64, to: f64) {
    let (from, to) = (from.max(0.), to.min(shares.len() as f64));
    if from >= to {
        return;
    }
    let (first, last) = (from as usize, (to.ceil() as usize - 1).min(shares.len() - 1));
    for (n, share) in shares[first..=last].iter_mut().enumerate() {
        let left = (first + n) as f64;
        *share += (to.min(left + 1.) - from.max(left)) as f32;
    }
}

/// Draws columns brighter the more of them is filled. Columns alike become one rectangle.
fn shade(
    mesh: &mut Mesh,
    columns: &Columns,
    first: usize,
    shares: &[f32],
    y: Rangef,
    color: impl Fn(f32) -> Color32,
) {
    const STEPS: f32 = 24.;
    let step = |share: f32| if share <= 0. { 0. } else { (share * STEPS).ceil().min(STEPS) };
    let mut from = 0;
    while from < shares.len() {
        let level = step(shares[from]);
        let to = shares[from..].iter().position(|share| step(*share) != level).map_or(shares.len(), |n| from + n);
        let [left, right] = [from, to].map(|n| columns.place((first + n) as f64));
        let color = color(level / STEPS);
        if color.a() > 0 {
            mesh.add_colored_rect(Rect::from_x_y_ranges(left..=right, y), color);
        }
        from = to;
    }
}

impl Track {
    /// Whether the signal differs from its level between pulses.
    fn is_active(&self, value: Option<u16>) -> bool {
        value.is_some() && value != self.rest
    }

    /// The pulse to read at this moment. One that is hardly visible is also read close to it.
    fn near(&self, tick: u64, now: u64, pixel: f64) -> Option<usize> {
        let end = |i: usize| self.changes.get(i + 1).map_or(now, |next| next.tick);
        let length = |i: usize| (end(i) - self.changes[i].tick) as f64;
        let i = self.at(tick)?;
        let close = |i: usize| {
            let change = self.changes.get(i).filter(|_| length(i) < 3. * pixel)?;
            let distance = change.tick.abs_diff(tick).min(end(i).abs_diff(tick)) as f64;
            (distance <= 4. * pixel).then_some((i, distance))
        };
        if length(i) < 3. * pixel {
            return Some(i);
        }
        let around = [i.checked_sub(1), Some(i + 1)].into_iter().flatten().filter_map(close);
        Some(around.min_by(|a, b| a.1.total_cmp(&b.1)).map_or(i, |(i, _)| i))
    }
}

/// Draws one signal: pulses as lines, and as shades where they are too close to tell apart.
struct Pen<'a> {
    mesh: Mesh,
    track: &'a Track,
    columns: &'a Columns,
    lane: Rangef,
    color: Color32,
    hz: f64,
    now: u64,
}

impl Pen<'_> {
    fn column(&self, tick: u64) -> f64 {
        self.columns.column(tick as f64 / self.hz)
    }

    /// Columns where this value begins and ends.
    fn ends(&self, i: usize) -> [f64; 2] {
        let next = self.track.changes.get(i + 1).map_or(self.now, |next| next.tick);
        [self.track.changes[i].tick, next].map(|tick| self.column(tick))
    }

    /// Whole pixels for a size in points.
    fn size(&self, points: f32) -> f32 {
        (points / self.columns.pixel).round().max(1.) * self.columns.pixel
    }

    fn upright(&mut self, column: f64, strength: f32) {
        let x = self.columns.place(column);
        let line = Rect::from_x_y_ranges(x..=x + self.size(1.), self.lane);
        self.mesh.add_colored_rect(line, self.color.gamma_multiply(strength));
    }

    fn level(&mut self, i: usize) {
        let Some(value) = self.track.changes[i].value else { return };
        let count = self.columns.count as f64;
        let [from, to] = self.ends(i).map(|column| column.clamp(-9., count + 9.));
        let (left, right) = (self.columns.place(from), self.columns.place(to));
        let active = self.track.is_active(Some(value));
        if active {
            let body = Rect::from_x_y_ranges(left..=right, self.lane);
            self.mesh.add_colored_rect(body, self.color.gamma_multiply(0.14));
        }
        let (size, color) = if active { (self.size(1.5), self.color) } else { (self.size(1.), REST) };
        let Rangef { min, max } = self.lane;
        let y = if value > 0 { min..=min + size } else { max - size..=max };
        self.mesh.add_colored_rect(Rect::from_x_y_ranges(left..=right + self.size(1.), y), color);
        if active {
            let edges = [self.track.edge(i).map(|_| from), self.track.edge(i + 1).map(|_| to)];
            edges.into_iter().flatten().for_each(|at| self.upright(at, 0.75));
        }
    }

    /// Changes that are closer than two columns.
    fn narrow(&mut self, group: Range<usize>) {
        if group.is_empty() {
            return;
        }
        let first = self.ends(group.start)[0];
        if group.len() == 1 {
            // A pulse that is shorter than a pixel still shows.
            if self.track.edge(group.start).or(self.track.edge(group.end)).is_some() {
                self.upright(first, 0.95);
            }
            return;
        }
        let first = first.floor().max(0.);
        let last = self.ends(group.end - 1)[1].ceil().min(self.columns.count as f64);
        if first >= last {
            return;
        }
        let mut shares = vec![0.; (last - first) as usize];
        for i in group.filter(|i| self.track.is_active(self.track.changes[*i].value)) {
            let [from, to] = self.ends(i);
            fill(&mut shares, from - first, to - first);
        }
        let color = |share| self.color.gamma_multiply(0.16 + 0.62 * share);
        shade(&mut self.mesh, self.columns, first as usize, &shares, self.lane, color);
    }

    fn digital(mut self) -> Mesh {
        let start = (self.columns.start.max(0.) * self.columns.width * self.hz) as u64;
        let from = self.track.at(start).unwrap_or(0);
        let mut group = from..from;
        for i in from..self.track.changes.len() {
            let [left, right] = self.ends(i);
            if left > self.columns.count as f64 {
                break;
            }
            if right - left < 2. {
                group.end = i + 1;
                continue;
            }
            self.narrow(group);
            self.level(i);
            group = i + 1..i + 1;
        }
        self.narrow(group);
        self.mesh
    }

    /// Voltages as lines from 0 to 5 V.
    fn analog(&self) -> Vec<Shape> {
        let y = |mv: u16| self.lane.max - self.lane.span() * (f32::from(mv) / 5000.).min(1.);
        let start = (self.columns.start.max(0.) * self.columns.width * self.hz) as u64;
        let mut lines = vec![vec![]];
        let mut column = None::<Column>;
        for i in self.track.at(start).unwrap_or(0)..self.track.changes.len() {
            let [from, to] = self.ends(i).map(|at| at.max(-9.));
            if from > self.columns.count as f64 {
                break;
            }
            let Some(value) = self.track.changes[i].value.map(y) else {
                column.take().into_iter().for_each(|column| column.end(&mut lines));
                lines.push(vec![]);
                continue;
            };
            for x in [from, to].map(|at| self.columns.place(at)) {
                match &mut column {
                    Some(column) if column.x == x => column.add(value),
                    _ => {
                        let column =
                            column.replace(Column { x, first: value, low: value, high: value, last: value });
                        column.into_iter().for_each(|column| column.end(&mut lines));
                    }
                }
            }
        }
        column.into_iter().for_each(|column| column.end(&mut lines));
        let stroke = Stroke::new(1.5_f32, self.color);
        lines.into_iter().filter(|line| line.len() > 1).map(|line| Shape::line(line, stroke)).collect()
    }
}

/// The voltages in one column of the screen, however many there are.
struct Column {
    x: f32,
    first: f32,
    low: f32,
    high: f32,
    last: f32,
}

impl Column {
    fn add(&mut self, y: f32) {
        (self.low, self.high, self.last) = (self.low.min(y), self.high.max(y), y);
    }

    fn end(self, lines: &mut [Vec<Pos2>]) {
        let Some(line) = lines.last_mut() else { return };
        for y in [self.first, self.low, self.high, self.last] {
            let at = pos2(self.x, y);
            if line.last() != Some(&at) {
                line.push(at);
            }
        }
    }
}

/// What the time axis says about the pointer, and the pulse that it means.
struct Note {
    text: Vec<(String, Color32)>,
    /// Where it belongs.
    x: f32,
    /// The signal and its change that began the pulse.
    pulse: Option<(usize, usize)>,
}

impl Analyzer {
    pub(in crate::run) fn focus(&mut self) {
        self.view.keys.wanted = true;
    }

    /// Whether Escape removes the measurement instead of stopping the run.
    pub(in crate::run) fn takes_escape(&self) -> bool {
        self.view.keys.on && self.view.selection.is_some()
    }

    fn length(&self) -> f64 {
        self.seconds(self.now - self.first).max(LIMITS[0])
    }

    fn span(&self) -> f64 {
        if self.view.whole && self.view.end.is_none() { self.length() } else { self.view.span }
    }

    fn end(&self) -> f64 {
        self.view.end.unwrap_or(self.seconds(self.now))
    }

    /// The measured time, or else the time on screen.
    pub(super) fn range(&self) -> (u64, u64) {
        match self.view.selection {
            Some([from, to]) => (from, to),
            None => (self.tick(self.end() - self.span()), self.tick(self.end())),
        }
    }

    /// The time that has to stay in the recording, because the person looks at it.
    pub(super) fn held(&self) -> [u64; 2] {
        let view = match self.view.end {
            None => [self.now; 2],
            Some(end) => [end - self.span(), end].map(|seconds| self.tick(seconds)),
        };
        self.view.selection.map_or(view, |[from, to]| [from.min(view[0]), to.max(view[1])])
    }

    fn pause(&mut self) {
        if self.view.end.is_none() {
            self.view.span = self.span();
            self.view.end = Some(self.end());
        }
    }

    fn follow(&mut self) {
        (self.view.end, self.view.selection, self.view.found) = (None, None, None);
    }

    fn toggle_pause(&mut self) {
        if self.stop_waiting() {
            return;
        }
        if self.view.end.is_some() {
            self.follow();
        } else {
            self.view.selection = None;
            self.pause();
        }
    }

    fn whole(&mut self) {
        self.view.whole = true;
        self.go_live();
    }

    /// Follow the run again, but keep a measurement.
    fn go_live(&mut self) {
        (self.view.end, self.view.found) = (None, None);
    }

    /// Move the right edge. The view follows the run once it gets to the newest change.
    fn look(&mut self, end: f64) {
        let now = self.seconds(self.now);
        let end = end.max(now.min(self.seconds(self.first) + self.span()));
        // A view that waits for what comes after a pause is already further.
        if end >= now && self.view.end.is_none_or(|old| end > old) {
            self.go_live();
        } else {
            self.stay(end);
        }
    }

    /// Pause with this right edge, but not beyond the recording.
    fn stay(&mut self, end: f64) {
        self.pause();
        self.view.whole = false;
        let now = self.seconds(self.now);
        let low = now.min(self.seconds(self.first) + self.view.span);
        // The view can already wait for what comes after a pause.
        self.view.end = Some(end.clamp(low, now.max(self.end())));
    }

    /// Change the time across the plot. `anchor` stays in place, from 0 at the left to 1.
    fn zoom(&mut self, factor: f64, anchor: f64) {
        let old = self.span();
        self.view.span = (old * factor).clamp(LIMITS[0], LIMITS[1].min(self.length().max(old)));
        self.view.whole = false;
        if let Some(end) = self.view.end {
            self.look(end + (self.view.span - old) * (1. - anchor));
        }
    }

    /// Pause when this signal rises or falls. Until then the view follows the run.
    fn wait(&mut self, signal: usize, rise: bool) {
        self.follow();
        self.view.waiting = Some((signal, rise));
    }

    /// Returns whether the view waited for a change.
    pub(in crate::run) fn stop_waiting(&mut self) -> bool {
        self.view.waiting.take().is_some()
    }

    /// A signal rose or fell.
    pub(super) fn changed(&mut self, signal: usize, rise: bool) {
        if self.view.waiting == Some((signal, rise)) {
            self.pause();
            (self.view.waiting, self.view.found) = (None, Some(self.now));
            // The rest of the view fills with what follows.
            if !self.view.whole {
                self.view.end = Some(self.seconds(self.now) + self.view.span * 0.45);
            }
        }
    }

    /// The change of a signal before or after the view.
    fn beyond(&self, signal: usize, forward: bool) -> Option<u64> {
        let track = &self.tracks[signal];
        let edge = self.tick(if forward { self.end() } else { self.end() - self.span() });
        if forward {
            let next = track.at(edge).map_or(0, |i| i + 1);
            (next..track.changes.len()).find_map(|i| track.edge(i))
        } else {
            let next = track.changes.partition_point(|change| change.tick < edge);
            (0..next).rev().find_map(|i| track.edge(i))
        }
    }

    fn jump(&mut self, forward: bool, signals: &[usize]) {
        let next = signals.iter().filter(|i| !self.tracks[**i].is_analog());
        let next = next.filter_map(|i| self.beyond(*i, forward));
        if let Some(tick) = if forward { next.min() } else { next.max() } {
            // Following the run would carry the change away.
            self.stay(self.seconds(tick) + self.span() * if forward { 0.65 } else { 0.35 });
        }
    }

    /// Width of the controls in the tab bar.
    pub(in crate::run) const CONTROLS: f32 = 248.;

    /// `live` says whether the run goes on.
    pub(in crate::run) fn controls(&mut self, ui: &mut Ui, live: bool) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let more = more(ui);
            menu(&more, RectAlign::BOTTOM_END, 262., |ui| self.menu(ui));

            let round = |v: f64| if v < 9.95 && v.fract() > 0.05 { format!("{v:.1}") } else { format!("{v:.0}") };
            let label = match self.span() {
                _ if self.view.whole => "Whole run".into(),
                s if s < 1e-3 => format!("{} µs", round(s * 1e6)),
                s if s < 1. => format!("{} ms", round(s * 1e3)),
                s => format!("{} s", round(s)),
            };
            let span = span(ui, &label, 36. + 7.6 * label.chars().count() as f32);
            menu(&span, RectAlign::BOTTOM_END, 130., |ui| {
                for (seconds, label) in SPANS {
                    if row(ui, label, "", INK) {
                        let middle = self.end() - self.span() / 2.;
                        (self.view.span, self.view.whole) = (seconds, false);
                        if self.view.end.is_some() {
                            self.look(middle + seconds / 2.);
                        }
                        ui.close();
                    }
                }
                if row(ui, "Whole run", "F", INK) {
                    self.whole();
                    ui.close();
                }
            });

            let clicked = match self.view.waiting {
                Some((i, rise)) => {
                    let letters = (ui.available_width() / 7.6) as usize;
                    let action = if rise { "rise" } else { "fall" };
                    let name = shorten(self.tracks[i].name(), letters.saturating_sub(21).max(4));
                    let label = format!("Waiting for {name} to {action}");
                    let width = (33. + 7.6 * label.chars().count() as f32).min(ui.available_width());
                    let button = quiet(ui, &label, width, false).on_hover_text("Stop waiting (Esc)");
                    let left = button.rect.left_center() + vec2(9., 0.);
                    ui.painter().circle_filled(left + vec2(3.5, 0.), 3.5, AMBER);
                    text(ui.painter(), left + vec2(14., 0.), Align2::LEFT_CENTER, &label, TEXT, INK);
                    button.clicked()
                }
                None => follow(ui, self.view.end.is_none(), live),
            };
            if clicked {
                self.toggle_pause();
            }
        });
    }

    fn menu(&mut self, ui: &mut Ui) {
        let what = if self.view.selection.is_some() { "measured time" } else { "view" };
        for format in [Export::Csv, Export::Vcd] {
            if row(ui, &format!("Save {what} as {}", format.label()), "", INK) {
                self.export = Some(format);
                ui.close();
            }
        }
        hints(
            ui,
            &[
                ("Pause", "Space"),
                ("Look back", "drag"),
                ("Zoom", "scroll"),
                ("Measure", "Shift + drag"),
                ("Whole run", "F"),
                ("Next change", "Shift + → or ←"),
                ("Back to live", "double-click"),
            ],
        );
    }

    fn keys(&mut self, ui: &mut Ui, shown: &[usize]) {
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let shifted = |key| ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, key));
        if pressed(Key::Space) {
            self.toggle_pause();
        }
        if pressed(Key::F) {
            self.whole();
        }
        if shifted(Key::Plus) || shifted(Key::Equals) || pressed(Key::Plus) || pressed(Key::Equals) {
            self.zoom(0.7, 0.5);
        }
        if pressed(Key::Minus) {
            self.zoom(1.4, 0.5);
        }
        if pressed(Key::End) {
            self.follow();
        }
        if self.takes_escape() && pressed(Key::Escape) {
            self.view.selection = None;
        }
        for (key, forward) in [(Key::ArrowLeft, false), (Key::ArrowRight, true)] {
            if shifted(key) {
                let hot = self.view.hot.map(|i| [i]);
                self.jump(forward, hot.as_ref().map_or(shown, |hot| &hot[..]));
            } else if pressed(key) {
                self.look(self.end() + if forward { 0.1 } else { -0.1 } * self.span());
            }
        }
    }

    /// `live` says whether the run goes on.
    pub(in crate::run) fn show(&mut self, ui: &mut Ui, live: bool) {
        let area = ui.available_rect_before_wrap();
        if !self.available() {
            let label = if live { "Waiting for signals" } else { "This run recorded no signals" };
            text(ui.painter(), area.center(), Align2::CENTER_CENTER, label, TEXT, FAINT);
            return;
        }
        if !live {
            self.view.waiting = None;
        }
        let shown = self.shown();
        let stage = ui.interact(area, ui.id().with("signals"), Sense::click_and_drag());
        stage.widget_info(|| {
            let names: Vec<_> = shown.iter().map(|i| self.tracks[*i].name()).collect();
            WidgetInfo::labeled(WidgetType::Image, true, format!("Signals {}", names.join(", ")))
        });
        self.view.keys.update(ui, &stage, self.takes_escape());
        if self.view.keys.on {
            self.keys(ui, &shown);
        }

        let foot = if self.has_foot() { FOOT } else { 0. };
        let pixels = ui.pixels_per_point();
        let whole = |v: f32| (v * pixels).round() / pixels;
        let left = whole(area.left() + self.gutter(ui, &shown).min(area.width() * 0.45));
        let right = whole((area.right() - RIGHT).max(left + 40.));
        let axis = whole((area.bottom() - foot - AXIS).max(area.top() + TOP + STRIP + 12. + LANE[0]));
        let strip = Rect::from_min_max(pos2(left, area.top() + TOP), pos2(right, area.top() + TOP + STRIP));
        let plot = Rect::from_min_max(pos2(left, strip.bottom() + 12.), pos2(right, axis));
        (self.view.places.plot, self.view.places.strip) = (plot, strip);
        self.pointer(ui, &stage, &shown);

        let span = self.span();
        let columns = Columns::new(plot, self.end() - span, span, pixels);
        // Buttons on the plot do not hide the pointer from it.
        let pointer = ui.ctx().pointer_hover_pos().filter(|at| {
            self.view.drag.is_none()
                && ui.rect_contains_pointer(plot.with_max_y(axis + AXIS))
                && columns.time(at.x) <= self.seconds(self.now)
                && columns.time(at.x) >= self.seconds(self.first) - columns.width
        });
        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        text(&p, pos2(area.left() + 12., strip.center().y), Align2::LEFT_CENTER, "Whole run", SMALL, FAINT);
        self.strip(&p, &shown, pixels);

        let hovered = ui.rect_contains_pointer(area) && self.view.drag.is_none();
        let lanes = plot.with_min_x(area.left()).with_max_x(area.right());
        let at = ui.ctx().pointer_hover_pos().filter(|at| hovered && lanes.contains(*at));
        let lane = at.map(|at| ((at.y - self.view.places.top) / self.view.places.lane) as usize);
        self.view.hot = lane.and_then(|lane| shown.get(lane)).copied();
        if at.is_some() && !self.view.scroll {
            self.view.reveal = None;
        }
        let note = self.note(&columns, pointer);
        self.grid(&p, &columns, plot, note.as_ref());
        if shown.is_empty() {
            let hint = "Click a name below to show it";
            let label = if self.tracks.iter().any(|track| track.moved) {
                "All signals are hidden"
            } else {
                "No signal has changed yet"
            };
            let middle = plot.center();
            text(&p, middle - vec2(0., 9.), Align2::CENTER_CENTER, label, TEXT, MUTED);
            text(&p, middle + vec2(0., 9.), Align2::CENTER_CENTER, hint, SMALL, FAINT);
        }
        let moment = pointer.map_or(self.tick(self.end()), |at| self.begun(columns.time(at.x)));
        let source = scroll_area::ScrollSource { drag: false, ..Default::default() };
        ScrollArea::vertical()
            .id_salt("signals")
            .auto_shrink([false; 2])
            .min_scrolled_height(0.)
            .scroll_source(source)
            .show(&mut pane(ui, lanes, "signals"), |ui| {
                self.lanes(ui, &shown, &columns, moment, note.as_ref().and_then(|note| note.pulse), live)
            });

        let inside = p.with_clip_rect(plot.expand2(vec2(1., 0.)).intersect(p.clip_rect()));
        if let Some([from, to]) = self.view.selection {
            let [from, to] = [from, to].map(|tick| columns.x(self.seconds(tick)));
            inside.rect_filled(Rect::from_x_y_ranges(from..=to, plot.y_range()), 0., MARK.gamma_multiply_u8(0x1c));
            [from, to].into_iter().for_each(|x| {
                inside.vline(x, plot.y_range(), Stroke::new(1_f32, MARK));
            });
        }
        if let Some(found) = self.view.found {
            inside.vline(columns.x(self.seconds(found)), plot.y_range(), Stroke::new(1_f32, AMBER));
        }
        if let Some(at) = pointer {
            inside.vline(at.x, plot.y_range(), Stroke::new(1_f32, INK.gamma_multiply_u8(0x55)));
        }
        if let Some(note) = note {
            self.label(&p, area, plot, note);
        }
        self.arrows(ui, &columns, plot);
        if foot > 0. {
            self.foot(ui, area.with_min_y(area.bottom() - FOOT));
        }
        self.view.keys.paint(ui, &stage);
    }

    fn pointer(&mut self, ui: &Ui, stage: &Response, shown: &[usize]) {
        let Places { plot, strip, .. } = self.view.places;
        let columns = |a: &Self| Columns::new(plot, a.end() - a.span(), a.span(), ui.pixels_per_point());
        let waves = plot.with_max_y(plot.bottom() + AXIS);
        if let Some(at) = stage.hover_pos() {
            if strip.contains(at) {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            } else if waves.contains(at) {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                // Beside the plot the wheel scrolls through the signals.
                let (scroll, pinch) =
                    ui.input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), f64::from(i.zoom_delta())));
                if scroll.y != 0. || pinch != 1. {
                    let anchor = f64::from((at.x - plot.left()) / plot.width());
                    self.zoom((-f64::from(scroll.y) / 200.).exp() / pinch, anchor);
                }
                if scroll.x != 0. {
                    self.look(self.end() - f64::from(scroll.x / plot.width()) * self.span());
                }
            }
        }
        if ui.input(|i| i.pointer.any_click()) {
            // A button can go away with the first click, so that the second one hits the plot.
            let twice = std::mem::replace(&mut self.view.clicked, stage.clicked());
            if twice && stage.double_clicked() {
                self.follow();
                self.view.drag = None;
                return;
            }
        }
        let Some(at) = stage.interact_pointer_pos().filter(|_| stage.is_pointer_button_down_on()) else {
            match self.view.drag.take() {
                Some(Drag::Pan { moved: false, .. }) => (self.view.selection, self.view.found) = (None, None),
                Some(Drag::Measure(_)) => self.view.selection = self.view.selection.filter(|[a, b]| a < b),
                _ => {}
            }
            return;
        };
        let mut drag = self.view.drag.take().or_else(|| {
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
            if strip.contains(from) {
                Some(Drag::Strip)
            } else if !waves.contains(from) {
                None
            } else if ui.input(|i| i.modifiers.shift) {
                self.pause();
                self.view.found = None;
                Some(Drag::Measure(self.snap(&columns(self), from, shown)))
            } else {
                Some(Drag::Pan { from: from.x, end: self.end(), moved: false })
            }
        });
        match &mut drag {
            Some(Drag::Strip) => {
                let share = f64::from((at.x - strip.left()) / strip.width());
                self.look(self.seconds(self.first) + share * self.length() + self.span() / 2.);
            }
            Some(Drag::Measure(from)) => {
                let to = self.snap(&columns(self), at, shown);
                self.view.selection = Some([to.min(*from), to.max(*from)]);
            }
            Some(Drag::Pan { from, end, moved }) => {
                *moved |= (at.x - *from).abs() > 3.;
                if self.view.end.is_none() && at.x <= *from + 3. {
                    // The run goes on under a pointer that rests or pulls further.
                    (*from, *end) = (from.min(at.x), self.end());
                } else if *moved {
                    self.look(*end - f64::from((at.x - *from) / plot.width()) * self.span());
                }
            }
            None => {}
        }
        self.view.drag = drag;
    }

    /// The time at the pointer, or of an edge close to it.
    fn snap(&self, columns: &Columns, at: Pos2, shown: &[usize]) -> u64 {
        let tick = self.tick(columns.time(at.x));
        let lane = ((at.y - self.view.places.top) / self.view.places.lane) as usize;
        // Edges in computer time say nothing about the length of a pulse.
        let digital = |track: &&Track| !self.host && !track.is_analog();
        let Some(track) = shown.get(lane).map(|i| &self.tracks[*i]).filter(digital) else {
            return tick;
        };
        let reach = (7. * f64::from(1. / columns.pixel) * columns.width * self.hz as f64) as u64;
        let i = track.at(tick).unwrap_or(0);
        let edges = [track.edge(i), track.edge(i + 1)].into_iter().flatten();
        edges.filter(|edge| edge.abs_diff(tick) <= reach).min_by_key(|edge| edge.abs_diff(tick)).unwrap_or(tick)
    }

    /// Width of the names, pins and values.
    fn gutter(&self, ui: &Ui, shown: &[usize]) -> f32 {
        let (name, small) = ui.fonts_mut(|f| {
            (f.glyph_width(&FontId::monospace(TEXT), '0'), f.glyph_width(&FontId::monospace(SMALL), '0'))
        });
        let width = |i: &usize| {
            let track = &self.tracks[*i];
            let pin = if track.channel.part.is_empty() { 0 } else { track.channel.pin.len() + 1 };
            let value = if track.is_analog() { 7 } else { 4 };
            name * track.name().chars().count() as f32 + small * (pin + value + 1) as f32 + 24.
        };
        shown.iter().map(width).fold(104., f32::max)
    }

    /// The whole run with the part that the plot shows.
    fn strip(&self, p: &Painter, shown: &[usize], pixels: f32) {
        let strip = self.view.places.strip;
        p.rect_filled(strip, 0., rgb(0x191a1d));
        let first = self.seconds(self.first);
        let columns = Columns::new(strip, first, self.length(), pixels);
        let lanes: Vec<_> = shown.iter().filter(|i| !self.tracks[**i].is_analog()).collect();
        let height = strip.height() / lanes.len().max(1) as f32;
        let mut mesh = Mesh::default();
        for (n, i) in lanes.into_iter().enumerate() {
            let track = &self.tracks[*i];
            let mut shares = vec![0.; columns.count];
            let ends = track.changes.iter().skip(1).map(|change| change.tick).chain([self.now]);
            for (change, end) in track.changes.iter().zip(ends) {
                if track.is_active(change.value) {
                    let [from, to] = [change.tick, end].map(|tick| columns.column(self.seconds(tick)));
                    fill(&mut shares, from, to);
                }
            }
            let top = strip.top() + n as f32 * height;
            let y = Rangef::new(top, top + (height - 1.).max(1. / pixels));
            let color = track.color;
            let color =
                |share| if share > 0. { color.gamma_multiply(0.3 + 0.6 * share) } else { Color32::TRANSPARENT };
            shade(&mut mesh, &columns, 0, &shares, y, color);
        }
        p.add(mesh);
        let end = self.end();
        let from = columns.x(end - self.span()).clamp(strip.left(), strip.right() - 3.);
        let to = columns.x(end).clamp(from + 3., strip.right());
        for rest in [strip.with_max_x(from), strip.with_min_x(to)] {
            p.rect_filled(rest, 0., PAPER.gamma_multiply_u8(0xb0));
        }
        let window = Rect::from_x_y_ranges(from..=to, strip.y_range()).expand2(vec2(0., 2.));
        p.rect_stroke(window, 0., Stroke::new(1_f32, MARK), StrokeKind::Outside);
    }

    /// Round times. Below a tenth of a second they count from a full one.
    fn grid(&self, p: &Painter, columns: &Columns, plot: Rect, note: Option<&Note>) {
        let span = columns.width * columns.count as f64;
        let start = columns.start * columns.width;
        let step = step(span, plot.width() / 72.);
        let x = |n: u64| columns.x(n as f64 * step);
        let mut steps: Vec<_> = ((start.max(0.) / step).ceil() as u64..=((start + span) / step) as u64).collect();
        for n in &steps {
            p.vline(x(*n) + columns.pixel / 2., plot.y_range(), Stroke::new(1_f32, GRID));
        }
        steps.retain(|n| x(*n) >= plot.left() + 14. && x(*n) <= plot.right() - 14.);
        // Without a round one in sight, the first one is the full time.
        let round = steps.iter().any(|n| n.is_multiple_of(10));
        let base = if round { 0 } else { steps.first().map_or(0, |n| n % 10) };
        let covered = note.map(|note| self.label_range(p, plot, note));
        for n in steps {
            if covered.is_some_and(|label| label.expand(30.).contains(x(n))) {
                continue;
            }
            let ahead = (n % 10 + 10 - base) % 10;
            let (label, color) = if step > 0.0999 {
                (clock(n as f64 * step, digits(step)), FAINT)
            } else if ahead == 0 {
                (clock(n as f64 * step, digits(if round { 10. * step } else { step })), MUTED)
            } else {
                (format!("+{}", duration(ahead as f64 * step)), FAINT)
            };
            text(p, pos2(x(n), plot.bottom() + AXIS / 2.), Align2::CENTER_CENTER, &label, SMALL, color);
        }
    }

    fn note(&self, columns: &Columns, pointer: Option<Pos2>) -> Option<Note> {
        let x = |tick: u64| columns.x(self.seconds(tick));
        let (left, right) = (columns.left, columns.place(columns.count as f64));
        if let Some([from, to]) = self.view.selection.filter(|[from, to]| from < to) {
            let seconds = self.seconds(to - from);
            let mut label = duration(seconds);
            if !self.host {
                if seconds < 1e-3 {
                    label += &format!(" · {} cycles", to - from);
                }
                label += &format!(" · {}", frequency(1. / seconds));
            }
            let (from, to) = (x(from), x(to));
            return (from < right && to > left).then(|| Note {
                text: vec![(label, MARK)],
                x: (from.max(left) + to.min(right)) / 2.,
                pulse: None,
            });
        }
        let Some(at) = pointer else {
            let found = self.view.found.filter(|found| (left..=right).contains(&x(*found)))?;
            let label = format!("Paused at {}", clock(self.seconds(found), 3));
            return Some(Note { text: vec![(label, AMBER)], x: x(found), pulse: None });
        };
        let seconds = columns.time(at.x);
        let mut note =
            Note { text: vec![(clock(seconds, digits(columns.width).clamp(2, 7)), INK)], x: at.x, pulse: None };
        let Some(i) = self.view.hot else { return Some(note) };
        let track = &self.tracks[i];
        let pixel = columns.width * self.hz as f64 / f64::from(columns.pixel);
        let nearest = track.near(self.begun(seconds), self.now, pixel);
        note.text.push((format!("   {} ", track.name()), MUTED));
        let label = match nearest.map(|i| (i, track.pulse(i))) {
            None | Some((_, Pulse { value: None, .. })) => "not driven or not recorded".into(),
            Some((_, Pulse { value: Some(mv), .. })) if track.is_analog() => format!("{mv} mV"),
            Some((n, pulse)) => {
                let level = if pulse.value == Some(1) { "HIGH" } else { "LOW" };
                // Computer time says nothing about the length of a pulse.
                if self.host {
                    level.into()
                } else {
                    note.pulse = Some((i, n));
                    match (pulse.from, pulse.to) {
                        (Some(from), Some(to)) => {
                            let every = pulse.period.map(|ticks| self.seconds(ticks)).map_or(String::new(), |s| {
                                format!(" · every {} · {}", duration(s), frequency(1. / s))
                            });
                            format!("{level} {}{every}", duration(self.seconds(to - from)))
                        }
                        (Some(from), None) if n + 1 == track.changes.len() => {
                            let so_far = self.seconds(self.now - from);
                            let so_far = if so_far < 1. { duration(so_far) } else { format!("{so_far:.1} s") };
                            format!("{level} for {so_far} so far")
                        }
                        (None, Some(to)) => format!("{level} until {}", clock(self.seconds(to), 3)),
                        _ => level.into(),
                    }
                }
            }
        };
        note.text.push((label, if note.pulse.is_some() { MARK } else { INK }));
        Some(note)
    }

    fn label_range(&self, p: &Painter, plot: Rect, note: &Note) -> Rangef {
        let letters: usize = note.text.iter().map(|(text, _)| text.chars().count()).sum();
        let letter = p.fonts_mut(|f| f.glyph_width(&FontId::monospace(11.5), '0'));
        let width = letters as f32 * letter + 16.;
        let left = (note.x - width / 2.).min(plot.right() - width).max(plot.left());
        Rangef::new(left, left + width)
    }

    /// The note on the time axis, where it covers no signal.
    fn label(&self, p: &Painter, area: Rect, plot: Rect, note: Note) {
        let mut job = epaint::text::LayoutJob::default();
        for (text, color) in &note.text {
            job.append(text, 0., TextFormat::simple(FontId::monospace(11.5), *color));
        }
        let range = self.label_range(p, plot, &note);
        // A narrow plot lends it the room of the names.
        let left = range.min.min(area.right() - 6. - range.span()).max(area.left() + 6.);
        let rect = Rect::from_min_size(pos2(left, plot.bottom() + 1.), vec2(range.span(), 20.));
        p.rect_filled(rect, 2., PILL);
        let galley = p.layout_job(job);
        p.galley(rect.left_center() + vec2(8., -galley.size().y / 2.), galley, INK);
    }

    fn lanes(
        &mut self,
        ui: &mut Ui,
        shown: &[usize],
        columns: &Columns,
        moment: u64,
        pulse: Option<(usize, usize)>,
        live: bool,
    ) {
        let plot = self.view.places.plot;
        let count = shown.len().max(1) as f32;
        let height = (plot.height() / count).clamp(LANE[0], LANE[1]);
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height * count), Sense::hover());
        (self.view.places.top, self.view.places.lane) = (all.top(), height);
        let hz = self.hz as f64;
        let mut action = None;
        for (n, &i) in shown.iter().enumerate() {
            let lane =
                Rect::from_min_size(pos2(all.left(), all.top() + n as f32 * height), vec2(all.width(), height));
            if self.view.reveal == Some(i) && std::mem::take(&mut self.view.scroll) {
                ui.scroll_to_rect(lane, None);
            }
            if !ui.is_rect_visible(lane) {
                continue;
            }
            let track = &self.tracks[i];
            let color = track.color;
            let head = lane.with_max_x(plot.left() - 4.).with_min_x(lane.left() + 4.).shrink2(vec2(0., 2.));
            let button = ui.interact(head, ui.id().with(("signal", &track.channel.pin)), Sense::click());
            button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, track.name()));
            let p = ui.painter();
            if self.view.hot == Some(i) || self.view.reveal == Some(i) {
                p.rect_filled(lane, 0., Color32::from_white_alpha(8));
            }
            if button.hovered() || button.has_focus() {
                p.rect_filled(head, 2., Color32::from_white_alpha(10));
            }
            if button.has_focus() {
                p.rect_stroke(head, 2., Stroke::new(1.5_f32, MARK), StrokeKind::Inside);
            }
            let middle = lane.center().y;
            let value = track.value(moment);
            let label = match value {
                None => "—".into(),
                Some(mv) if track.is_analog() => format!("{mv} mV"),
                Some(0) => "LOW".into(),
                Some(_) => "HIGH".into(),
            };
            let bright = track.is_analog() || track.is_active(value);
            let end = pos2(plot.left() - 12., middle);
            let used = p.text(
                end,
                Align2::RIGHT_CENTER,
                label,
                FontId::monospace(SMALL),
                if bright { color } else { FAINT },
            );
            let has_part = !track.channel.part.is_empty();
            let pin = if has_part { 7. + 6.7 * track.channel.pin.len() as f32 } else { 0. };
            let room = ((used.left() - 6. - pin - lane.left() - 12.) / 7.6).max(1.) as usize;
            let name = pos2(lane.left() + 12., middle);
            let name =
                p.text(name, Align2::LEFT_CENTER, shorten(track.name(), room), FontId::monospace(TEXT), INK);
            if has_part {
                let at = pos2(name.right() + 7., middle);
                text(p, at, Align2::LEFT_CENTER, &track.channel.pin, SMALL, FAINT);
            }

            let p = p.with_clip_rect(plot.expand2(vec2(1., 0.)).intersect(ui.clip_rect()));
            let gap = (height * 0.2).max(6.);
            let snap = |y: f32| (y / columns.pixel).round() * columns.pixel;
            let y = Rangef::new(snap(lane.top() + gap), snap(lane.bottom() - gap));
            let pen = Pen { mesh: Mesh::default(), track, columns, lane: y, color, hz, now: self.now };
            if track.is_analog() {
                p.extend(pen.analog());
            } else {
                p.add(pen.digital());
            }
            if let Some((_, n)) = pulse.filter(|(signal, _)| *signal == i) {
                let y = lane.bottom() - 2.5;
                let x = |tick: u64| columns.x(self.seconds(tick));
                let next = track.changes.get(n + 1).map_or(self.now, |next| next.tick);
                let stroke = Stroke::new(1.5_f32, MARK);
                p.hline(x(track.changes[n].tick)..=x(next), y, stroke);
                [track.edge(n), track.edge(n + 1)].into_iter().flatten().for_each(|edge| {
                    p.vline(x(edge), Rangef::new(y - 3.5, y + 2.5), stroke);
                });
            }

            let tip = match track.channel.signal {
                Signal::Output(_) => "The sketch drives this pin",
                Signal::Input(_) => "The sketch reads this pin",
                Signal::Analog(_) => "The voltage on this pin, from 0 to 5 V",
            };
            let digital = !track.is_analog();
            menu(&button, RectAlign::BOTTOM_START, 190., |ui| {
                if live && digital {
                    for (label, rise) in [("Pause at next rise", true), ("Pause at next fall", false)] {
                        if row(ui, label, "", INK) {
                            action = Some((i, Some(rise)));
                            ui.close();
                        }
                    }
                }
                if row(ui, "Hide", "", INK) {
                    action = Some((i, None));
                    ui.close();
                }
            });
            button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
        }
        match action {
            Some((i, Some(rise))) => self.wait(i, rise),
            Some((i, None)) => self.set_shown(i, false),
            None => {}
        }
    }

    /// Buttons to the changes before and after the view, in the signal under the pointer.
    fn arrows(&mut self, ui: &Ui, columns: &Columns, plot: Rect) {
        let Some(i) = self.view.hot.filter(|_| self.view.drag.is_none() && self.view.selection.is_none()) else {
            return;
        };
        let track = &self.tracks[i];
        let start = track.changes.partition_point(|c| self.seconds(c.tick) < columns.start * columns.width);
        let end = track.changes.partition_point(|c| self.seconds(c.tick) <= self.end());
        // With many changes on screen the next one is not what matters.
        if track.is_analog() || end - start > 2 {
            return;
        }
        let lane =
            (ui.ctx().pointer_hover_pos().map_or(0., |at| at.y) - self.view.places.top) / self.view.places.lane;
        let middle = self.view.places.top + (lane.floor() + 0.5) * self.view.places.lane;
        for (forward, x, sign) in [(false, plot.left() + 13., -1.), (true, plot.right() - 13., 1.)] {
            if self.beyond(i, forward).is_none() {
                continue;
            }
            let rect = Rect::from_center_size(pos2(x, middle), vec2(20., 22.));
            let button = ui.interact(rect, ui.id().with(("jump", forward)), Sense::click());
            let name = if forward { "Next change" } else { "Previous change" };
            button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
            let fill = if button.hovered() { rgb(0x383a3d) } else { BUTTON };
            let p = ui.painter();
            p.rect(rect, 2., fill, BUTTON_BORDER, StrokeKind::Inside);
            let points = [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)];
            let points = points.map(|d| rect.center() + vec2(d.x * sign, d.y)).to_vec();
            p.add(Shape::line(points, Stroke::new(1.6_f32, INK)));
            if button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name).clicked() {
                self.jump(forward, &[i]);
            }
        }
    }

    /// Something to say about the whole recording.
    fn remark(&self) -> Option<(&'static str, Color32)> {
        if self.host {
            Some(("Changes between samples may be missing", AMBER))
        } else if self.failed {
            Some(("This run ended early", AMBER))
        } else if self.partial {
            Some(("Part of a longer recording", AMBER))
        } else {
            self.replay.then_some(("Recorded check", FAINT))
        }
    }

    fn has_foot(&self) -> bool {
        self.remark().is_some() || self.shown().len() < self.tracks.len()
    }

    /// Names of the signals that are not shown.
    fn foot(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        p.hline(area.x_range(), area.top(), Stroke::new(1_f32, rgb(0x26282b)));
        let middle = area.center().y;
        let letter = ui.fonts_mut(|f| f.glyph_width(&FontId::monospace(SMALL), '0'));
        let mut right = area.right() - RIGHT;
        if let Some((label, color)) = self.remark() {
            let at = pos2(right, middle);
            right = p.text(at, Align2::RIGHT_CENTER, label, FontId::monospace(SMALL), color).left() - 16.;
        }
        let shown = self.shown();
        let rest = (0..self.tracks.len()).filter(|i| !shown.contains(i));
        let (hidden, still): (Vec<_>, Vec<_>) = rest.partition(|i| self.tracks[*i].moved);
        let label = |i: usize| {
            let track = &self.tracks[i];
            let pin = if track.channel.part.is_empty() { "" } else { &track.channel.pin };
            let value = match track.changes.back().and_then(|change| change.value) {
                _ if track.moved => String::new(),
                None => String::new(),
                Some(mv) if track.is_analog() => format!("{mv} mV"),
                Some(value) => if value == 0 { "LOW" } else { "HIGH" }.into(),
            };
            let parts = [pin, &value].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
            (track.name().to_owned(), parts.join(" "))
        };
        let mut x = area.left() + 12.;
        let mut show = None;
        let mut left_over = vec![];
        for (title, signals) in [("No changes", still), ("Hidden", hidden)] {
            if signals.is_empty() {
                continue;
            }
            let more = 6. * letter;
            if !left_over.is_empty() || x + letter * title.len() as f32 + more > right {
                left_over.extend(signals);
                continue;
            }
            x = p.text(pos2(x, middle), Align2::LEFT_CENTER, title, FontId::monospace(SMALL), FAINT).right() + 6.;
            for i in signals {
                let (name, detail) = label(i);
                let letters = name.chars().count() + detail.chars().count() + usize::from(!detail.is_empty());
                let width = letters as f32 * letter + 12.;
                if !left_over.is_empty() || x + width + more > right {
                    left_over.push(i);
                    continue;
                }
                let rect = Rect::from_min_size(pos2(x, middle - 9.), vec2(width, 19.));
                let id = ui.id().with(("not shown", &self.tracks[i].channel.pin));
                let button = ui.interact(rect, id, Sense::click());
                button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, format!("Show {name}")));
                if button.hovered() || button.has_focus() {
                    p.rect(rect, 2., BUTTON, BUTTON_BORDER, StrokeKind::Inside);
                }
                let at = pos2(x + 6., middle);
                let end = p.text(at, Align2::LEFT_CENTER, &name, FontId::monospace(SMALL), MUTED).right();
                text(&p, pos2(end + letter, middle), Align2::LEFT_CENTER, &detail, SMALL, FAINT);
                if button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Show").clicked() {
                    show = Some(i);
                }
                x += width + 2.;
            }
            x += 14.;
        }
        if !left_over.is_empty() {
            let rect = Rect::from_min_size(pos2(x, middle - 9.), vec2(6. * letter, 19.));
            let button = ui.interact(rect, ui.id().with("more signals"), Sense::click());
            let count = format!("+{}", left_over.len());
            button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, format!("{count} signals")));
            if button.hovered() || button.has_focus() {
                p.rect(rect, 2., BUTTON, BUTTON_BORDER, StrokeKind::Inside);
            }
            text(&p, rect.center(), Align2::CENTER_CENTER, &count, SMALL, MUTED);
            menu(&button, RectAlign::TOP_START, 230., |ui| {
                ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                    for i in left_over {
                        let (name, detail) = label(i);
                        if row(ui, &name, &detail, INK) {
                            show = Some(i);
                            ui.close();
                        }
                    }
                });
            });
        }
        if let Some(i) = show {
            self.set_shown(i, true);
            self.view.reveal(i);
        }
    }
}

#[cfg(test)]
mod tests;
