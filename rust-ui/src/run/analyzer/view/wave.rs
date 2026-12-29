//! Time-axis column mapping, formatting helpers and waveform mesh geometry.
use super::*;

/// Four digits, without zeros at the end.
pub(super) fn figure(value: f64) -> String {
    let decimals = (3. - value.abs().max(1e-9).log10().floor()).clamp(0., 4.) as usize;
    let text = format!("{value:.decimals$}");
    if decimals == 0 { text } else { text.trim_end_matches('0').trim_end_matches('.').into() }
}

pub(super) fn duration(seconds: f64) -> String {
    match seconds {
        s if s < 999.95e-6 => format!("{} µs", figure(s * 1e6)),
        s if s < 0.99995 => format!("{} ms", figure(s * 1e3)),
        s => format!("{} s", figure(s)),
    }
}

pub(super) fn frequency(hz: f64) -> String {
    match hz {
        f if f < 999.95 => format!("{} Hz", figure(f)),
        f if f < 999.95e3 => format!("{} kHz", figure(f / 1e3)),
        f => format!("{} MHz", figure(f / 1e6)),
    }
}

/// Pixels of the screen that belong to fixed times. Everything moves in whole pixels, so that pulses
/// keep their width while they move.
pub(super) struct Columns {
    /// The first column, counted from the start of time.
    pub(super) start: f64,
    pub(super) count: usize,
    /// Seconds in a column.
    pub(super) width: f64,
    pub(super) left: f32,
    /// Size of a column in points.
    pub(super) pixel: f32,
}

impl Columns {
    pub(super) fn new(plot: Rect, start: f64, span: f64, pixels_per_point: f32) -> Self {
        let count = (plot.width() * pixels_per_point).round().max(1.);
        let width = span / f64::from(count);
        let start = (start / width).round();
        Self { start, count: count as usize, width, left: plot.left(), pixel: 1. / pixels_per_point }
    }

    /// Columns from the left edge.
    pub(super) fn column(&self, seconds: f64) -> f64 {
        seconds / self.width - self.start
    }

    pub(super) fn place(&self, column: f64) -> f32 {
        self.left + column.floor() as f32 * self.pixel
    }

    pub(super) fn x(&self, seconds: f64) -> f32 {
        self.place(self.column(seconds).clamp(-9e3, self.count as f64 + 9e3))
    }

    pub(super) fn time(&self, x: f32) -> f64 {
        (f64::from((x - self.left) / self.pixel) + self.start) * self.width
    }
}

/// How much of every column these times fill, from 0 to 1.
pub(super) fn fill(shares: &mut [f32], from: f64, to: f64) {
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
pub(super) fn shade(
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
    pub(super) fn is_active(&self, value: Option<u16>) -> bool {
        value.is_some() && value != self.rest
    }

    /// The pulse to read at this moment. One that is hardly visible is also read close to it.
    pub(super) fn near(&self, tick: u64, now: u64, pixel: f64) -> Option<usize> {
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
pub(super) struct Pen<'a> {
    pub(super) mesh: Mesh,
    pub(super) track: &'a Track,
    pub(super) columns: &'a Columns,
    pub(super) lane: Rangef,
    pub(super) color: Color32,
    pub(super) hz: f64,
    pub(super) now: u64,
}

impl Pen<'_> {
    fn column(&self, tick: u64) -> f64 {
        self.columns.column(tick as f64 / self.hz)
    }

    /// Columns where this value begins and ends.
    pub(super) fn ends(&self, i: usize) -> [f64; 2] {
        let next = self.track.changes.get(i + 1).map_or(self.now, |next| next.tick);
        [self.track.changes[i].tick, next].map(|tick| self.column(tick))
    }

    /// Whole pixels for a size in points.
    pub(super) fn size(&self, points: f32) -> f32 {
        (points / self.columns.pixel).round().max(1.) * self.columns.pixel
    }

    pub(super) fn upright(&mut self, column: f64, strength: f32) {
        let x = self.columns.place(column);
        let line = Rect::from_x_y_ranges(x..=x + self.size(1.), self.lane);
        self.mesh.add_colored_rect(line, self.color.gamma_multiply(strength));
    }

    pub(super) fn level(&mut self, i: usize) {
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
    pub(super) fn narrow(&mut self, group: Range<usize>) {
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

    pub(super) fn digital(mut self) -> Mesh {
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
    pub(super) fn analog(&self) -> Vec<Shape> {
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
pub(super) struct Column {
    x: f32,
    first: f32,
    low: f32,
    high: f32,
    last: f32,
}

impl Column {
    pub(super) fn add(&mut self, y: f32) {
        (self.low, self.high, self.last) = (self.low.min(y), self.high.max(y), y);
    }

    pub(super) fn end(self, lines: &mut [Vec<Pos2>]) {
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
pub(super) struct Note {
    pub(super) text: Vec<(String, Color32)>,
    /// Where it belongs.
    pub(super) x: f32,
    /// The signal and its change that began the pulse.
    pub(super) pulse: Option<(usize, usize)>,
}
