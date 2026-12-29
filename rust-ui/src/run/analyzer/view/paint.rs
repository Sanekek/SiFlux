//! Rendering of the logic analyzer overview strip, time grid, lanes, notes and footer.
use super::*;

impl Analyzer {
    /// Width of the names, pins and values.
    pub(super) fn gutter(&self, ui: &Ui, shown: &[usize]) -> f32 {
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
    pub(super) fn strip(&self, p: &Painter, shown: &[usize], pixels: f32) {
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
    pub(super) fn grid(&self, p: &Painter, columns: &Columns, plot: Rect, note: Option<&Note>) {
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

    pub(super) fn note(&self, columns: &Columns, pointer: Option<Pos2>) -> Option<Note> {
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

    pub(super) fn label_range(&self, p: &Painter, plot: Rect, note: &Note) -> Rangef {
        let letters: usize = note.text.iter().map(|(text, _)| text.chars().count()).sum();
        let letter = p.fonts_mut(|f| f.glyph_width(&FontId::monospace(11.5), '0'));
        let width = letters as f32 * letter + 16.;
        let left = (note.x - width / 2.).min(plot.right() - width).max(plot.left());
        Rangef::new(left, left + width)
    }

    /// The note on the time axis, where it covers no signal.
    pub(super) fn label(&self, p: &Painter, area: Rect, plot: Rect, note: Note) {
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

    pub(super) fn lanes(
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
    pub(super) fn arrows(&mut self, ui: &Ui, columns: &Columns, plot: Rect) {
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
    pub(super) fn remark(&self) -> Option<(&'static str, Color32)> {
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

    pub(super) fn has_foot(&self) -> bool {
        self.remark().is_some() || self.shown().len() < self.tracks.len()
    }

    /// Names of the signals that are not shown.
    pub(super) fn foot(&mut self, ui: &mut Ui, area: Rect) {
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
