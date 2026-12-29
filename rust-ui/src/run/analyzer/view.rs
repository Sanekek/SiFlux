//! What the person sees and does: signals below each other on one time axis, a strip with the whole
//! run above them, looking back, zooming and measuring. It works like the plotter.
//!
//! Submodules: `wave` (time-axis math and mesh geometry) and `paint` (strip, lanes and footer).
mod paint;
mod wave;
use super::*;
use crate::run::{axis::*, controls::*};
use wave::*;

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
}

#[cfg(test)]
mod tests;
