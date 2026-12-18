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

impl Analyzer {
    pub(super) fn plot(&mut self, ui: &mut Ui, lo: u64, hi: u64, from: usize, end: usize) {
        let hz = self.data.hz;
        let width = (ui.available_width() - 12.).max(180.);
        let (axis, _) = ui.allocate_exact_size(vec2(width, 19.), Sense::hover());
        let left = axis.left() + 85.;
        let dx = (axis.right() - left) / (hi - lo) as f32;
        let x = |t: u64| left + dx * t.saturating_sub(lo) as f32;
        let tick = |p: f32| lo + (((p - left) / dx).round() as u64).min(hi - lo);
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
            let label = if fine { format!("#{t}") } else { time(t, hz) };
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
            for &i in &self.lanes {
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
                            p.vline(px, min..=max, Stroke::new(1_f32, color));
                        }
                        min = f32::INFINITY;
                        max = f32::NEG_INFINITY;
                        if !pt.gap {
                            path.push(pos2(col, py));
                        }
                    }
                    if pt.gap || level.is_none() {
                        if path.len() > 1 {
                            p.add(Shape::line(std::mem::take(&mut path), Stroke::new(1.5_f32, color)));
                        }
                        path.clear();
                        if pt.gap {
                            p.vline(col, plot.y_range(), Stroke::new(1_f32, AMBER));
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
                        p.vline(px, min..=max, Stroke::new(1_f32, color));
                    }
                    if !points.get(end).is_some_and(|p| p.gap) {
                        path.push(pos2(plot.right(), py));
                    }
                    if path.len() > 1 {
                        p.add(Shape::line(path, Stroke::new(1.5_f32, color)));
                    }
                }
                for (n, t) in self.cursors.iter().enumerate() {
                    if let Some(t) = t
                        && (lo..=hi).contains(t)
                    {
                        let tint = if n == 0 { AMBER } else { BLUE };
                        p.vline(x(*t), plot.y_range(), Stroke::new(1_f32, tint));
                        text(
                            &p,
                            pos2(x(*t) + 3., plot.top()),
                            Align2::LEFT_TOP,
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
                    pan = -response.drag_delta().x / plot.width();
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
                        zoom =
                            Some((if wheel > 0. { 0.65 } else { 1.55 }, ((pos.x - left) / plot.width()) as f64));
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
