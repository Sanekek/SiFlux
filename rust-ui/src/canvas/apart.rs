//! Keeps parts apart. What would stand on others goes to the nearest free place.
use super::{
    geometry::Part,
    tidy::{areas, covers},
    *,
};

/// Between two parts, so that a wire fits through.
const GAP: f32 = 12.;
/// How many steps the search goes to each side.
const REACH: i32 = 31;
/// Another side has to be this much closer before the place jumps there.
const HOLD: f32 = 40.;
/// Up to here a place is on the same side as the last one.
const NEAR: f32 = 3. * GRID;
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
        let steps = if far { &[GRID, 4. * GRID, 16. * GRID][..] } else { &[GRID] };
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
    way - vec2(over.x.signum() * (over.x.abs() / GRID).ceil(), over.y.signum() * (over.y.abs() / GRID).ceil())
        * GRID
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
mod tests;
