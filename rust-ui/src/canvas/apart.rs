//! Keeps parts apart. What would stand on others goes to the nearest free place.
use super::{
    geometry::Part,
    tidy::{areas, covers},
    *,
};

/// Between two parts, so that a wire fits through.
const GAP: f32 = 12.;
const STEP: f32 = 20.;
/// How many steps the search goes to each side.
const REACH: i32 = 31;
/// Another side has to be this much closer before the place jumps there.
const HOLD: f32 = 40.;
/// Up to here a place is on the same side as the last one.
const NEAR: f32 = 3. * STEP;
/// What a project allows for the corner of a part.
const EDGE: f32 = 4096.;

type Areas = [Rect; 2];

/// What a drag shows, for a pointer that is here.
pub(super) struct Preview {
    pub motion: (Vec2, u64),
    /// How far the parts really go. Without a free place they stay.
    pub landing: Option<Vec2>,
    /// The circuit after the drop.
    pub diagram: Diagram,
    pub routes: Routes,
    /// The dragged parts at the pointer if they land elsewhere.
    pub held: Vec<(String, Part)>,
}

/// Takes parts smoothly to another landing place, so the eye can follow.
#[derive(Default)]
pub(super) struct Glide {
    /// Where they land, and whether that is away from the pointer.
    to: Option<(Vec2, bool)>,
    /// How far they still are from there.
    pub off: Vec2,
}

impl Glide {
    fn follow(&mut self, to: Option<(Vec2, bool)>, dt: f32) {
        // With the pointer they move at once.
        if let (Some((from, aside)), Some((to, now_aside))) = (self.to, to)
            && (aside || now_aside)
        {
            self.off += from - to;
        }
        self.to = to;
        self.off *= if to.is_some() { (-dt / 0.03).exp() } else { 0. };
        if self.off.length() < 0.5 {
            self.off = Vec2::ZERO;
        }
    }
}

/// Some parts that move together, and what they must not stand on.
struct Search {
    own: Vec<Areas>,
    others: Vec<Areas>,
    /// How far the parts may go.
    range: Rect,
}

/// Whether less than this gap is between two parts. If it just fits, rounding must not matter.
fn near(own: &Areas, other: &Areas, gap: f32) -> bool {
    let mut own = own.iter().filter(|r| r.is_positive()).map(|r| r.expand(gap - 0.01));
    own.any(|r| other.iter().any(|other| other.is_positive() && r.intersects(*other)))
}

fn blocks(own: &Areas, other: &Areas, by: Vec2) -> bool {
    near(&own.map(|r| if r.is_positive() { r.translate(by) } else { r }), other, GAP)
}

impl Search {
    fn free(&self, by: Vec2) -> bool {
        self.range.contains(by.to_pos2())
            && !self.own.iter().any(|own| self.others.iter().any(|other| blocks(own, other, by)))
    }

    /// The nearest place in steps of this size, as rows of blocked columns.
    fn grid(&self, step: f32, last: Option<Vec2>) -> Option<Vec2> {
        const SIDE: usize = 2 * REACH as usize + 1;
        // The steps between two ways, from 0.
        let steps = |from: f32, to: f32| {
            let first = (from / step).ceil() as i32;
            let end = (to / step).floor() as i32 + 1;
            (first.max(-REACH) + REACH, end.min(REACH + 1) + REACH)
        };
        let mut rows = [0_u64; SIDE];
        for own in self.own.iter().flatten().filter(|r| r.is_positive()) {
            for other in self.others.iter().flatten().filter(|r| r.is_positive()) {
                let (min, max) = (other.min - own.max - Vec2::splat(GAP), other.max - own.min + Vec2::splat(GAP));
                let ((left, right), (top, bottom)) = (steps(min.x, max.x), steps(min.y, max.y));
                if left < right {
                    let columns = (u64::MAX >> (64 - (right - left))) << left;
                    rows.iter_mut()
                        .take(bottom.max(0) as usize)
                        .skip(top as usize)
                        .for_each(|row| *row |= columns);
                }
            }
        }
        let mut best: Option<(f32, Vec2)> = None;
        let mut near = best;
        // Of places that are as close, the one below or to the right wins.
        for y in (-REACH..=REACH).rev() {
            for x in (-REACH..=REACH).rev() {
                let by = vec2(x as f32, y as f32) * step;
                if rows[(y + REACH) as usize] & (1 << (x + REACH)) != 0 || !self.range.contains(by.to_pos2()) {
                    continue;
                }
                let far = by.length();
                if best.is_none_or(|(least, _)| far < least) {
                    best = Some((far, by));
                }
                if last.is_some_and(|last| (last - by).length() <= NEAR)
                    && near.is_none_or(|(least, _)| far < least)
                {
                    near = Some((far, by));
                }
            }
        }
        let (least, by) = best?;
        Some(near.filter(|(far, _)| *far <= least + HOLD).map_or(by, |(_, by)| by))
    }

    /// The shortest way to a free place, or one on the side of the `last` one if that is about as close.
    /// `far` also looks at the rest of the drawing, in greater steps.
    fn nearest(&self, last: Option<Vec2>, free: bool, far: bool) -> Option<Vec2> {
        if self.free(Vec2::ZERO) {
            return Some(Vec2::ZERO);
        }
        let steps = if far { &[STEP, 4. * STEP, 16. * STEP][..] } else { &[STEP] };
        let mut by = steps.iter().find_map(|step| self.grid(*step, last))?;
        if free {
            // Without the grid it goes right up to the others.
            for step in [16_f32, 8., 4., 2., 1.] {
                for axis in 0..2 {
                    let mut closer = by;
                    closer[axis] -= by[axis].signum() * step.min(by[axis].abs());
                    if closer != by && self.free(closer) {
                        by = closer;
                    }
                }
            }
        }
        Some(by)
    }
}

/// Whether some parts are on others, or too close.
pub(super) fn stacked(d: &Diagram) -> bool {
    let all: Vec<_> = d.parts.iter().map(|(id, part)| areas(id, part)).collect();
    all.iter().enumerate().any(|(i, own)| all[..i].iter().any(|other| blocks(own, other, Vec2::ZERO)))
}

/// How far parts with these corners may go.
fn range(corners: impl Iterator<Item = Vec2>) -> Rect {
    corners.fold(Rect::EVERYTHING, |range, at| {
        range.intersect(Rect::from_center_size((-at).to_pos2(), Vec2::splat(2. * EDGE)))
    })
}

/// The same way, or a shorter one if parts with these corners would leave the drawing.
pub(super) fn inside(corners: impl Iterator<Item = Vec2>, way: Vec2) -> Vec2 {
    let over = way - range(corners).clamp(way.to_pos2()).to_vec2();
    way - vec2(over.x.signum() * (over.x.abs() / STEP).ceil(), over.y.signum() * (over.y.abs() / STEP).ceil())
        * STEP
}

fn shift(g: &mut Value, id: &str, by: Vec2) {
    g["layout"][id] = position(origin(g, id) + by);
}

impl Canvas {
    /// The board of the first circuits gets another size with most edits. This is what it needs then.
    fn next_board(&self) -> Option<Areas> {
        let mut g = self.info["graph"].clone();
        if g["version"] != 1 {
            return None;
        }
        g["version"] = json!(2);
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&g).ok()?).ok()?;
        let d = Diagram::new(&info["graph"], &info);
        Some(areas("uno", d.parts.get("uno")?))
    }

    /// The way of these parts to a free place among all others, which can have some more areas.
    fn way(
        &self,
        g: &Value,
        d: &Diagram,
        ids: &Selection,
        more: Option<Areas>,
        last: Option<Vec2>,
        far: bool,
    ) -> Option<Vec2> {
        let (own, others): (Vec<_>, Vec<_>) = d.parts.iter().partition(|(id, _)| ids.contains(*id));
        let of =
            |parts: Vec<(&String, &Part)>| parts.into_iter().map(|(id, part)| areas(id, part)).collect::<Vec<_>>();
        let range = range(ids.iter().map(|id| origin(g, id)));
        Search { own: of(own), others: of(others).into_iter().chain(more).collect(), range }
            .nearest(last, self.free, far)
    }

    /// Moves turned parts off each other. Those that were on each other before may stay so. Returns whether any
    /// moved. Then only the parts of the diagram are right.
    fn untangle(&self, g: &mut Value, d: &mut Diagram, ids: &Selection) -> bool {
        let mut any = false;
        let mut done: Vec<&String> = vec![];
        for id in ids {
            let part = &d.parts[id];
            let own = areas(id, part);
            let new = done.iter().any(|other| {
                blocks(&own, &areas(other, &d.parts[*other]), Vec2::ZERO) && !self.stacked(id, other)
            });
            if new {
                let others = done.iter().map(|other| areas(other, &d.parts[*other])).collect();
                let search = Search { own: vec![own], others, range: range([origin(g, id)].into_iter()) };
                if let Some(by) = search.nearest(None, self.free, true) {
                    shift(g, id, by);
                    let part = tidy::shifted(part, by);
                    d.parts.insert(id.clone(), part);
                    any = true;
                }
            }
            done.push(id);
        }
        any
    }

    /// Whether these two were on each other before.
    fn stacked(&self, a: &str, b: &str) -> bool {
        let part = |id: &str| self.diagram.parts.get_key_value(id).map(|(id, part)| (id.as_str(), part));
        part(a).zip(part(b)).is_some_and(|(a, b)| covers(a, b))
    }

    /// Shows where the selected parts land if they are dropped after this way.
    pub(super) fn preview_drag(&mut self, g: &Value, motion: (Vec2, u64)) {
        let (delta, turns) = motion;
        let old = self.preview.take();
        let mut next = g.clone();
        for id in &self.selected {
            shift(&mut next, id, delta);
        }
        if turns != 0 {
            self.turn(&mut next, turns);
        }
        let mut wish = self.diagram.moved(&next, &self.info, &self.selected);
        if turns != 0 && self.untangle(&mut next, &mut wish, &self.selected) {
            wish = self.diagram.moved(&next, &self.info, &self.selected);
        }
        // What was on others before can stay there, but not go to other ones.
        let still = delta == Vec2::ZERO && turns == 0;
        let last = old.as_ref().and_then(|old| old.landing).map(|last| last - delta);
        let board = if turns != 0 && !self.selected.contains("uno") { self.next_board() } else { None };
        let way =
            if still { Some(Vec2::ZERO) } else { self.way(&next, &wish, &self.selected, board, last, false) };
        let landing = way.map(|by| delta + by);
        let held = if way == Some(Vec2::ZERO) {
            vec![]
        } else {
            self.selected.iter().map(|id| (id.clone(), wish.parts[id].clone())).collect()
        };
        // While only the pointer moves on, the wires stay.
        let old = old.filter(|old| old.landing == landing && old.motion.1 == turns);
        let (diagram, routes) = if let Some(old) = old {
            (old.diagram, old.routes)
        } else {
            let diagram = match way {
                Some(Vec2::ZERO) => wish,
                Some(by) => {
                    self.selected.iter().for_each(|id| shift(&mut next, id, by));
                    self.diagram.moved(&next, &self.info, &self.selected)
                }
                None => self.diagram.clone(),
            };
            let all = turns == 0 && self.selected.len() == diagram.parts.len();
            let routes = match landing {
                Some(landing) if all && self.routes.done() => self.routes.shifted(landing),
                _ => self.routes.next(&self.diagram, &diagram, true),
            };
            (diagram, routes)
        };
        self.preview = Some(Preview { motion, landing, diagram, routes, held });
    }

    /// Moves what is dragged or placed on to where it lands.
    pub(super) fn glide(&mut self, ctx: &Context) {
        let dragged =
            self.preview.as_ref().map(|shown| (shown.landing.unwrap_or_default(), !shown.held.is_empty()));
        let placed =
            self.placement.as_ref().and_then(|new| new.aim).and_then(|(at, to)| Some((to?, to != Some(at))));
        self.glide.follow(dragged.or(placed), ctx.input(|i| i.stable_dt).min(0.05));
        if self.glide.off != Vec2::ZERO {
            crate::theme::request_animation_frame(ctx);
        }
    }

    /// Drops the selected parts where the preview shows them.
    pub(super) fn drop_dragged(&mut self, g: &mut Value) {
        let Some(preview) = &self.preview else { return };
        if preview.landing.is_none() {
            self.preview = None;
            self.error = NO_ROOM.into();
            return;
        }
        let mut next = g.clone();
        for id in &self.selected {
            let part = &preview.diagram.parts[id];
            shift(&mut next, id, part.mid - self.diagram.parts[id].mid);
        }
        if preview.motion.1 != 0 {
            self.turn(&mut next, preview.motion.1);
        }
        self.commit(g, next);
        self.preview = None;
    }

    /// How a new part of this kind stands at zero.
    pub(super) fn sample(
        &self,
        kind: &str,
        value: Option<&Value>,
        angle: u64,
        id: &str,
    ) -> Option<(String, u64, Part)> {
        let mut g = json!({"version":2,"wires":[],"layout":{"uno":[0,0],id:position(-symbol::offset(kind))},
            "parts":{"uno":self.info["graph"]["parts"]["uno"],id:kind}});
        if let Some(value) = value {
            g["properties"] = json!({id:value});
        }
        if angle != 0 && kind != "Junction" {
            g["rotations"] = json!({id:angle});
        }
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&g).ok()?).ok()?;
        Some((id.to_owned(), angle, Part::new(&info["graph"], &info, id, &Diagram::default())))
    }

    /// Where a new part lands that is held here. `part` stands at zero.
    pub(super) fn landing(&self, part: &Part, at: Vec2, last: Option<Vec2>, far: bool) -> Option<Vec2> {
        let own = areas("", part).map(|r| if r.is_positive() { r.translate(at) } else { r });
        let others =
            self.diagram.parts.iter().map(|(id, part)| areas(id, part)).chain(self.next_board()).collect();
        let range = range([at - symbol::offset(&part.kind)].into_iter());
        let search = Search { own: vec![own], others, range };
        search.nearest(last.map(|last| last - at), self.free, far).map(|by| at + by)
    }

    /// Makes room in an edit: new, moved and turned parts go to the nearest free place together, and those
    /// around a part that got bigger give way. What was on each other before can stay so.
    pub(super) fn keep_apart(&self, g: &Value, next: &mut Value) -> Result<()> {
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(next)?)?;
        let mut d = Diagram::new(&info["graph"], &info);
        let old = &self.diagram.parts;
        // A part with a new name is still the same.
        let before = |id: &String, part: &Part| {
            old.get_key_value(id)
                .or_else(|| old.iter().find(|(id, old)| !d.parts.contains_key(*id) && old.mid == part.mid))
        };
        let (mut moved, mut turned) = (Selection::new(), false);
        // What the others needed before, and which of them need more now.
        let (mut was, mut bigger) = (BTreeMap::new(), vec![]);
        for (id, part) in &d.parts {
            match before(id, part) {
                Some((name, old)) if origin(g, name) == origin(next, id) && old.angle == part.angle => {
                    let [now, old] = [part, old].map(|part| areas(id, part));
                    if (0..2).any(|i| now[i].is_positive() && !old[i].contains_rect(now[i])) {
                        bigger.push(id.clone());
                    }
                    was.insert(id.clone(), old);
                }
                old => {
                    turned |= old.is_some_and(|(_, old)| old.angle != part.angle);
                    moved.insert(id.clone());
                }
            }
        }
        // Junctions do not turn, but they go along with what is selected.
        if moved.iter().any(|id| self.selected.contains(id)) {
            moved.extend(self.selected.iter().filter(|id| d.parts.contains_key(*id)).cloned());
            was.retain(|id, _| !moved.contains(id));
            bigger.retain(|id| !moved.contains(id));
        }
        if !moved.is_empty() && moved.len() < d.parts.len() || turned {
            if turned {
                self.untangle(next, &mut d, &moved);
            }
            let by = self.way(next, &d, &moved, None, None, true).ok_or(NO_ROOM)?;
            for id in moved.iter().filter(|_| by != Vec2::ZERO) {
                shift(next, id, by);
                let part = tidy::shifted(&d.parts[id], by);
                d.parts.insert(id.clone(), part);
            }
        }
        for id in bigger {
            let hit = |d: &Diagram, other: &str| {
                let area = areas(other, &d.parts[other]);
                let now = areas(&id, &d.parts[&id]);
                let old = was.get(other).unwrap_or(&area);
                [0., GAP].iter().any(|gap| near(&now, &area, *gap) && !near(&was[&id], old, *gap))
            };
            // The board stays where it is.
            let mut leave: Vec<_> =
                d.parts.keys().filter(|other| **other != id && hit(&d, other)).cloned().collect();
            if leave.iter().any(|other| other == "uno") {
                leave.insert(0, id.clone());
            }
            for other in leave.into_iter().filter(|other| other != "uno") {
                if other != id && !hit(&d, &other) {
                    continue;
                }
                let by = self.way(next, &d, &Selection::from([other.clone()]), None, None, true).ok_or(NO_ROOM)?;
                shift(next, &other, by);
                let part = tidy::shifted(&d.parts[&other], by);
                d.parts.insert(other, part);
            }
        }
        Ok(())
    }
}

pub(super) const NO_ROOM: &str = "There is no free place nearby. Make some room first.";

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(parts: &[(&str, &str, [i32; 2])]) -> (Canvas, Value) {
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[]});
        for (id, kind, at) in parts {
            (g["parts"][id], g["layout"][id]) = (json!(kind), json!(at));
        }
        (Canvas::load(&g).unwrap(), g)
    }

    /// The pairs of parts without a gap.
    fn stacked(c: &Canvas) -> Vec<(&str, &str)> {
        let parts: Vec<_> = c.diagram.parts.iter().map(|(id, part)| (id.as_str(), areas(id, part))).collect();
        let pairs = parts.iter().enumerate().flat_map(|(i, a)| parts[..i].iter().map(move |b| (a, b)));
        pairs.filter(|(a, b)| blocks(&a.1, &b.1, Vec2::ZERO)).map(|(a, b)| (a.0, b.0)).collect()
    }

    fn hold(c: &mut Canvas, id: &str) -> Pos2 {
        let start = c.diagram.parts[id].mid;
        if !c.selected.contains(id) {
            c.select(Selection::from([id.to_owned()]));
        }
        c.gesture = Some(Gesture::Move { start, anchor: start, turns: 0 });
        start
    }

    #[test]
    fn a_part_over_another_one_lands_beside_it() {
        let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60])]);
        let (original, board) = (g.clone(), c.diagram.parts["uno"].clone());
        hold(&mut c, "R1");
        c.drag(&mut g, board.mid + vec2(60., 10.), false);
        let shown = c.preview.as_ref().unwrap();
        let ghost = shown.diagram.parts["R1"].mid;
        assert!(shown.held[0].1.mid.distance(board.mid + vec2(60., 10.)) < 15., "it is at the pointer");
        assert!(ghost.x > board.bounds.right() && ghost.x < board.bounds.right() + 100., "{ghost}");
        assert_eq!(g, original);
        c.drag(&mut g, board.mid + vec2(60., 10.), true);
        assert_eq!(c.diagram.parts["R1"].mid, ghost);
        assert_eq!((stacked(&c), c.undo.len()), (vec![], 1));
        c.execute(&mut g, Command::Undo);
        assert_eq!(g, original);
        // On a free place nothing is held.
        hold(&mut c, "R1");
        c.drag(&mut g, pos2(600., 300.), false);
        assert!(c.preview.as_ref().unwrap().held.is_empty());
    }

    #[test]
    fn the_landing_place_changes_sides_once_on_the_way_over_a_board() {
        for free in [false, true] {
            let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60])]);
            c.free = free;
            let board = c.diagram.parts["uno"].bounds;
            hold(&mut c, "R1");
            let (mut last, mut jumps) = (None::<Pos2>, 0);
            // A shaking hand goes back and forth on its way.
            for x in (0..400).flat_map(|x| [x as f32, x as f32 + 14.]) {
                c.drag(&mut g, pos2(board.right() + 90. - x, board.center().y), false);
                let at = c.preview.as_ref().unwrap().diagram.parts["R1"].mid;
                jumps += usize::from(last.is_some_and(|last| last.distance(at) > 70.));
                last = Some(at);
            }
            assert!(last.unwrap().x < board.left());
            assert!((1..=2).contains(&jumps), "{jumps} jumps");
        }
    }

    #[test]
    fn a_group_keeps_its_form_and_goes_back_if_nothing_is_free() {
        let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60]), ("LED1", "LED", [560, 60])]);
        c.select(Selection::from(["R1".into(), "LED1".into()]));
        let way = c.diagram.parts["LED1"].mid - c.diagram.parts["R1"].mid;
        hold(&mut c, "R1");
        let middle = c.diagram.parts["uno"].mid;
        c.drag(&mut g, middle, true);
        assert_eq!(c.diagram.parts["LED1"].mid - c.diagram.parts["R1"].mid, way);
        assert!(stacked(&c).is_empty());

        // The project ends here, so there is no place.
        let before = g.clone();
        hold(&mut c, "R1");
        c.drag(&mut g, pos2(9000., 0.), false);
        let shown = c.preview.as_ref().unwrap();
        assert!(shown.landing.is_none() && shown.held.len() == 2);
        assert!(shown.diagram.parts == c.diagram.parts);
        c.drag(&mut g, pos2(9000., 0.), true);
        assert_eq!(g, before);
        assert_eq!(c.error, NO_ROOM);
    }

    #[test]
    fn parts_that_were_on_each_other_stay_until_they_are_touched() {
        let all = [("R1", "Resistor", [400, 60]), ("R2", "Resistor", [410, 70]), ("R3", "Resistor", [700, 60])];
        let (mut c, mut g) = canvas(&all);
        c.select(Selection::from(["R3".into()]));
        c.execute(&mut g, Command::Rotate);
        c.select(Selection::from(["R1".into()]));
        c.change_value(&mut g, "Resistor", "4.7k");
        assert_eq!([&g["layout"]["R1"], &g["layout"]["R2"]], [&json!([400, 60]), &json!([410, 70])]);
        // Together they stay as they are, and alone they come apart.
        c.select(Selection::from(["R1".into(), "R2".into()]));
        let start = hold(&mut c, "R1");
        c.drag(&mut g, start + vec2(0., 200.), true);
        let at = |id| origin(&g, id);
        assert_eq!(at("R2") - at("R1"), vec2(10., 10.));
        assert!((at("R1") - vec2(400., 260.)).abs().max_elem() <= 10.);
        c.select(Selection::new());
        let start = hold(&mut c, "R1");
        c.drag(&mut g, start + vec2(20., 0.), true);
        assert!(stacked(&c).is_empty());
    }

    #[test]
    fn no_edit_puts_a_part_on_another_one() {
        let (mut c, mut g) = canvas(&[
            ("R1", "Resistor", [400, 40]),
            ("R2", "Resistor", [400, 120]),
            ("R3", "Resistor", [400, 200]),
            ("LED1", "LED", [560, 120]),
            ("M1", "LED matrix", [1300, 40]),
            ("R4", "Resistor", [1160, 180]),
        ]);
        let check = |c: &Canvas, what: &str| {
            assert_eq!(c.error, "", "{what}");
            assert!(stacked(c).is_empty(), "{what}: {:?}", stacked(c));
        };
        check(&c, "start");
        c.select(Selection::from(["R1".into(), "R2".into(), "R3".into()]));
        c.execute(&mut g, Command::Rotate);
        check(&c, "turned");
        c.execute(&mut g, Command::Copy);
        for _ in 0..4 {
            c.execute(&mut g, Command::Paste);
            check(&c, "pasted");
        }
        c.select(Selection::from(["M1".into()]));
        let place = c.diagram.parts["M1"].mid;
        c.change_field(&mut g, symbol::MATRIX, "4x8");
        check(&c, "a bigger matrix");
        assert_eq!(c.diagram.parts["M1"].mid, place, "the others give way");
        c.rename(&mut g, "R2", "RESISTORWITHALONGNAME");
        check(&c, "a longer name");
        let count = c.undo.len();
        for at in [vec2(0., 0.), vec2(80., 90.), place.to_vec2(), vec2(470., 100.)] {
            let mut held = Placement {
                kind: "LCD display".into(),
                value: None,
                angle: 90,
                drag: false,
                slot: None,
                last: None,
                part: None,
                aim: None,
            };
            c.aim(&g, &mut held, Some(at));
            let (_, landing) = held.aim.unwrap();
            c.place(&mut g, &mut held, at);
            check(&c, "a new part");
            assert_eq!(Some(c.diagram.parts[c.selected.first().unwrap()].mid.to_vec2()), landing);
        }
        assert_eq!(c.undo.len(), count + 4);
    }

    #[test]
    fn drops_match_the_preview_anywhere() {
        let mut seed = 1_u32;
        let mut any = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        let mut g = crate::project::Project::new("RGB").graph.unwrap();
        let mut c = Canvas::load(&g).unwrap();
        // What the example starts with is up to the example.
        let ids: Vec<_> = c.diagram.parts.keys().cloned().collect();
        for id in &ids {
            let start = hold(&mut c, id);
            c.drag(&mut g, start + vec2(20., 0.), true);
        }
        for round in 0..120 {
            c.free = round % 2 == 1;
            c.select((0..=any(3)).map(|_| ids[any(ids.len() as u32) as usize].clone()).collect());
            let first = c.selected.first().unwrap().clone();
            hold(&mut c, &first);
            if let Some(Gesture::Move { turns, .. }) = &mut c.gesture {
                *turns = u64::from(any(4));
            }
            let mut to = Pos2::ZERO;
            for _ in 0..3 {
                to = pos2(any(800) as f32, any(500) as f32);
                c.drag(&mut g, to, false);
            }
            let shown = c.preview.as_ref().unwrap().diagram.parts.clone();
            c.drag(&mut g, to, true);
            assert!(c.diagram.parts == shown, "round {round}");
            let inside: Vec<_> = stacked(&c);
            assert!(inside.is_empty(), "round {round}: {inside:?}");
        }
    }

    fn first_example() -> (Canvas, Value) {
        let g: Value = serde_json::from_str(include_str!("../../../fixtures/button.json")).unwrap();
        assert_eq!(g["version"], 1);
        (Canvas::load(&g).unwrap(), g)
    }

    #[test]
    fn the_first_circuits_change_only_with_an_edit_that_needs_it() {
        let (mut c, _) = first_example();
        let mut g = c.info["graph"].clone();
        let before = g.clone();
        let start = hold(&mut c, "led");
        c.drag(&mut g, start + vec2(30., 0.), false);
        c.drag(&mut g, start, true);
        assert_eq!((&g, c.undo.len()), (&before, 0));
        // Their board gets another size with the first bigger edit, but it stays where it is.
        g["layout"]["sw"] = json!([240, 154]);
        c = Canvas::load(&g).unwrap();
        let corner = g["layout"]["uno"].clone();
        let mut held = Placement {
            kind: "LED".into(),
            value: None,
            angle: 0,
            drag: false,
            slot: None,
            last: None,
            part: None,
            aim: None,
        };
        let over = c.diagram.parts["uno"].mid.to_vec2();
        c.aim(&g, &mut held, Some(over));
        let landing = held.aim.unwrap().1;
        c.place(&mut g, &mut held, over);
        assert_eq!((c.error.as_str(), &g["version"], &g["layout"]["uno"]), ("", &json!(2), &corner));
        assert_eq!(Some(c.diagram.parts["D1"].mid.to_vec2()), landing);
        assert!(stacked(&c).is_empty(), "{:?}", stacked(&c));
    }

    #[test]
    fn parts_that_grow_together_come_apart() {
        let (mut c, mut g) = canvas(&[("SENSORR1", "Resistor", [400, 40]), ("SENSORR2", "Resistor", [540, 40])]);
        c.select(Selection::from(["SENSORR1".into(), "SENSORR2".into()]));
        c.change_value(&mut g, "Resistor", "1");
        let mut c = Canvas::load(&g).unwrap();
        c.select(Selection::from(["SENSORR1".into(), "SENSORR2".into()]));
        c.change_value(&mut g, "Resistor", "123.456k");
        assert_eq!(c.error, "");
        assert!(stacked(&c).is_empty(), "{:?}", stacked(&c));
    }

    #[test]
    fn a_turned_group_shows_its_wires_and_lands_where_it_shows() {
        let (_, mut g) = canvas(&[("R1", "Resistor", [400, 40]), ("R2", "Resistor", [400, 120])]);
        g["wires"] = json!([["uno.D2", "R1.1"], ["uno.D3", "R2.1"], ["R2.2", "uno.GND"]]);
        let mut c = Canvas::load(&g).unwrap();
        c.select(Selection::from(["R1".into(), "R2".into()]));
        let start = hold(&mut c, "R1");
        c.gesture = Some(Gesture::Move { start, anchor: start, turns: 1 });
        c.drag(&mut g, start + vec2(100., 0.), false);
        let shown = c.preview.as_ref().unwrap().diagram.clone();
        assert!(shown.parts.values().flat_map(|part| &part.pins).all(|(pin, port)| shown.pins[pin] == *port));
        c.drag(&mut g, start + vec2(100., 0.), true);
        assert!(shown.pins == c.diagram.pins && shown.marks == c.diagram.marks);

        // A junction does not turn, but it is one of them.
        let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60]), ("J1", "Junction", [440, 80])]);
        c.select(Selection::from(["R1".into(), "J1".into()]));
        let start = hold(&mut c, "R1");
        c.gesture = Some(Gesture::Move { start, anchor: start, turns: 1 });
        c.drag(&mut g, start, false);
        let shown = c.preview.as_ref().unwrap().diagram.parts.clone();
        c.drag(&mut g, start, true);
        assert!(shown == c.diagram.parts);
    }

    #[test]
    fn a_landing_place_that_jumps_is_reached_soon_but_not_at_once() {
        let mut glide = Glide::default();
        let mut to = |x: f32, aside: bool| {
            glide.follow(Some((vec2(x, 0.), aside)), 1. / 60.);
            glide.off.x
        };
        // With the pointer, nothing lags.
        assert_eq!([to(0., false), to(20., false), to(40., false)], [0.; 3]);
        let first = to(140., true);
        assert!((-90. ..-20.).contains(&first), "{first}");
        assert!(to(140., true) > first);
        assert!((0..12).any(|_| to(140., true) == 0.), "it takes less than a quarter of a second");
        assert!(to(60., false) > 0., "also on the way back to the pointer");
        glide.follow(None, 0.);
        assert_eq!(glide.off, Vec2::ZERO);
    }

    #[test]
    fn a_copy_at_the_edge_stays_in_the_drawing() {
        let (mut c, mut g) = canvas(&[("R1", "Resistor", [400, 60])]);
        c.select(Selection::from(["R1".into()]));
        c.execute(&mut g, Command::Copy);
        for at in [pos2(4190., 300.), pos2(-9000., 9000.)] {
            c.edit(&mut g, |canvas, next| canvas.paste(next, Some(at)));
            assert_eq!(c.error, "");
            let mid = c.diagram.parts[c.selected.first().unwrap()].mid.to_vec2();
            assert_eq!(snap(mid, false), mid);
            assert!(mid.abs().max_elem() > EDGE - 200., "{mid:?}");
        }
        assert_eq!(c.diagram.parts.len(), 4);
    }

    #[test]
    fn parts_land_where_they_show_in_many_circuits() {
        for (n, (name, g)) in super::super::route::quality::circuits(7).into_iter().enumerate() {
            let mut c = Canvas::load(&g).unwrap();
            let mut g = c.info["graph"].clone();
            let ids: Vec<_> = c.diagram.parts.keys().cloned().collect();
            let own = |pairs: Vec<(&str, &str)>| -> std::collections::BTreeSet<_> {
                pairs.into_iter().map(|(a, b)| (a.to_owned(), b.to_owned())).collect()
            };
            for i in 0..6 {
                let step = n * 7 + i * 5;
                let held = &ids[step % ids.len()];
                c.select((0..=i % 3).map(|k| ids[(step + k * 2) % ids.len()].clone()).collect());
                let before = own(stacked(&c));
                let start = hold(&mut c, held);
                c.gesture = Some(Gesture::Move { start, anchor: start, turns: step as u64 % 4 });
                let to = c.diagram.parts[&ids[(step + 3) % ids.len()]].mid + vec2(13., -8.) * i as f32;
                c.drag(&mut g, to, false);
                let shown = c.preview.as_ref().map(|shown| (shown.landing, shown.diagram.clone()));
                c.drag(&mut g, to, true);
                let Some((Some(_), shown)) = shown else { continue };
                assert_eq!(c.error, "", "{name} {i}");
                assert!(shown.parts == c.diagram.parts, "{name} {i}: {:?}", c.selected);
                assert!(shown.pins == c.diagram.pins, "{name} {i}: {:?}", c.selected);
                assert!(own(stacked(&c)).is_subset(&before), "{name} {i}: {:?}", c.selected);
            }
        }
    }
}
