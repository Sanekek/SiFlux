use super::*;
use crate::tests::key;

/// The view of the window alone, with its corner at zero.
struct Desk {
    arranger: Arranger,
    ctx: Context,
}

impl Desk {
    fn new(grid: &str) -> Self {
        let mut desk = Self { arranger: Arranger::new(&grid.parse().unwrap(), false), ctx: Context::default() };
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
