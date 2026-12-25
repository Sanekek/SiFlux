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
mod tests {
    use super::*;
    use crate::tests::key;

    /// The view of the window alone, with its corner at zero.
    struct Desk {
        arranger: Arranger,
        ctx: Context,
    }

    impl Desk {
        fn new(grid: &str) -> Self {
            let mut desk =
                Self { arranger: Arranger::new(&grid.parse().unwrap(), false), ctx: Context::default() };
            desk.frame(vec![]);
            desk.frame(vec![]);
            desk
        }

        fn frame(&mut self, events: Vec<Event>) {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(700., 400.)));
            let _ = self.ctx.run(RawInput { screen_rect, events, ..Default::default() }, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| self.arranger.modules(ui));
            });
        }

        fn place(&self, row: i16, column: i16) -> Pos2 {
            let Arranger { middle, cell, .. } = self.arranger;
            (VIEW / 2. + (vec2(column.into(), row.into()) - middle) * cell).to_pos2()
        }

        /// Takes what is at one place to another one, in steps like a hand.
        fn drag(&mut self, from: Pos2, to: Pos2) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(from)]);
            self.frame(vec![button(from, true)]);
            for part in [0.3, 0.7, 1.] {
                self.frame(vec![Event::PointerMoved(from.lerp(to, part))]);
            }
            self.frame(vec![button(to, false)]);
            self.frame(vec![]);
        }

        fn click(&mut self, at: Pos2) {
            for event in crate::tests::click_events(at) {
                self.frame(vec![event]);
            }
            self.frame(vec![]);
        }

        fn grid(&self) -> String {
            Grid::new(self.arranger.places.clone()).unwrap().to_string()
        }
    }

    #[test]
    fn modules_move_turn_and_swap() {
        let mut desk = Desk::new("1x4");
        desk.drag(desk.place(0, 0), desk.place(-1, 1) + vec2(20., -20.));
        assert_eq!(desk.grid(), "3 . . / 2 1 0");
        // The first row and column are always at 0.
        desk.click(desk.place(0, 0));
        assert_eq!(desk.grid(), "3> . . / 2 1 0");
        // One that is in the way takes the free place.
        desk.drag(desk.place(0, 0), desk.place(1, 2));
        assert_eq!(desk.grid(), "0 . . / 2 1 3>");
        for _ in 0..3 {
            desk.click(desk.place(1, 2));
        }
        assert_eq!(desk.grid(), "0 . . / 2 1 3");
        // Back where it was, and out of the view, where it stays at the edge.
        desk.drag(desk.place(1, 2), desk.place(1, 2) + vec2(20., 20.));
        assert_eq!(desk.grid(), "0 . . / 2 1 3");
        desk.drag(desk.place(1, 2), pos2(2000., desk.place(1, 2).y));
        let far = desk.arranger.places[3];
        assert!(far.y == SIDE && far.x > 3 * SIDE, "{far:?}");
        // Everything is in view again, also the places around it.
        desk.frame(vec![]);
        for spot in &desk.arranger.places {
            let around = Rect::from_center_size(
                desk.place(spot.y / SIDE, spot.x / SIDE),
                Vec2::splat(3. * desk.arranger.cell - 0.1),
            );
            assert!(Rect::from_min_size(Pos2::ZERO, VIEW).contains_rect(around), "{spot:?}");
        }
    }

    #[test]
    fn free_modules_stand_anywhere_but_not_on_each_other() {
        let mut desk = Desk::new("1x2");
        desk.arranger.free = true;
        let shift = |desk: &Desk, x: f32, y: f32| vec2(x, y) * desk.arranger.cell / 96.;
        // Module 1 is on the left.
        let place = desk.place(0, 0);
        desk.drag(place, place + shift(&desk, -30., 21.));
        assert_eq!(desk.grid(), "126,0 0,21");
        // Close enough it touches the other one, in line with it.
        let place = place + shift(&desk, -30., 21.);
        desk.drag(place, place + shift(&desk, 27., -18.));
        assert_eq!(desk.grid(), "1x2");
        // It cannot stand on the other one, only beside it.
        let place = desk.place(0, 0);
        desk.drag(place, place + shift(&desk, 40., 30.));
        assert_eq!(desk.grid(), "96,0 0,30");
        // Right on the other one, they swap.
        let place = place + shift(&desk, 0., 30.);
        desk.drag(place, desk.place(0, 1));
        assert_eq!(desk.grid(), "0,30 96,0");
        // Without free placement, what moves goes to the rows and columns.
        desk.arranger.free = false;
        desk.drag(place, place + shift(&desk, 0., 70.));
        assert_eq!(desk.grid(), ". 1 / 0 .");
        assert!(Arranger::new(&"0,0 100,0".parse().unwrap(), false).free);
    }

    #[test]
    fn the_keyboard_can_do_it_too() {
        let mut desk = Desk::new("1x2");
        // The first module, then the second one.
        desk.frame(vec![key(Key::Tab, Modifiers::NONE)]);
        desk.frame(vec![]);
        for pressed in [Key::ArrowUp, Key::ArrowLeft, Key::ArrowUp, Key::R] {
            desk.frame(vec![key(pressed, Modifiers::NONE)]);
        }
        assert_eq!(desk.grid(), "0> / . / 1");
        desk.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        desk.frame(vec![key(Key::Tab, Modifiers::NONE)]);
        desk.frame(vec![]);
        desk.frame(vec![key(Key::Space, Modifiers::NONE)]);
        desk.frame(vec![]);
        assert_eq!(desk.grid(), "0v / . / 1>");
        desk.arranger.free = true;
        desk.frame(vec![key(Key::ArrowRight, Modifiers::NONE)]);
        assert_eq!(desk.grid(), "0,0v 12,192>");
    }

    #[test]
    fn more_modules_follow_the_last_one() {
        for (start, next) in [
            ("1x1", "1x2"),
            ("0>", "1> / 0>"),
            ("0v", "0v 1v"),
            ("0<", "0< / 1<"),
            // Something is in the way.
            ("1 0 / 2v 3v", "1 0 . / 2v 3v 4v"),
            ("1x31", "1x32"),
        ] {
            let mut arranger = Arranger::new(&start.parse().unwrap(), false);
            arranger.add();
            assert_eq!(Grid::new(arranger.places).unwrap(), next.parse().unwrap(), "{start}");
        }
        let mut arranger = Arranger::new(&"0 1 / 3 2".parse().unwrap(), false);
        for count in 5..=32 {
            arranger.add();
            assert_eq!(arranger.places.len(), count);
        }
        arranger.add();
        assert_eq!(arranger.places.len(), 32);
    }

    #[test]
    fn the_longest_row_fits() {
        let mut desk = Desk::new("1x32");
        assert!(desk.arranger.cell > 16.);
        // It cannot get longer, so the outline shows the nearest place that is left.
        let (target, other) = desk.arranger.target(0, vec2(32., 0.));
        assert_eq!((target, other), (Spot { x: 31 * SIDE, y: 0, turns: 0 }, None));
        desk.drag(desk.place(0, 31), desk.place(0, 32));
        assert_eq!(desk.grid(), "1x32");
        desk.drag(desk.place(0, 31), desk.place(-1, 31));
        assert_eq!(desk.arranger.places[0], Spot { x: 31 * SIDE, y: 0, turns: 0 });
        assert_eq!(desk.arranger.places[1], Spot { x: 30 * SIDE, y: SIDE, turns: 0 });
    }

    #[test]
    fn a_module_can_walk_as_long_as_it_likes() {
        let mut desk = Desk::new("1x1");
        for arrow in [Key::ArrowLeft, Key::ArrowUp, Key::ArrowRight, Key::ArrowDown] {
            desk.frame(vec![key(Key::Tab, Modifiers::NONE)]);
            desk.frame(vec![]);
            for _ in 0..400 {
                desk.frame(vec![key(arrow, Modifiers::NONE)]);
            }
            let Arranger { middle, places, .. } = &desk.arranger;
            assert!(
                places[0].x == 0 && places[0].y == 0 && middle.length() < 9.,
                "{arrow:?} {places:?} {middle:?}"
            );
        }
        desk.arranger.add();
        assert_eq!(desk.grid(), "1x2");
    }
}
