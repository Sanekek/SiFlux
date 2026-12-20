use super::*;

fn snap(points: &[Point], signal: Signal, tick: u64, tolerance: u64) -> u64 {
    let start = points.partition_point(|p| p.tick < tick.saturating_sub(tolerance)).saturating_sub(1);
    let end = points.partition_point(|p| p.tick <= tick.saturating_add(tolerance));
    points[start..end]
        .windows(2)
        .filter(|w| edge(signal, &w[0], &w[1], true) || edge(signal, &w[0], &w[1], false))
        .map(|w| w[1].tick)
        .min_by_key(|t| t.abs_diff(tick))
        .unwrap_or(tick)
}

// Points are append-only within one Analyzer. Reuse only the immutable
// trace geometry. Cursors, hover values and the grid stay interactive.
pub(super) struct Wave {
    key: (Signal, Rect, u64, u64, usize),
    shapes: Vec<Shape>,
}

impl Analyzer {
    pub(super) fn plot(&mut self, ui: &mut Ui, lo: u64, hi: u64, from: usize, end: usize) {
        let hz = self.data.hz;
        let width = (ui.available_width() - 12.).max(180.);
        let (axis, _) = ui.allocate_exact_size(vec2(width, 19.), Sense::hover());
        let left = axis.left() + 85.;
        // Keep both endpoint strokes inside the clip even when a trigger
        // lands on the final published tick.
        let origin = left + 2.;
        let span = axis.right() - origin - 2.;
        let dx = span / (hi - lo) as f32;
        let x = |t: u64| origin + dx * t.saturating_sub(lo) as f32;
        let tick = |p: f32| lo + (((p - origin) / dx).round() as u64).min(hi - lo);
        text(
            ui.painter(),
            axis.left_center(),
            Align2::LEFT_CENTER,
            if self.replay {
                "REPLAY"
            } else if self.data.host {
                "HOST"
            } else {
                "VIRTUAL"
            },
            11.,
            MUTED,
        );
        let fine = (hi - lo) < hz / 1000;
        let divisions = (((width - 85.) / 130.) as u64).clamp(1, 10).min(hi - lo);
        for i in 0..=divisions {
            let t = lo + (hi - lo) * i / divisions;
            let align = if i == 0 {
                Align2::LEFT_CENTER
            } else if i == divisions {
                Align2::RIGHT_CENTER
            } else {
                Align2::CENTER_CENTER
            };
            let seconds = t as f64 / hz as f64;
            let label = if fine {
                format!("#{t}")
            } else if hi - lo >= hz / 2 {
                format!("{seconds:.3} s")
            } else {
                format!("{:.3} ms", seconds * 1000.)
            };
            text(ui.painter(), pos2(x(t), axis.center().y), align, &label, 11., MUTED);
        }
        let mut zoom = None;
        let mut pan = 0.;
        let count = self.count();
        let points = &self.data.points[..count];
        let lane_h = ((ui.available_height() / self.lanes.len() as f32) - 2.).clamp(36., 78.);
        let crosshair = ui.input(|input| input.pointer.hover_pos()).filter(|pos| {
            pos.x >= left
                && pos.x <= axis.right()
                && ui.available_rect_before_wrap().contains(*pos)
                && pos.y <= ui.cursor().top() + (lane_h + 1.) * self.lanes.len() as f32
        });
        ScrollArea::vertical().id_salt("waves").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            for (lane, &i) in self.lanes.iter().enumerate() {
                let (pin, s) = &self.data.channels[i];
                let (r, response) = ui.allocate_exact_size(vec2(width, lane_h), Sense::click_and_drag());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let (head, plot) = r.split_left_right_at_x(left);
                let analog = matches!(s, Signal::Analog(_));
                let color = if analog { BLUE } else { TEAL };
                let p = ui.painter();
                p.rect_filled(head, 2., if self.focus == i { rgb(0x26323d) } else { PANEL });
                text(p, head.left_center() + vec2(5., -7.), Align2::LEFT_CENTER, pin, 13., color);
                let hover = response.hover_pos().filter(|p| plot.contains(*p));
                let at = crosshair.map_or(hi, |p| tick(p.x));
                let index = points[..end].partition_point(|p| p.tick <= at);
                let reading = index.checked_sub(1).and_then(|j| {
                    if at > points[j].tick && points.get(index).is_some_and(|p| p.gap) {
                        None
                    } else {
                        value(*s, &points[j])
                    }
                });
                let label = match reading {
                    None => "—".into(),
                    Some(mv) if analog => format!("{mv} mV"),
                    Some(0) => "LOW".into(),
                    _ => "HIGH".into(),
                };
                text(p, head.left_center() + vec2(5., 8.), Align2::LEFT_CENTER, &label, 11., INK);
                let p = p.with_clip_rect(plot.intersect(ui.clip_rect()));
                p.rect_filled(plot, 0., PAPER);
                for k in 0..divisions {
                    p.vline(x(lo + (hi - lo) * k / divisions), plot.y_range(), SEP);
                }
                let key = (*s, plot, lo, hi, count);
                let cache = &mut self.waves[lane];
                if let Some(wave) = cache.as_ref().filter(|w| w.key == key) {
                    p.extend(wave.shapes.iter().cloned());
                } else {
                    let mut shapes = Vec::new();
                    let y = |v: u16| {
                        plot.bottom()
                            - 7.
                            - (plot.height() - 14.) * (v as f32 / if analog { 5000. } else { 1. }).clamp(0., 1.)
                    };
                    // Compress dense transitions into pixel envelopes without losing short pulses.
                    let mut last = None;
                    let mut min = f32::INFINITY;
                    let mut max = f32::NEG_INFINITY;
                    let mut path = Vec::new();
                    for pt in &points[from..end] {
                        let col = x(pt.tick).round();
                        let level = value(*s, pt).map(y);
                        if let Some((px, py)) = last
                            && (px != col || pt.gap || level.is_none())
                        {
                            if min < max {
                                shapes.push(Shape::vline(px, min..=max, Stroke::new(1_f32, color)));
                            }
                            min = f32::INFINITY;
                            max = f32::NEG_INFINITY;
                            if !pt.gap {
                                path.push(pos2(col, py));
                            }
                        }
                        if pt.gap || level.is_none() {
                            if path.len() > 1 {
                                shapes.push(Shape::line(std::mem::take(&mut path), Stroke::new(1.5_f32, color)));
                            }
                            path.clear();
                            if pt.gap {
                                shapes.push(Shape::vline(col, plot.y_range(), Stroke::new(1_f32, AMBER)));
                            }
                            last = None;
                        }
                        if let Some(v) = level {
                            min = min.min(v);
                            max = max.max(v);
                            if last.is_some_and(|(px, _)| px == col) {
                                path.pop();
                            }
                            path.push(pos2(col, v));
                            last = Some((col, v));
                        }
                    }
                    if let Some((px, py)) = last {
                        if min < max {
                            shapes.push(Shape::vline(px, min..=max, Stroke::new(1_f32, color)));
                        }
                        if !points.get(end).is_some_and(|p| p.gap) {
                            path.push(pos2(x(hi), py));
                        }
                        if path.len() > 1 {
                            shapes.push(Shape::line(path, Stroke::new(1.5_f32, color)));
                        }
                    }
                    if end - from > 4096 && shapes.len() <= 8192 {
                        p.extend(shapes.iter().cloned());
                        *cache = Some(Wave { key, shapes });
                    } else {
                        *cache = None;
                        p.extend(shapes);
                    }
                }
                for (n, t) in self.cursors.iter().enumerate() {
                    if let Some(t) = t
                        && (lo..=hi).contains(t)
                    {
                        let tint = if n == 0 { AMBER } else { BLUE };
                        p.vline(x(*t), plot.y_range(), Stroke::new(1_f32, tint));
                        let right = x(*t) > plot.right() - 16.;
                        text(
                            &p,
                            pos2(x(*t) + if right { -3. } else { 3. }, plot.top()),
                            if right { Align2::RIGHT_TOP } else { Align2::LEFT_TOP },
                            if n == 0 { "A" } else { "B" },
                            11.,
                            tint,
                        );
                    }
                }
                if response.clicked() {
                    if self.focus != i {
                        self.hit = None;
                        self.trigger = None;
                    }
                    self.focus = i;
                    if let Some(pos) = hover {
                        let mut t = tick(pos.x);
                        if !analog && !ui.input(|input| input.modifiers.shift) {
                            t = snap(&points[from..end], *s, t, (5. / dx) as u64);
                        }
                        self.cursors[self.next] = Some(t);
                        self.next ^= 1;
                        self.hold = Some(count);
                        self.trigger = None;
                    }
                }
                if response.dragged() {
                    pan = -response.drag_delta().x / span;
                }
                if let Some(pos) = crosshair {
                    p.vline(pos.x, plot.y_range(), Stroke::new(1_f32, MUTED));
                }
                if let Some(pos) = hover {
                    let wheel = ui.input_mut(|inp| {
                        inp.smooth_scroll_delta.y = 0.;
                        inp.raw_scroll_delta.y
                    });
                    if wheel != 0. {
                        zoom = Some((
                            if wheel > 0. { 0.65 } else { 1.55 },
                            ((pos.x - origin) / span).clamp(0., 1.) as f64,
                        ));
                    }
                    response.on_hover_text(format!("{pin}  {label}\n{} · tick {at}", time(at, hz)));
                }
            }
        });
        if let Some((scale, ratio)) = zoom {
            self.zoom(scale, ratio);
        }
        if pan != 0. {
            self.pan(f64::from(pan));
        }
    }
}

#[test]
fn dense_geometry_tracks_window_lane_and_published_count() {
    let mut a = Analyzer::default();
    let point = |tick: u64| Point {
        tick,
        gap: false,
        sample: Sample { ready: true, outputs: 4, levels: (tick & 1) as u128 * 4, adc_mv: Some([1000; 16]) },
    };
    a.append(Capture {
        channels: vec![("D2".into(), Signal::Output(2)), ("A0".into(), Signal::Analog(0))],
        hz: 16_000_000,
        points: (0..10000).map(point).collect(),
        ..Default::default()
    });
    let ctx = Context::default();
    let render = |a: &mut Analyzer| {
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| a.show(ui, false));
        });
        a.waves[0].as_ref().unwrap().key
    };
    let first = render(&mut a);
    assert_eq!(render(&mut a), first);
    a.zoom(0.5, 0.);
    let zoomed = render(&mut a);
    assert!(zoomed.3 < first.3);
    a.pan(1.);
    assert!(render(&mut a).2 > zoomed.2);
    a.lanes.swap(0, 1);
    assert_eq!(render(&mut a).0, Signal::Analog(0));
    a.append(Capture { points: vec![point(10000)], ..Default::default() });
    assert_eq!(render(&mut a).4, 10000);
    a.resume();
    assert_eq!(render(&mut a).4, 10001);
}
