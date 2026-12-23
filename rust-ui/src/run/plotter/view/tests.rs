use super::*;
use std::time::Instant;

/// Draws a frame and returns its texts with their places.
fn frame(ctx: &Context, plotter: &mut Plotter, time: f64, events: Vec<Event>) -> Vec<(String, Rect)> {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 330.))),
        time: Some(time),
        modifiers: events.iter().fold(Modifiers::NONE, |old, event| match event {
            Event::PointerButton { modifiers, .. } => *modifiers,
            _ => old,
        }),
        events,
        ..Default::default()
    };
    let out = ctx.run(input, |ctx| {
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let (bar, body) = ui.max_rect().split_top_bottom_at_y(39.);
            plotter.controls(&mut pane(ui, bar, "bar"), true);
            plotter.show(&mut pane(ui, body, "body"), false);
        });
    });
    let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
        Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
        _ => None,
    });
    texts.collect()
}

fn press(at: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }
}

fn key(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

/// 20 seconds of a sine, a step and text, with a context that shows them.
fn desk() -> (Context, Plotter) {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut plotter = Plotter::default();
    for n in 0..=1000 {
        let at = f64::from(n) / 50.;
        plotter.line(&format!("wave:{:.2},level:{}", at.sin(), n / 500 * 40), at);
    }
    plotter.line("done", 20.);
    frame(&ctx, &mut plotter, 0., vec![]);
    (ctx, plotter)
}

fn shows(texts: &[(String, Rect)], text: &str) -> bool {
    texts.iter().any(|(shown, _)| shown == text)
}

#[test]
fn names_and_live_values_sit_at_the_curve_ends() {
    let (ctx, mut plotter) = desk();
    let texts = frame(&ctx, &mut plotter, 1., vec![]);
    for text in ["Live", "10 s", "Lanes", "wave", "0.91", "level", "80", "0:12", "0:18"] {
        assert!(shows(&texts, text), "{text} missing from {texts:?}");
    }
    let place = |name: &str| texts.iter().find(|(text, _)| text == name).unwrap().1.center();
    assert!(place("level").y < place("wave").y && place("wave").x > 900. - RIGHT);
    // One click hides a curve, another shows it again.
    let mut click = |at: Pos2, time: f64| {
        for (n, event) in crate::tests::click_events(at).into_iter().enumerate() {
            frame(&ctx, &mut plotter, time + n as f64 * 0.1, vec![event]);
        }
        frame(&ctx, &mut plotter, time + 0.9, vec![Event::PointerGone])
    };
    let texts = click(place("level"), 2.);
    assert!(!shows(&texts, "80"));
    let at = texts.iter().find(|(text, _)| text == "level").unwrap().1.center();
    assert!(shows(&click(at, 3.), "80"));
    assert!(plotter.hidden.is_empty());
}

#[test]
fn the_pointer_reads_drags_measures_and_zooms() {
    let (ctx, mut plotter) = desk();
    let (at, later) = (pos2(200., 150.), pos2(400., 150.));
    // Reading does not stop the plot.
    let texts = frame(&ctx, &mut plotter, 1., vec![Event::PointerMoved(at)]);
    assert!(shows(&texts, "0:12.14") && plotter.view.end.is_none(), "{texts:?}");
    // Looking back.
    frame(&ctx, &mut plotter, 1.1, vec![press(at, true, Modifiers::NONE)]);
    frame(&ctx, &mut plotter, 1.2, vec![Event::PointerMoved(later)]);
    frame(&ctx, &mut plotter, 1.3, vec![press(later, false, Modifiers::NONE)]);
    let end = plotter.view.end.unwrap();
    assert!((17.1..17.3).contains(&end), "{end}");
    assert!(shows(&frame(&ctx, &mut plotter, 1.4, vec![]), "Paused"));
    // New numbers do not move it.
    plotter.line("wave:5", 25.);
    frame(&ctx, &mut plotter, 1.5, vec![]);
    assert_eq!(plotter.view.end, Some(end));
    // Measuring.
    frame(&ctx, &mut plotter, 2.5, vec![Event::PointerMoved(at), press(at, true, Modifiers::SHIFT)]);
    frame(&ctx, &mut plotter, 2.6, vec![Event::PointerMoved(later)]);
    let texts = frame(&ctx, &mut plotter, 2.7, vec![press(later, false, Modifiers::NONE)]);
    assert!(shows(&texts, "2.78 s · 0.36 Hz"), "{texts:?}");
    assert!(texts.iter().any(|(text, _)| text.starts_with('+') || text.starts_with('−')), "{texts:?}");
    assert!(plotter.takes_escape());
    frame(&ctx, &mut plotter, 2.8, vec![key(Key::Escape)]);
    assert!(plotter.view.selection.is_none() && !plotter.takes_escape());
    // Zooming keeps the time under the pointer.
    let under = |p: &Plotter| {
        let share = f64::from((later.x - 46.) / (900. - 46. - RIGHT));
        p.view.end.unwrap() - p.view.span * (1. - share)
    };
    let before = under(&plotter);
    let wheel =
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., 100.), modifiers: Modifiers::NONE };
    frame(&ctx, &mut plotter, 2.9, vec![wheel]);
    for n in 0..20 {
        frame(&ctx, &mut plotter, 3. + f64::from(n) / 60., vec![]);
    }
    assert!(plotter.view.span < 7. && (under(&plotter) - before).abs() < 1e-6, "{}", plotter.view.span);
    // Back to live.
    for (n, pressed) in [true, false, true, false].into_iter().enumerate() {
        frame(&ctx, &mut plotter, 5. + n as f64 * 0.05, vec![press(later, pressed, Modifiers::NONE)]);
    }
    assert!(plotter.view.end.is_none());
}

#[test]
fn a_sent_message_marks_when_the_sketch_got_it() {
    let (ctx, mut plotter) = desk();
    plotter.sent("light=\u{b5}5\r\n".as_bytes());
    // The next line brings the time.
    assert!(plotter.notes.iter().all(|note| !note.sent));
    plotter.line("ok", 20.);
    plotter.sent(b"\n");
    plotter.line("wave:1", 21.);
    let sent: Vec<_> = plotter.notes.iter().filter(|n| n.sent).map(|n| (n.at, n.text.as_str())).collect();
    assert_eq!(sent, [(20., "Sent light=\u{b5}5"), (21., "Sent an empty line")]);
    frame(&ctx, &mut plotter, 1., vec![]);
    // The message and its answer show together.
    let plot = plotter.view.plot;
    let at = pos2(plot.left() + plot.width() * 0.9, 150.);
    let texts = frame(&ctx, &mut plotter, 1.1, vec![Event::PointerMoved(at)]);
    assert!(shows(&texts, "done · Sent light=\u{b5}5 · ok"), "{texts:?}");
    plotter.sent(b"late");
    plotter.restart();
    plotter.line("wave:1", 0.);
    assert!(plotter.notes.is_empty());
}

#[test]
fn the_scale_only_grows_until_it_is_fitted_or_locked() {
    let (ctx, mut plotter) = desk();
    let scale = |p: &Plotter| p.view.scales[0].unwrap();
    let before = scale(&plotter);
    plotter.line("wave:500", 20.1);
    frame(&ctx, &mut plotter, 1., vec![]);
    let grown = scale(&plotter);
    assert!(grown[1] > 500. && grown[0] <= before[0]);
    for n in 0..1000 {
        plotter.line("wave:1,level:2", 21. + f64::from(n) / 50.);
    }
    frame(&ctx, &mut plotter, 2., vec![]);
    assert_eq!(scale(&plotter), grown);
    frame(&ctx, &mut plotter, 3., vec![Event::PointerMoved(pos2(300., 150.)), key(Key::F)]);
    assert!(scale(&plotter)[1] < 3.);
    let numbers = pos2(20., 150.);
    frame(&ctx, &mut plotter, 4., vec![Event::PointerMoved(numbers)]);
    frame(&ctx, &mut plotter, 4.1, vec![press(numbers, true, Modifiers::NONE)]);
    frame(&ctx, &mut plotter, 4.2, vec![Event::PointerMoved(numbers + vec2(0., 60.))]);
    let texts = frame(&ctx, &mut plotter, 4.3, vec![press(numbers + vec2(0., 60.), false, Modifiers::NONE)]);
    let button = texts.iter().find(|(text, _)| text == "Scale locked ×").expect("a locked scale").1.center();
    let lock = plotter.view.lock.unwrap();
    plotter.line("wave:900", 42.);
    frame(&ctx, &mut plotter, 5., vec![]);
    assert_eq!(plotter.view.shown[0].scale, lock);
    for (n, event) in crate::tests::click_events(button).into_iter().enumerate() {
        frame(&ctx, &mut plotter, 6. + n as f64 * 0.1, vec![event]);
    }
    assert!(plotter.view.lock.is_none());
}

#[test]
fn keys_pause_and_lanes_give_each_value_its_scale() {
    let (ctx, mut plotter) = desk();
    plotter.focus();
    frame(&ctx, &mut plotter, 1., vec![]);
    frame(&ctx, &mut plotter, 2., vec![key(Key::Space)]);
    assert_eq!(plotter.view.end, Some(20.));
    frame(&ctx, &mut plotter, 3., vec![key(Key::ArrowLeft)]);
    assert_eq!(plotter.view.end, Some(19.));
    frame(&ctx, &mut plotter, 4., vec![key(Key::End)]);
    assert!(plotter.view.end.is_none());
    let texts = frame(&ctx, &mut plotter, 5., vec![key(Key::L)]);
    assert!(shows(&texts, "-1.00 to 1.00") && shows(&texts, "40 to 80"), "{texts:?}");
    assert_eq!(plotter.view.scales.len(), 2);
    plotter.restart();
    assert!(plotter.view.lanes && plotter.view.scales.is_empty());
}

#[test]
fn crowded_names_stay_apart_and_inside() {
    let (ctx, mut plotter) = desk();
    for n in 0..8 {
        plotter.line(&format!("a very long name {n}:0.{n}"), 20.1);
    }
    for lanes in [false, true] {
        plotter.view.lanes = lanes;
        let texts = frame(&ctx, &mut plotter, 1., vec![]);
        let mut rows: Vec<Rect> = texts.iter().filter(|(t, _)| t.starts_with("a very")).map(|t| t.1).collect();
        assert_eq!(rows.len(), 6);
        assert!(shows(&texts, "Only the first 8 values are drawn"));
        rows.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert!(rows.is_sorted_by(|a, b| b.top() - a.top() > 14.), "{rows:?}");
        assert!(rows[0].top() >= 39. && rows[5].bottom() <= 330.);
    }
}

#[test]
fn short_peaks_survive_many_samples() {
    let sample = |at: f64, a: f64, b: f64| {
        let mut values = [ABSENT; MAX_CURVES];
        (values[0], values[1]) = (a, b);
        Sample { at, values }
    };
    let many: Vec<_> =
        (0..100_000).map(|n| sample(f64::from(n) / 1e4, if n == 54_321 { 9. } else { 0. }, 1.)).collect();
    let curves = paths(many.iter(), &[0, 1], 0.01);
    assert!(curves[0].len() == 1 && curves[0][0].len() < 2_010);
    assert!(curves[0][0].iter().any(|(_, value)| *value == 9.));
    assert_eq!(extent(curves[1][0].iter().map(|(_, value)| *value)), Some([1., 1.]));
    let gap = [sample(0., 1., 5.), sample(1., BREAK, ABSENT), sample(3., 2., ABSENT), sample(4., 3., 6.)];
    assert_eq!(
        paths(gap.iter(), &[0, 1], 0.1),
        [vec![vec![(0., 1.)], vec![(3., 2.), (4., 3.)]], vec![vec![(0., 5.), (4., 6.)]]]
    );
}

#[test]
#[ignore = "benchmark: release mode"]
fn plot_benchmark() {
    let (ctx, mut plotter) = desk();
    for n in 0..MAX_SAMPLES {
        let at = 21. + n as f64 / 3000.;
        let line = (0..8).map(|c| format!("c{c}:{:.3}", (at * f64::from(c)).sin())).collect::<Vec<_>>();
        plotter.line(&line.join(","), at);
    }
    plotter.view.span = 60.;
    let mut times = vec![];
    for n in 0..60 {
        let start = Instant::now();
        frame(&ctx, &mut plotter, f64::from(n) / 60., vec![Event::PointerMoved(pos2(300. + n as f32, 150.))]);
        times.push(start.elapsed().as_micros());
    }
    times.sort_unstable();
    eprintln!("{} samples of 8 curves: median {} µs, p95 {} µs", plotter.samples.len(), times[30], times[57]);
}
