use super::*;
use std::collections::BTreeSet;

const LED: usize = 2;

/// Milliseconds of a run: a light that is on for 200 ms twice a second, a button that is pressed
/// after 12 seconds and one that nobody touches.
fn run(times: Range<u64>) -> Capture {
    let channel = |pin: &str, part: &str, signal| Channel { pin: pin.into(), part: part.into(), signal };
    let point = |ms: u64| {
        let light = u128::from(ms % 500 < 200) << 2;
        let button = u128::from(!(12_000..12_300).contains(&ms)) << 6;
        let sample = Sample { ready: true, levels: light | button | 1 << 7, outputs: 1 << 2, adc_mv: None };
        Point { tick: ms * 1000, sample, gap: false }
    };
    Capture {
        channels: vec![
            channel("D6", "btn", Signal::Input(6)),
            channel("D7", "spare", Signal::Input(7)),
            channel("D2", "led", Signal::Output(2)),
        ],
        hz: 1_000_000,
        points: times.step_by(100).map(point).collect(),
        ..Default::default()
    }
}

struct Desk {
    ctx: Context,
    a: Analyzer,
    time: f64,
    live: bool,
}

impl Desk {
    /// 20 seconds of a run that goes on.
    fn new() -> Self {
        let ctx = Context::default();
        crate::theme::setup(&ctx);
        let mut a = Analyzer::default();
        a.append(run(0..20_001));
        let mut desk = Self { ctx, a, time: 0., live: true };
        desk.frame(vec![]);
        desk
    }

    /// Draws a frame and returns its texts with their places.
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Rect)> {
        self.time += 0.05;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 330.))),
            time: Some(self.time),
            modifiers: events.iter().fold(Modifiers::NONE, |old, event| match event {
                Event::PointerButton { modifiers, .. } => *modifiers,
                _ => old,
            }),
            events,
            ..Default::default()
        };
        let out = self.ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let (bar, body) = ui.max_rect().split_top_bottom_at_y(39.);
                self.a.controls(&mut pane(ui, bar, "bar"), self.live);
                self.a.show(&mut pane(ui, body, "body"), self.live);
            });
        });
        let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
            Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        });
        texts.collect()
    }

    fn click(&mut self, text: &str) -> Vec<(String, Rect)> {
        let texts = self.frame(vec![]);
        let place = texts.iter().rfind(|(shown, _)| shown == text);
        let at = place.unwrap_or_else(|| panic!("{text} missing from {texts:?}")).1.center();
        for event in crate::tests::click_events(at) {
            self.frame(vec![event]);
        }
        // Not a double click with the next one.
        self.time += 1.;
        self.frame(vec![])
    }

    /// The pointer over a signal at a time.
    fn at(&self, lane: usize, seconds: f64) -> Pos2 {
        let Places { plot, top, lane: height, .. } = self.a.view.places;
        let share = (seconds - self.a.end() + self.a.span()) / self.a.span();
        pos2(plot.left() + share as f32 * plot.width(), top + (lane as f32 + 0.5) * height)
    }

    fn point(&mut self, lane: usize, seconds: f64) -> String {
        let at = self.at(lane, seconds);
        let texts = self.frame(vec![Event::PointerMoved(at)]);
        let axis = self.a.view.places.plot.bottom();
        let note =
            texts.into_iter().find(|(text, at)| at.top() > axis && at.top() < axis + AXIS && text.len() > 12);
        note.map(|(text, _)| text).unwrap_or_default()
    }

    fn drag(&mut self, from: Pos2, to: Pos2, modifiers: Modifiers) {
        self.frame(vec![Event::PointerMoved(from), press(from, true, modifiers)]);
        self.frame(vec![Event::PointerMoved(to)]);
        self.frame(vec![press(to, false, Modifiers::NONE)]);
        self.time += 1.;
    }
}

fn press(at: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

fn shows(texts: &[(String, Rect)], text: &str) -> bool {
    texts.iter().any(|(shown, _)| shown == text)
}

#[test]
fn lengths_and_rates_have_four_digits() {
    let lengths =
        [(0., "0 µs"), (62.5e-9, "0.0625 µs"), (4e-6, "4 µs"), (1.72e-3, "1.72 ms"), (0.8682, "868.2 ms")];
    for (seconds, text) in lengths.into_iter().chain([(0.99999, "1 s"), (1.955, "1.955 s"), (131.25, "131.2 s")]) {
        assert_eq!(duration(seconds), text);
    }
    for (hz, text) in [(0.5115, "0.5115 Hz"), (490.196, "490.2 Hz"), (62_500., "62.5 kHz"), (8e6, "8 MHz")] {
        assert_eq!(frequency(hz), text);
    }
}

#[test]
fn pulses_keep_their_width_while_they_move() {
    let plot = Rect::from_min_size(pos2(108., 80.), vec2(748., 200.));
    for pixels in [1., 1.25, 2.] {
        let widths = (0..200).map(|n| {
            let columns = Columns::new(plot, 11.3 + f64::from(n) * 0.0137, 10., pixels);
            let [from, to] = [12.018, 12.223].map(|seconds| columns.x(seconds) * pixels);
            // They also start on whole pixels.
            assert!(((from - plot.left() * pixels) - (from - plot.left() * pixels).round()).abs() < 0.01);
            (to - from).round() as i32
        });
        let widths: BTreeSet<_> = widths.collect();
        assert_eq!(widths.len(), 1, "{widths:?} at {pixels}");
    }
}

/// Draws a signal for 100 seconds that are 100 columns, from milliseconds and values.
fn pen<T>(signal: Signal, changes: &[(u64, Option<u16>)], draw: impl FnOnce(Pen) -> T) -> T {
    let mut track = Track::new(Channel { pin: "D3".into(), part: String::new(), signal });
    changes.iter().for_each(|&(tick, value)| {
        track.push(tick, value);
    });
    let columns = Columns::new(Rect::from_min_size(Pos2::ZERO, vec2(100., 20.)), 0., 100., 1.);
    let lane = Rangef::new(0., 20.);
    draw(Pen {
        mesh: Mesh::default(),
        track: &track,
        columns: &columns,
        lane,
        color: TEAL,
        hz: 1000.,
        now: 100_000,
    })
}

/// Rectangles of a signal as left, right and opacity.
fn bars(edges: &[(u64, u16)]) -> Vec<(f32, f32, u8)> {
    let changes: Vec<_> = edges.iter().map(|&(tick, value)| (tick, Some(value))).collect();
    let mesh = pen(Signal::Output(3), &changes, |pen| pen.digital());
    let bars = mesh.vertices.chunks(4).map(|corner| (corner[0].pos.x, corner[3].pos.x, corner[0].color.a()));
    bars.collect()
}

#[test]
fn short_pulses_stay_visible_and_dense_ones_show_how_long_they_are_on() {
    // One pulse of a hundredth of a column.
    let single = bars(&[(0, 0), (50_000, 1), (50_010, 0)]);
    assert!(single.iter().any(|&(left, right, alpha)| (left, right) == (50., 51.) && alpha > 200), "{single:?}");
    // Ten pulses in every column that become longer.
    let mut edges = vec![(0, 0)];
    for n in 100..900 {
        edges.extend([(n * 100, 1), (n * 100 + if n < 500 { 20 } else { 80 }, 0)]);
    }
    let bars = bars(&edges);
    let alpha = |x: f32| bars.iter().rfind(|(left, right, _)| (*left..*right).contains(&x)).unwrap().2;
    assert!(alpha(30.) > 40 && alpha(70.) > 2 * alpha(30.), "{bars:?}");
    assert!(bars.len() < 60, "columns alike are one rectangle: {}", bars.len());
}

#[test]
fn voltages_need_few_points_and_stop_where_nothing_is_known() {
    // 50 values in every column rise from 0 to 5 V. Then a gap, and 2.5 V to the end.
    let mut changes: Vec<_> = (0..2_500).map(|n| (n * 20, Some(n as u16 * 2))).collect();
    changes.extend([(50_000, None), (60_000, Some(2_500))]);
    let lines: Vec<_> = pen(Signal::Analog(0), &changes, |pen| pen.analog())
        .into_iter()
        .map(|shape| match shape {
            Shape::Path(path) => path.points,
            other => panic!("{other:?}"),
        })
        .collect();
    let [rise, steady] = &lines[..] else { panic!("two lines: {lines:?}") };
    assert!(rise.len() <= 4 * 51, "{}", rise.len());
    assert_eq!(rise[0], pos2(0., 20.));
    assert!(rise.last().unwrap().distance(pos2(50., 0.)) < 0.1, "{rise:?}");
    assert!(rise.is_sorted_by(|a, b| a.x <= b.x));
    assert_eq!(steady[..], [pos2(60., 10.), pos2(100., 10.)]);
}

#[test]
fn only_signals_that_changed_take_room() {
    let mut desk = Desk::new();
    let texts = desk.frame(vec![]);
    for text in ["Live", "10 s", "Whole run", "btn", "D6", "HIGH", "led", "D2", "0:12", "No changes", "D7 HIGH"] {
        assert!(shows(&texts, text), "{text} missing from {texts:?}");
    }
    let foot = |texts: &[(String, Rect)], name: &str| {
        texts.iter().find(|(text, _)| text == name).unwrap().1.top() > 330. - FOOT
    };
    assert!(foot(&texts, "spare") && !foot(&texts, "led"));
    let texts = desk.click("spare");
    assert!(!foot(&texts, "spare") && !shows(&texts, "No changes"));
    desk.click("led");
    let texts = desk.click("Hide");
    assert!(shows(&texts, "Hidden") && foot(&texts, "led"), "{texts:?}");
    assert_eq!(desk.a.shown(), [0, 1]);
    desk.click("led");
    assert_eq!(desk.a.shown(), [0, 1, LED]);
}

#[test]
fn pointing_at_a_pulse_tells_its_length_and_rate_on_the_time_axis() {
    let mut desk = Desk::new();
    assert_eq!(desk.point(1, 15.1), "0:15.10   led HIGH 200 ms · every 500 ms · 2 Hz");
    assert_eq!(desk.point(1, 15.4), "0:15.40   led LOW 300 ms · every 500 ms · 2 Hz");
    assert_eq!(desk.point(0, 12.1), "0:12.10   btn LOW 300 ms");
    assert_eq!(desk.point(0, 11.), "0:11.00   btn HIGH until 0:12.000");
    assert_eq!(desk.point(0, 15.), "0:15.00   btn HIGH for 7.7 s so far");
    assert!(desk.a.view.end.is_none(), "reading does not stop the view");
    // An error does not change what happened before it.
    desk.a.failed = true;
    assert_eq!(desk.point(1, 15.1), "0:15.10   led HIGH 200 ms · every 500 ms · 2 Hz");
    assert!(shows(&desk.frame(vec![]), "This run ended early"));
    // There is nothing to read before the start.
    desk.a.restart();
    desk.a.append(run(0..3_001));
    desk.frame(vec![]);
    assert_eq!(desk.point(0, -2.), "");
    assert!(desk.point(0, 0.6).ends_with("   led HIGH 200 ms · every 500 ms · 2 Hz"));
    // The shortest pulse is one tick, and all of it reads as that pulse.
    let mut data = run(3_100..3_101);
    let on = Point { tick: 3_200_000, ..data.points[0] };
    let off = Point { tick: 3_200_001, sample: Sample { levels: on.sample.levels & !4, ..on.sample }, ..on };
    data.points.extend([Point { tick: 3_150_000, ..off }, on, off, Point { tick: 3_200_010, ..off }]);
    desk.a.append(data);
    desk.a.view.span = 20e-6;
    for part in [0.1, 0.9] {
        let note = desk.point(0, 3.2 + part * 1e-6);
        assert!(note.contains("led HIGH 1 µs"), "{note}");
    }
}

#[test]
fn computer_time_never_becomes_the_length_of_a_pulse() {
    let mut desk = Desk::new();
    desk.a.host = true;
    assert_eq!(desk.point(1, 15.1), "0:15.10   led HIGH");
    assert!(shows(&desk.frame(vec![]), "Changes between samples may be missing"));
    // A measurement is not taken from the edges either.
    let (from, to) = (desk.at(1, 14.97), desk.at(1, 15.23));
    desk.drag(from, to, Modifiers::SHIFT);
    let [from, to] = desk.a.view.selection.unwrap();
    assert!((14_960_000..14_980_000).contains(&from) && (15_220_000..15_240_000).contains(&to), "{from} {to}");
    let texts = desk.frame(vec![]);
    assert!(!texts.iter().any(|(text, _)| text.contains("Hz")), "{texts:?}");
}

#[test]
fn looking_back_measuring_and_zooming_work_like_in_the_plotter() {
    let mut desk = Desk::new();
    let (from, to) = (desk.at(1, 14.), desk.at(1, 17.));
    desk.drag(from, to, Modifiers::NONE);
    let end = desk.a.view.end.unwrap();
    assert!((16.9..17.1).contains(&end), "{end}");
    assert!(shows(&desk.frame(vec![]), "Paused"));
    desk.a.append(run(20_100..22_001));
    let before = desk.a.export_job(Export::Csv)().unwrap();
    desk.a.append(run(22_100..24_001));
    assert_eq!(desk.a.view.end, Some(end), "new changes do not move the view");
    assert_eq!(desk.a.export_job(Export::Csv)().unwrap(), before);

    // A measurement sticks to edges close to it.
    let (from, to) = (desk.at(1, 9.98), desk.at(1, 11.22));
    desk.drag(from, to, Modifiers::SHIFT);
    assert_eq!(desk.a.view.selection, Some([10_000_000, 11_200_000]));
    assert!(shows(&desk.frame(vec![]), "1.2 s · 0.8333 Hz"));
    let csv = desk.a.export_job(Export::Csv)().unwrap();
    assert!(csv.contains("ticks 10000000..11200000"), "{csv}");
    assert!(csv.ends_with(
        "\ntick,D6,D2\n10000000,1,1\n10200000,1,0\n10500000,1,1\n10700000,1,0\n11000000,1,1\n11200000,1,0\n"
    ));
    assert!(desk.a.takes_escape());
    desk.frame(vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(desk.a.view.selection.is_none() && !desk.a.takes_escape());

    // Zooming keeps the time under the pointer.
    let at = desk.at(1, 10.);
    let wheel =
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., 100.), modifiers: Modifiers::NONE };
    desk.frame(vec![Event::PointerMoved(at), wheel]);
    (0..20).for_each(|_| drop(desk.frame(vec![])));
    assert!(desk.a.span() < 7. && desk.at(1, 10.).distance(at) < 1., "{} {at:?}", desk.a.span());

    // The strip goes anywhere, but not beyond the run.
    let strip = desk.a.view.places.strip;
    desk.drag(strip.center(), strip.left_center(), Modifiers::NONE);
    assert!((desk.a.end() - desk.a.span()).abs() < 1e-6);
    desk.frame(vec![Event::PointerMoved(at)]);
    desk.frame(vec![press(at, true, Modifiers::NONE)]);
    for pressed in [false, true, false] {
        desk.frame(vec![press(at, pressed, Modifiers::NONE)]);
    }
    assert!(desk.a.view.end.is_none());
    desk.click("Live");
    assert!(desk.a.view.end.is_some());
    desk.click("Paused");
    assert!(desk.a.view.end.is_none());
}

#[test]
fn the_view_goes_live_when_it_gets_to_the_right_edge() {
    let mut desk = Desk::new();
    let lives = |desk: &Desk| desk.a.view.end.is_none();
    // By hand, also while the button stays down and the run goes on.
    desk.a.look(17.);
    let (from, near, edge) = (desk.at(1, 14.), desk.at(1, 12.), desk.at(1, 10.));
    desk.frame(vec![Event::PointerMoved(from), press(from, true, Modifiers::NONE)]);
    desk.frame(vec![Event::PointerMoved(near)]);
    assert!(!lives(&desk));
    desk.frame(vec![Event::PointerMoved(edge)]);
    assert!(lives(&desk));
    desk.a.append(run(20_100..21_001));
    desk.frame(vec![]);
    desk.frame(vec![Event::PointerMoved(edge - vec2(20., 0.))]);
    assert!(lives(&desk));
    // The same drag can go back again, from where the run is now.
    desk.frame(vec![Event::PointerMoved(edge + vec2(30., 0.))]);
    let back = 21. - 50. * desk.a.span() / f64::from(desk.a.view.places.plot.width());
    assert!((desk.a.view.end.unwrap() - back).abs() < 1e-3, "{:?}", desk.a.view.end);
    desk.frame(vec![press(edge, false, Modifiers::NONE)]);
    desk.time += 1.;

    // By zooming out, with a measurement that stays.
    desk.a.look(18.);
    desk.a.view.selection = Some([12_000_000, 12_300_000]);
    desk.a.zoom(1.2, 0.5);
    assert!(!lives(&desk));
    desk.a.zoom(1.5, 0.5);
    assert!(lives(&desk) && desk.a.view.selection.is_some());
    // When everything fits, the pointer does not matter.
    desk.a.look(19.);
    assert!(!lives(&desk));
    desk.a.zoom(9., 1.);
    assert!(lives(&desk));

    // With the keys and the strip.
    desk.a.view.span = 5.;
    for (key, after) in [(Key::F, 1), (Key::ArrowRight, 3)] {
        desk.a.view.whole = false;
        desk.a.look(19.9);
        assert!(!lives(&desk));
        for _ in 0..after {
            desk.frame(vec![Event::PointerMoved(edge), self::key(key, Modifiers::NONE)]);
        }
        assert!(lives(&desk), "{key:?}");
    }
    let strip = desk.a.view.places.strip;
    desk.drag(strip.center(), strip.right_center() - vec2(1., 0.), Modifiers::NONE);
    assert!(lives(&desk));

    // Zooming in on a pause and going to a change do not start it.
    desk.a.pause();
    desk.a.zoom(0.5, 0.5);
    assert!(!lives(&desk));
    desk.a.view.span = 1.;
    desk.a.stay(20.6);
    desk.a.jump(true, &[LED]);
    assert!(!lives(&desk));
}

#[test]
fn the_view_pauses_at_the_next_rise_and_fills_with_what_follows() {
    let mut desk = Desk::new();
    desk.click("led");
    let texts = desk.click("Pause at next rise");
    assert!(shows(&texts, "Waiting for led to rise"), "{texts:?}");
    desk.a.append(run(20_100..20_401));
    assert!(desk.a.view.waiting.is_some(), "a fall is not a rise");
    desk.a.append(run(20_500..20_601));
    let end = desk.a.view.end;
    assert!(desk.a.view.waiting.is_none() && end.is_some_and(|end| end > 21.), "{end:?}");
    desk.a.append(run(20_700..30_001));
    assert_eq!(desk.a.view.end, end);
    let texts = desk.frame(vec![Event::PointerGone]);
    assert!(shows(&texts, "Paused") && shows(&texts, "Paused at 0:20.500"), "{texts:?}");

    // The end of the run also ends the waiting.
    desk.click("led");
    desk.click("Pause at next fall");
    assert_eq!(desk.a.view.waiting, Some((LED, false)));
    desk.live = false;
    desk.frame(vec![]);
    assert!(desk.a.view.waiting.is_none());
    assert!(!shows(&desk.click("led"), "Pause at next rise"));
}

#[test]
fn a_finished_run_is_stopped_wherever_the_view_is() {
    let mut desk = Desk::new();
    desk.live = false;
    let texts = desk.click("Stopped");
    assert!(shows(&texts, "Stopped") && !shows(&texts, "Live"), "{texts:?}");
    assert!(desk.a.view.end.is_none(), "there is nothing to pause");
    let (from, to) = (desk.at(1, 14.), desk.at(1, 17.));
    desk.drag(from, to, Modifiers::NONE);
    assert!(desk.a.view.end.is_some() && !shows(&desk.frame(vec![]), "Paused"));
    desk.click("Stopped");
    assert!(desk.a.view.end.is_none(), "back at the end");
}

#[test]
fn a_paused_view_stays_in_the_recording() {
    let mut desk = Desk::new();
    desk.a.look(16.);
    desk.a.append(run(20_100..60_001));
    let edges = |a: &Analyzer, times: Range<u64>| {
        let track = &a.tracks[LED];
        (0..track.changes.len()).filter_map(|i| track.edge(i)).filter(|edge| times.contains(edge)).count()
    };
    let view = 6_000_000..16_000_001;
    let before = edges(&desk.a, view.clone());
    assert_eq!(before, 41);
    desk.a.trim(60);
    assert_eq!(edges(&desk.a, view.clone()), before);
    // Also the pulses at both ends are complete.
    assert_eq!(edges(&desk.a, 0..6_000_000), 1);
    assert_eq!(edges(&desk.a, 16_000_001..17_000_000), 2);
    assert!(edges(&desk.a, 17_000_000..60_000_001) < 20);
    let led = &desk.a.tracks[LED];
    assert_eq!((led.value(18_000_000), led.value(60_000_000)), (None, Some(1)));
    // Live again, only the newest count. The same goes for a view that is too much by itself.
    let full = |desk: &Desk| desk.a.tracks.iter().map(|track| track.changes.len()).sum::<usize>();
    desk.a.trim(30);
    assert!(full(&desk) <= 30 && edges(&desk.a, view) > 0);
    desk.a.follow();
    desk.a.trim(10);
    assert!(full(&desk) <= 10);
    assert_eq!(desk.a.tracks[LED].value(60_000_000), Some(1));
}

#[test]
fn the_second_click_on_a_button_that_went_away_does_not_reach_the_plot() {
    let mut desk = Desk::new();
    desk.a.set_shown(1, true);
    desk.a.look(16.);
    let texts = desk.frame(vec![]);
    let name = texts.iter().find(|(text, _)| text == "spare").unwrap().1.center();
    desk.a.set_shown(1, false);
    let texts = desk.frame(vec![]);
    let below = texts.iter().find(|(text, _)| text == "spare").unwrap().1.center();
    assert!(below.y > name.y);
    let twice = |desk: &mut Desk, at: Pos2| {
        desk.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false, true, false] {
            desk.frame(vec![press(at, pressed, Modifiers::NONE)]);
        }
    };
    twice(&mut desk, below);
    assert!(desk.a.shown().contains(&1) && desk.a.view.end == Some(16.));
    desk.time += 1.;
    let plot = desk.at(1, 10.);
    twice(&mut desk, plot);
    assert!(desk.a.view.end.is_none());
}

#[test]
fn one_label_on_the_time_axis_is_always_a_full_time() {
    let mut desk = Desk::new();
    for (span, end) in [(0.35, 12.345), (0.02, 12.3459), (0.0005, 7.12347), (0.35, 12.02), (3., 9.)] {
        desk.a.view.span = span;
        desk.a.look(end);
        let axis = desk.a.view.places.plot.bottom();
        let texts = desk.frame(vec![Event::PointerGone]);
        let labels: Vec<_> = texts.iter().filter(|(_, at)| (axis..axis + AXIS).contains(&at.top())).collect();
        assert!(labels.len() > 3 && labels.iter().any(|(text, _)| text.contains(':')), "{span}: {labels:?}");
        assert!(labels.windows(2).all(|pair| pair[0].1.right() + 4. < pair[1].1.left()), "{span}: {labels:?}");
    }
}

#[test]
fn shift_and_arrows_go_from_change_to_change() {
    let mut desk = Desk::new();
    desk.a.view.span = 0.2;
    desk.point(0, 19.95);
    // The button was pressed long before the light changed.
    let jump = |desk: &mut Desk, key| {
        desk.frame(vec![self::key(key, Modifiers::SHIFT)]);
        let (from, to) = desk.a.range();
        let button = &desk.a.tracks[0];
        (0..button.changes.len())
            .filter_map(|i| button.edge(i))
            .filter(|edge| (from..=to).contains(edge))
            .collect()
    };
    let released: Vec<u64> = jump(&mut desk, Key::ArrowLeft);
    assert_eq!(released, [12_300_000]);
    let pressed: Vec<u64> = jump(&mut desk, Key::ArrowLeft);
    assert_eq!(pressed, [12_000_000]);
    let end = desk.a.view.end;
    let nothing_before: Vec<u64> = jump(&mut desk, Key::ArrowLeft);
    assert_eq!((nothing_before, desk.a.view.end), (pressed, end));
}

#[test]
fn a_new_run_keeps_the_time_across_the_plot() {
    let mut desk = Desk::new();
    desk.click("10 s");
    desk.click("100 ms");
    assert_eq!(desk.a.span(), 0.1);
    desk.a.wait(LED, true);
    desk.a.restart();
    let texts = desk.frame(vec![]);
    assert!(shows(&texts, "Waiting for signals"), "{texts:?}");
    desk.a.append(run(0..1_001));
    assert!(shows(&desk.frame(vec![]), "100 ms"));
    assert!(desk.a.view.waiting.is_none());
}
