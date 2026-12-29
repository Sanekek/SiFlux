//! A window to place and turn the modules of an LED matrix one by one, as they are on the desk.
use super::*;
use embedded_lab::desktop::{Place as Spot, SIDE};

const VIEW: Vec2 = vec2(608., 320.);
/// The most room for a module.
const CELL: f32 = 64.;

pub(super) struct Arranger {
    /// In the order of the data. They can start anywhere.
    places: Vec<Spot>,
    /// Modules can also stand between the rows and columns.
    free: bool,
    /// What is in the middle of the view, in modules, and the room for a module there.
    middle: Vec2,
    cell: f32,
    /// The module that the pointer holds, and where it took it.
    drag: Option<(usize, Pos2)>,
}

enum Answer {
    Cancel,
    Done,
}

/// The way from the middle of a module to its input, DIN.
fn input(turns: u8) -> Vec2 {
    rotate(Vec2::X, u64::from(turns) * 90)
}

/// The middle of a module, with 1 for its side.
fn at(spot: &Spot) -> Vec2 {
    vec2(spot.x.into(), spot.y.into()) / f32::from(SIDE)
}

impl Arranger {
    pub(super) fn new(grid: &Grid, free: bool) -> Self {
        let places = grid.places().to_vec();
        let free = free || places.iter().any(|spot| spot.x % SIDE != 0 || spot.y % SIDE != 0);
        Self { places, free, middle: Vec2::ZERO, cell: 0., drag: None }
    }

    /// If they can stand like that, the modules do so. The first ones stay near 0 and the view with them,
    /// so no numbers get too large.
    fn change(&mut self, mut places: Vec<Spot>) {
        if Grid::new(places.clone()).is_err() {
            return;
        }
        let whole = |of: fn(&Spot) -> i16| places.iter().map(of).min().unwrap_or_default().div_euclid(SIDE);
        let (left, top) = (whole(|spot| spot.x), whole(|spot| spot.y));
        for spot in &mut places {
            spot.x -= left * SIDE;
            spot.y -= top * SIDE;
        }
        self.middle -= vec2(left.into(), top.into());
        self.places = places;
    }

    /// Where a module goes that is moved to a place, and the one there that it swaps with.
    fn target(&self, n: usize, to: Vec2) -> (Spot, Option<usize>) {
        /// This close to another one, a free module stands in line with it or touches it.
        const NEAR: u16 = 5;
        let turns = self.places[n].turns;
        let step = if self.free { 1 } else { SIDE };
        let side = |v: f32| (v * f32::from(SIDE / step)).round() as i16 * step;
        let mut wanted = Spot { x: side(to.x), y: side(to.y), turns };
        let others = || self.places.iter().enumerate().filter(move |(m, _)| *m != n);
        let away = |a: &Spot, b: &Spot| i32::from(a.x - b.x).pow(2) + i32::from(a.y - b.y).pow(2);
        let quarter = i32::from(SIDE / 4);
        if let Some((m, other)) = others().find(|(_, other)| away(other, &wanted) < quarter * quarter) {
            return (Spot { turns, ..*other }, Some(m));
        }
        let lines = |of: fn(&Spot) -> i16| -> Vec<i16> {
            others().flat_map(|(_, other)| [of(other) - SIDE, of(other), of(other) + SIDE]).collect()
        };
        let (mut columns, mut rows) = (lines(|spot| spot.x), lines(|spot| spot.y));
        for (v, lines) in [(&mut wanted.x, &columns), (&mut wanted.y, &rows)] {
            let line = lines.iter().copied().min_by_key(|line| line.abs_diff(*v));
            *v = line.filter(|line| self.free && line.abs_diff(*v) <= NEAR).unwrap_or(*v);
        }
        // Without enough room, it goes to the nearest place that has it.
        columns.push(wanted.x);
        rows.push(wanted.y);
        let mut near: Vec<_> =
            columns.iter().flat_map(|&x| rows.iter().map(move |&y| Spot { x, y, turns })).collect();
        near.sort_by_key(|place| away(place, &wanted));
        let mut places = self.places.clone();
        let fits = |place: &Spot| {
            places[n] = *place;
            Grid::new(places.clone()).is_ok()
        };
        (near.into_iter().find(fits).unwrap_or(self.places[n]), None)
    }

    fn put(&mut self, n: usize, to: Vec2) {
        let (target, other) = self.target(n, to);
        let mut places = self.places.clone();
        if let Some(other) = other {
            places[other] = Spot { turns: places[other].turns, ..places[n] };
        }
        places[n] = target;
        self.change(places);
    }

    /// Another module at the end, where its cable is short.
    fn add(&mut self) {
        let Some(&last) = self.places.last() else { return };
        let output = -input(last.turns);
        let mut near: Vec<_> =
            (-6..=6_i16).flat_map(|y| (-6..=6_i16).map(move |x| vec2(x.into(), y.into()))).collect();
        near.sort_by(|a, b| (*a - output).length_sq().total_cmp(&(*b - output).length_sq()));
        let count = self.places.len();
        for step in near {
            let mut places = self.places.clone();
            places.push(Spot { x: last.x + step.x as i16 * SIDE, y: last.y + step.y as i16 * SIDE, ..last });
            self.change(places);
            if self.places.len() > count {
                return;
            }
        }
    }

    /// Keeps all modules in view with room around them. Without a need, nothing moves.
    fn fit(&mut self) {
        let around = self.places.iter().fold(Rect::NOTHING, |all, spot| {
            all.union(Rect::from_center_size(at(spot).to_pos2(), Vec2::splat(3.)))
        });
        let cell = (VIEW / around.size()).min_elem().min(CELL);
        let view = Rect::from_center_size(self.middle.to_pos2(), VIEW / cell);
        if cell != self.cell || !view.expand(0.01).contains_rect(around) {
            (self.middle, self.cell) = (around.center().to_vec2(), cell);
        }
    }

    fn show(&mut self, ui: &mut Ui) -> Option<Answer> {
        let header = dialog_header(ui, VIEW.x + 32., 41.);
        let title = header.left_center() + vec2(16., 0.);
        text(ui.painter(), title, Align2::LEFT_CENTER, "Arrange modules", 14., INK);
        let mut answer = ui.input(|i| i.key_pressed(Key::Escape)).then_some(Answer::Cancel);
        Frame::NONE.inner_margin(Margin { left: 16, right: 16, top: 10, bottom: 14 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8., 6.);
            for line in [
                "Drag a module to move it. Click it to turn it.",
                "0 gets the data first. The arrows run from DIN to DOUT.",
            ] {
                ui.label(RichText::new(line).size(12.5).color(MUTED));
            }
            self.modules(ui);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Modules").color(MUTED));
                let count = self.places.len();
                let fewer = ui.add_enabled(count > 1, Button::new("−").min_size(Vec2::splat(28.)));
                if fewer.on_hover_text("Remove the last module").clicked() {
                    self.places.pop();
                }
                ui.add_sized([22., 28.], Label::new(RichText::new(count.to_string()).monospace()));
                let more = ui.add_enabled(count < 32, Button::new("+").min_size(Vec2::splat(28.)));
                if more.on_hover_text("Add a module at the end").clicked() {
                    self.add();
                }
                ui.add_space(12.);
                ui.checkbox(&mut self.free, "Free placement")
                    .on_hover_text("Modules can stand anywhere, not only in rows and columns.");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if dialog_button(ui, "Done", 84., true, INK).clicked() {
                        answer = Some(Answer::Done);
                    }
                    if dialog_button(ui, "Cancel", 84., false, MUTED).clicked() {
                        answer = Some(Answer::Cancel);
                    }
                });
            });
        });
        answer
    }

    fn modules(&mut self, ui: &mut Ui) {
        self.fit();
        let (view, _) = ui.allocate_exact_size(VIEW, Sense::hover());
        let p = ui.painter().with_clip_rect(view);
        p.rect(view, 3., FIELD, SEP, StrokeKind::Inside);
        let (middle, cell) = (self.middle, self.cell);
        let screen = |spot: Vec2| view.center() + (spot - middle) * cell;
        let place = |at: Pos2| (at - view.center()) / cell + middle;
        let mut turn = None;
        let mut put = None;
        let mut looks = vec![];
        for (n, spot) in self.places.iter().enumerate() {
            let mut center = screen(at(spot));
            let rect = Rect::from_center_size(center, Vec2::splat(cell));
            let res = ui.interact(rect, ui.id().with(("module", n)), Sense::click_and_drag());
            res.widget_info(|| {
                let angle = u16::from(spot.turns) * 90;
                WidgetInfo::labeled(WidgetType::Button, true, format!("Module {n}, turned by {angle}°"))
            });
            let (origin, pointer) = ui.input(|i| (i.pointer.press_origin(), i.pointer.interact_pos()));
            if res.drag_started() {
                self.drag = origin.map(|origin| (n, origin));
            }
            if let (Some((_, origin)), Some(pointer)) = (self.drag.filter(|(of, _)| *of == n), pointer) {
                center = view.shrink(cell / 2.).clamp(center + (pointer - origin));
                if res.drag_stopped() {
                    put = Some((n, place(center)));
                }
            }
            if res.has_focus() {
                let arrows = EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
                ui.memory_mut(|m| m.set_focus_lock_filter(res.id, arrows));
                // One LED or a whole module.
                let size = if self.free { 0.125 } else { 1. };
                for (key, step) in [
                    (Key::ArrowLeft, -Vec2::X),
                    (Key::ArrowRight, Vec2::X),
                    (Key::ArrowUp, -Vec2::Y),
                    (Key::ArrowDown, Vec2::Y),
                ] {
                    if ui.input(|i| i.key_pressed(key)) {
                        put = Some((n, at(spot) + step * size));
                    }
                }
            }
            let hot = res.hovered() || res.has_focus();
            if res.clicked() || hot && ui.input(|i| i.key_pressed(Key::R)) {
                turn = Some(n);
            }
            looks.push((center, spot.turns, hot));
            res.on_hover_cursor(CursorIcon::Grab);
        }
        let held = self.drag.map(|(n, _)| n);
        self.paint(&p, view, &looks, held.map(|n| screen(at(&self.target(n, place(looks[n].0)).0))));
        if !ui.input(|i| i.pointer.any_down()) {
            self.drag = None;
        }
        if let Some(n) = turn {
            self.places[n].turns = (self.places[n].turns + 1) % 4;
        }
        if let Some((n, to)) = put {
            self.put(n, to);
        }
        if turn.is_some() || put.is_some() {
            ui.ctx().request_repaint();
        }
    }

    /// The modules with their middle, their turns and whether the pointer is over them. A held one shows
    /// where it would go.
    fn paint(&self, p: &Painter, view: Rect, looks: &[(Pos2, u8, bool)], target: Option<Pos2>) {
        let cell = self.cell;
        let half = cell * 0.46;
        // The places around the modules.
        let count = (VIEW / cell / 2.).ceil();
        let near = view.center() + (self.middle.round() - self.middle) * cell;
        for y in -count.y as i16..=count.y as i16 {
            for x in -count.x as i16..=count.x as i16 {
                p.circle_filled(near + vec2(x.into(), y.into()) * cell, 1.2, BORDER);
            }
        }
        // The cables run behind the modules, from each output to the next input.
        let end = |n: usize, side: f32| {
            let (center, turns, _) = looks[n];
            let way = input(turns) * side;
            (center + way * half, way)
        };
        let cable = Stroke::new((cell / 36.).max(1.), TEAL.gamma_multiply(0.7));
        for n in 1..looks.len() {
            let ((from, out), (to, back)) = (end(n - 1, -1.), end(n, 1.));
            // One that leaves or arrives on the far side is out of sight.
            let hidden = out.dot(to - from) < -1. || back.dot(from - to) < -1.;
            let reach = if hidden { 0. } else { (from.distance(to) / 2.).min(cell * 0.6) };
            let points = [from, from + out * reach, to + back * reach, to];
            p.add(epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, cable));
        }
        if let Some(target) = target {
            let place = Rect::from_center_size(target, Vec2::splat(half * 2.));
            p.rect(place, 2., Color32::TRANSPARENT, Stroke::new(1.5_f32, SIM), StrokeKind::Inside);
        }
        let held = self.drag.map(|(n, _)| n);
        let order = (0..looks.len()).filter(|n| Some(*n) != held).chain(held);
        for n in order {
            let (center, turns, hot) = looks[n];
            let board = Rect::from_center_size(center, Vec2::splat(half * 2.));
            let edge = if hot { INK } else { rgb(0x6d7177) };
            p.rect(board, 2., rgb(0x222326), Stroke::new(1_f32, edge), StrokeKind::Inside);
            let turned = |x: f32, y: f32| center + rotate(vec2(x, y) * cell, u64::from(turns) * 90);
            let angle = f32::from(turns) * std::f32::consts::FRAC_PI_2;
            symbol::turned_text(p, turned(0., -0.07), &n.to_string(), cell * 0.42, INK, angle);
            let arrow = Stroke::new((cell / 36.).max(1.), MUTED);
            let tip = turned(-0.2, 0.27);
            p.line_segment([turned(0.2, 0.27), tip], arrow);
            for y in [0.2, 0.34] {
                p.line_segment([turned(-0.13, y), tip], arrow);
            }
        }
        p.circle_filled(end(0, 1.).0, (cell / 18.).max(2.), TEAL);
    }
}

impl Canvas {
    pub(super) fn arrange_dialog(&mut self, ctx: &Context, g: &mut Value) {
        let Some(mut arranger) = self.arranger.take() else { return };
        let frame = Frame::popup(&ctx.style()).inner_margin(0).corner_radius(4).fill(PANEL).stroke(SEP);
        match Modal::new(Id::new("arrange-modules")).frame(frame).show(ctx, |ui| arranger.show(ui)).inner {
            None => self.arranger = Some(arranger),
            Some(Answer::Cancel) => {}
            Some(Answer::Done) => match Grid::new(arranger.places) {
                Ok(grid) => self.change_grids(g, |_| grid.clone()),
                Err(e) => self.error = e,
            },
        }
    }
}

#[cfg(test)]
mod tests;
