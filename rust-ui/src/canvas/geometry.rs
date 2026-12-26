//! Layout, hit tests and routing all operate in the same unscaled coordinates.
use super::{control, origin, rotate, supply, symbol, value::property};
use crate::canvas::route::{self, Path, Port};
use eframe::egui::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq)]
pub struct Part {
    pub kind: String,
    pub idle: symbol::IdleState,
    pub mid: Pos2,
    pub angle: u64,
    pub bounds: Rect,
    pub caption: String,
    pub label: Rect,
    pub name: Rect,
    pub value: Rect,
    pub pins: Vec<(String, Port)>,
}
impl Part {
    pub fn body(&self) -> Rect {
        self.bounds.union(self.label)
    }
    fn obstacles(&self) -> impl Iterator<Item = Rect> {
        std::iter::once(self.bounds.expand(10.)).chain(self.label.is_positive().then(|| self.label.expand(6.)))
    }
    fn new(g: &Value, info: &Value, id: &str, diagram: &Diagram) -> Self {
        let comp = &info["components"][id];
        let kind = comp["kind"].as_str().unwrap_or_default();
        let angle = g["rotations"][id].as_u64().unwrap_or_default();
        let labels = info["pins"][id].as_array().map_or(&[][..], Vec::as_slice);
        let kit = id == "uno" && labels.len() == 5;
        let half = if kit { 107. } else { symbol::offset(kind).y };
        let idle_base = symbol::State::idle(Some(&comp["value"]));
        let level = control::Level::of(comp);
        let saved = !info["graph"]["controls"][id].is_null();
        let idle = symbol::IdleState {
            lit: level.is_none() && control::start_position(comp) != 0,
            tint: idle_base.tint,
            setting: level.filter(|_| saved).map(|level| level.share(level.start.into())),
            grid: idle_base.grid,
        };

        let mid = (origin(g, id) + if kit { vec2(79., half) } else { symbol::offset(kind) }).to_pos2();
        let map = |x, y| mid + rotate(vec2(x, y), angle);
        let span = symbol::lead(kind);
        let mut pins = vec![];
        if id == "uno" && !kit {
            let (bounds, pins) = super::board::geometry(g, info, diagram, mid, angle);
            return Self {
                kind: kind.to_owned(),
                idle,
                mid,
                angle,
                bounds,
                caption: String::new(),
                label: Rect::NOTHING,
                name: Rect::NOTHING,
                value: Rect::NOTHING,
                pins,
            };
        }
        for (i, name) in labels.iter().enumerate() {
            let (at, direction) = if kit {
                (map(79., 51. - half + i as f32 * 34.), Vec2::X)
            } else {
                let (at, out) = symbol::terminal(kind, i, labels.len());
                (map(at.x, at.y), out)
            };
            pins.push((format!("{id}.{}", name.as_str().unwrap_or_default()), (at, rotate(direction, angle))));
        }
        let display = symbol::display_bounds(kind, Some(&comp["value"]));
        let bounds = if let Some(r) = display {
            Rect::from_two_pos(map(r.left(), r.top()), map(r.right(), r.bottom()))
        } else {
            match kind {
                _ if id == "uno" => Rect::from_two_pos(map(-79., -half), map(79., half)),
                "Junction" => Rect::from_center_size(mid, Vec2::splat(20.)),
                "Ground" => Rect::from_two_pos(map(-18., 0.), map(18., 21.)),
                _ if symbol::tall(kind) => Rect::from_two_pos(map(-span, -60.), map(span, 54.)),
                _ => {
                    let top = match kind {
                        "Buzzer" => 37.,
                        "LED" | "Photoresistor" | "Pushbutton" | "Limit switch" => 28.,
                        _ => 23.,
                    };
                    Rect::from_two_pos(map(-span, -top), map(span, if labels.len() == 3 { 32. } else { 18. }))
                }
            }
        };
        let mut part = Self {
            kind: kind.to_owned(),
            idle,
            mid,
            angle,
            bounds,
            caption: String::new(),
            label: Rect::NOTHING,
            name: Rect::NOTHING,
            value: Rect::NOTHING,
            pins,
        };
        if id == "uno" {
            return part;
        }
        // Labels show the reference designator and any value, never the
        // descriptive part name: SW1, GND1, R1 220 Ω, LED1 Red.
        let caption = match kind {
            "Junction" => String::new(),
            _ => property(kind).map(|q| q.display(comp)).unwrap_or_default(),
        };
        part.caption = if caption.is_empty() { id.into() } else { format!("{id}  {caption}") };
        // A 14 px monospace advance, in 1/64 px. Using a stable metric
        // keeps wire paths independent of display scale and zoom.
        const ADVANCE: f32 = 537. / 64.;
        let width = part.caption.chars().count() as f32 * ADVANCE + 4.;
        // The terminals of a display are at one end of it.
        let center = if display.is_some() { bounds.center() } else { mid };
        let left = if angle.is_multiple_of(180) == matches!(kind, "Ground" | symbol::OLED) {
            pos2(if angle == 270 { bounds.left() - width - 7. } else { bounds.right() + 7. }, center.y - 10.)
        } else {
            pos2(center.x - width / 2., if angle == 180 { bounds.bottom() + 4. } else { bounds.top() - 25. })
        };
        part.label = Rect::from_min_size(left, vec2(width, 21.));
        part.name = Rect::from_min_size(left + vec2(2., 0.), vec2(id.len() as f32 * ADVANCE, 21.));
        if !caption.is_empty() {
            part.value = Rect::from_min_max(part.name.right_top(), part.label.max - vec2(2., 0.));
        }
        part
    }
}
/// From a terminal to the middle of its name, for parts that show the names outside.
pub fn name_shift(label: &str, out: Vec2) -> Vec2 {
    if out.x == 0. {
        vec2(10. + 4. * label.len() as f32, 0.)
    } else {
        // Names of four letters and more would run into the body.
        vec2(out.x * (4.2 * label.len() as f32 - 12.6).max(0.), -14.)
    }
}

#[derive(Default, Clone)]
pub struct Diagram {
    pub parts: BTreeMap<String, Part>,
    pub pins: BTreeMap<String, Port>,
    pub wires: Vec<[String; 2]>,
    /// Whether the board uses the compact v2 layout.
    pub compact: bool,
    /// Board pin printed names that differ from their canonical label.
    pub pin_names: BTreeMap<String, String>,
    /// Parsed nets from `info["nets"]` and reverse index from pin to net index.
    pub nets: Vec<Vec<String>>,
    pub pin_net: BTreeMap<String, usize>,
    /// Pins on GND, 5 V or 3.3 V.
    pub(super) supplied: BTreeMap<String, &'static str>,
    /// The symbols on those pins.
    pub(super) marks: BTreeMap<String, supply::Mark>,
    /// Around each part with its symbols.
    pub(super) outlines: Vec<Rect>,
    /// Wires that the symbols replace.
    pub(super) hidden: BTreeSet<usize>,
}
// Only construct a diagram from desktop::describe or a position/rotation
// preview of that graph. Every wire then has two catalogued pins. Route
// indices are local to this wire order and are rebuilt on topology edits.
impl Diagram {
    pub fn new(g: &Value, info: &Value) -> Self {
        let mut diagram = Self { compact: info["graph"]["version"] == 2, ..Self::default() };
        if let Some(names) = info["pin_names"].as_object() {
            for (k, v) in names {
                if let Some(name) = v.as_str() {
                    diagram.pin_names.insert(k.clone(), name.to_owned());
                }
            }
        }
        for net in info["nets"].as_array().into_iter().flatten() {
            let pins: Vec<String> =
                net.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
            let idx = diagram.nets.len();
            for pin in &pins {
                diagram.pin_net.insert(pin.clone(), idx);
            }
            diagram.nets.push(pins);
        }
        // Place the board last so automatic placement can see actual terminal exits and labels.
        let ids = g["parts"].as_object().into_iter().flat_map(|m| m.keys());
        for id in ids.clone().filter(|id| *id != "uno").chain(ids.filter(|id| *id == "uno")) {
            let part = Part::new(g, info, id, &diagram);
            diagram.pins.extend(part.pins.iter().cloned());
            diagram.parts.insert(id.clone(), part);
        }
        for pair in g["wires"].as_array().into_iter().flatten() {
            if let (Some(a), Some(b)) = (pair[0].as_str(), pair[1].as_str()) {
                diagram.wires.push([a.into(), b.into()]);
            }
        }
        diagram.place_supplies(info);
        diagram
    }

    /// Rebuilds only the moved parts and supply symbols during a live drag preview, reusing untouched parts and topology.
    pub fn moved(&self, g: &Value, info: &Value, moved: &BTreeSet<String>) -> Self {
        let mut diagram = Self {
            compact: self.compact,
            pin_names: self.pin_names.clone(),
            nets: self.nets.clone(),
            pin_net: self.pin_net.clone(),
            wires: self.wires.clone(),
            supplied: self.supplied.clone(),
            ..Self::default()
        };
        let ids = g["parts"].as_object().into_iter().flat_map(|m| m.keys());
        for id in ids.clone().filter(|id| *id != "uno").chain(ids.filter(|id| *id == "uno")) {
            let part = if id != "uno"
                && !moved.contains(id)
                && let Some(prev) = self.parts.get(id)
            {
                prev.clone()
            } else {
                Part::new(g, info, id, &diagram)
            };
            diagram.pins.extend(part.pins.iter().cloned());
            diagram.parts.insert(id.clone(), part);
        }
        diagram.place_supplies_known(info);
        diagram
    }
    /// Everything that is drawn.
    pub fn area(&self, routes: &Routes) -> Rect {
        let parts = self.parts.values().map(Part::body).chain(self.marks.values().map(|mark| mark.area));
        let area = parts.fold(Rect::NOTHING, Rect::union);
        routes.paths.iter().flatten().fold(area, |r, &pt| r.union(Rect::from_pos(pt)))
    }
    pub fn hit(&self, p: Pos2) -> Option<String> {
        self.pins
            .iter()
            .filter(|(_, (at, _))| at.distance(p) <= 13.)
            .min_by(|(_, a), (_, b)| a.0.distance_sq(p).total_cmp(&b.0.distance_sq(p)))
            .map(|(name, _)| name.clone())
    }
    pub fn body(&self, p: Pos2) -> Option<String> {
        self.parts.iter().find(|(_, s)| s.body().contains(p)).map(|(id, _)| id.clone())
    }
}

#[derive(Default, Clone)]
pub struct Routes {
    pub paths: Vec<Path>,
    pub branches: Vec<(String, Pos2)>,
    /// Bounding box of each routed wire path (for fast viewport culling and hit-testing).
    pub bounds: Vec<Rect>,
    /// Whether each wire intersects any other wire (used to skip crossing-gap halos when clear).
    pub crosses: Vec<bool>,
    order: Vec<usize>,
    previous: Vec<Path>,
    done: usize,
    // Ranks in the first pass, ordered shortest wire first.
    retry: BTreeSet<usize>,
    /// Live drag preview skips background wire retries; dropping runs full canonical routing.
    preview: bool,
}

/// Static obstacles shared across all wire routes within a single `advance` call.
struct RouteObstacles<'a> {
    parts: Vec<(&'a str, bool, Vec<Rect>)>,
    marks: Vec<(&'a str, Vec<Rect>)>,
    outlines: Vec<Rect>,
}

impl<'a> RouteObstacles<'a> {
    fn new(d: &'a Diagram) -> Self {
        let mut parts = Vec::with_capacity(d.parts.len());
        let mut all_part_obs: Vec<Rect> = Vec::with_capacity(d.parts.len() * 2);
        for (id, part) in &d.parts {
            let free_single = part.pins.len() == 1 && part.pins[0].1.1 == Vec2::ZERO;
            let obs: Vec<Rect> = part.obstacles().collect();
            all_part_obs.extend(obs.iter().copied());
            parts.push((id.as_str(), free_single, obs));
        }
        let mut marks = Vec::with_capacity(d.marks.len());
        for (pin, mark) in &d.marks {
            marks.push((pin.as_str(), mark.covers.iter().map(|r| r.expand(supply::CLEAR)).collect()));
        }
        let mut outlines = Vec::with_capacity(all_part_obs.len() + d.outlines.len());
        outlines.extend(all_part_obs);
        outlines.extend(&d.outlines);
        Self { parts, marks, outlines }
    }
}

impl Routes {
    pub fn is_preview(&self) -> bool {
        self.preview
    }
    pub fn new(d: &Diagram) -> Self {
        let mut order: Vec<_> = (0..d.wires.len()).filter(|i| !d.hidden.contains(i)).collect();
        order.sort_by_cached_key(|&i| {
            let [a, b] = &d.wires[i];
            let gap = (d.pins[a].0 - d.pins[b].0).abs();
            (gap.x + gap.y).to_bits()
        });
        Self { paths: vec![vec![]; d.wires.len()], order, ..Self::default() }
    }
    pub fn moved(&self, d: &Diagram, translate: Option<Vec2>) -> Self {
        if let Some(delta) = translate
            && self.done == self.order.len()
            && self.retry.is_empty()
        {
            let mut shifted = self.clone();
            for point in shifted.paths.iter_mut().flatten() {
                *point += delta;
            }
            for (_, at) in &mut shifted.branches {
                *at += delta;
            }
            for rect in &mut shifted.bounds {
                if rect.is_finite() {
                    *rect = rect.translate(delta);
                }
            }
            return shifted;
        }
        let mut next = Self::new(d);
        next.previous.clone_from(&self.paths);
        next
    }
    /// Keeps unaffected wires intact during a live drag preview, re-routing only wires whose endpoints,
    /// visibility, shared trunks, or obstacle clearance changed.
    pub fn moved_preview(&self, old: &Diagram, d: &Diagram) -> Self {
        if old.wires != d.wires || self.paths.len() != d.wires.len() {
            return self.moved(d, None);
        }
        let mut changed_obs = vec![];
        for (id, part) in &d.parts {
            if old.parts.get(id) != Some(part) {
                changed_obs.extend(part.obstacles());
            }
        }
        for (pin, mark) in &d.marks {
            if old.marks.get(pin) != Some(mark) {
                changed_obs.extend(mark.covers.iter().map(|r| r.expand(supply::CLEAR)));
            }
        }
        let hits_changed = |path: &[Pos2]| {
            path.windows(2).any(|edge| {
                let run = Rect::from_two_pos(edge[0], edge[1]);
                changed_obs.iter().any(|r| r.shrink(0.001).intersects(run))
            })
        };
        let mut dirty = vec![false; d.wires.len()];
        let mut dirty_pins = BTreeSet::<&str>::new();
        for (i, [a, b]) in d.wires.iter().enumerate() {
            let now_hidden = d.hidden.contains(&i);
            let was_hidden = old.hidden.contains(&i);
            if now_hidden != was_hidden {
                dirty[i] = true;
                dirty_pins.insert(a.as_str());
                dirty_pins.insert(b.as_str());
                continue;
            }
            if now_hidden {
                continue;
            }
            if self.paths[i].len() < 2
                || old.pins.get(a) != d.pins.get(a)
                || old.pins.get(b) != d.pins.get(b)
                || hits_changed(&self.paths[i])
            {
                dirty[i] = true;
                dirty_pins.insert(a.as_str());
                dirty_pins.insert(b.as_str());
            }
        }
        // Any wire sharing a pin with a dirty wire joins it so shared trunks and branch dots stay exact.
        loop {
            let mut grew = false;
            for (i, [a, b]) in d.wires.iter().enumerate() {
                if !dirty[i]
                    && !d.hidden.contains(&i)
                    && (dirty_pins.contains(a.as_str()) || dirty_pins.contains(b.as_str()))
                {
                    dirty[i] = true;
                    dirty_pins.insert(a.as_str());
                    dirty_pins.insert(b.as_str());
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let mut paths = vec![vec![]; d.wires.len()];
        let mut order = Vec::with_capacity(d.wires.len());
        let mut todo = vec![];
        for i in 0..d.wires.len() {
            if d.hidden.contains(&i) {
                continue;
            }
            if dirty[i] {
                todo.push(i);
            } else {
                paths[i].clone_from(&self.paths[i]);
                order.push(i);
            }
        }
        let done = order.len();
        todo.sort_by_cached_key(|&i| {
            let [a, b] = &d.wires[i];
            let gap = (d.pins[a].0 - d.pins[b].0).abs();
            (gap.x + gap.y).to_bits()
        });
        order.extend(todo);
        let branches =
            self.branches.iter().filter(|(pin, _)| !dirty_pins.contains(pin.as_str())).cloned().collect();
        let mut next = Self {
            paths,
            branches,
            bounds: vec![],
            crosses: vec![],
            order,
            previous: self.paths.clone(),
            done,
            retry: BTreeSet::new(),
            preview: true,
        };
        if next.done == next.order.len() {
            next.finish_meta(d);
        }
        next
    }
    fn finish_meta(&mut self, d: &Diagram) {
        self.bounds = self
            .paths
            .iter()
            .map(|path| if path.len() < 2 { Rect::NOTHING } else { Rect::from_points(path) })
            .collect();
        let mut crosses = vec![false; self.paths.len()];
        for i in 0..self.paths.len() {
            if self.paths[i].len() < 2 {
                continue;
            }
            let bi = self.bounds[i];
            for j in (i + 1)..self.paths.len() {
                if self.paths[j].len() < 2 || !bi.intersects(self.bounds[j]) {
                    continue;
                }
                if d.wires[i].iter().any(|p| d.wires[j].contains(p)) {
                    continue;
                }
                if route::intersections(&self.paths[i], &self.paths[j]) > 0 {
                    crosses[i] = true;
                    crosses[j] = true;
                }
            }
        }
        self.crosses = crosses;
    }
    pub fn unchanged(&self, old: &Diagram, d: &Diagram) -> bool {
        old.wires == d.wires
            && old.marks == d.marks
            && old.parts.iter().all(|(id, p)| d.parts.get(id) == Some(p))
            && d.parts.iter().filter(|(id, _)| !old.parts.contains_key(*id)).all(|(_, p)| {
                p.obstacles().all(|r| {
                    self.paths.iter().all(|path| {
                        path.windows(2)
                            .all(|edge| !r.shrink(0.001).intersects(Rect::from_two_pos(edge[0], edge[1])))
                    })
                })
            })
    }
    fn route(&self, d: &Diagram, cache: &RouteObstacles<'_>, scratch: &mut route::Scratch, i: usize) -> Path {
        let pair = &d.wires[i];
        let mut own_skip = false;
        for &(id, free_single, _) in &cache.parts {
            if free_single && pair.iter().any(|p| p.split_once('.').is_some_and(|(k, _)| k == id)) {
                own_skip = true;
                break;
            }
        }
        let mut obstacles = Vec::with_capacity(cache.outlines.len() + cache.marks.len() * 3);
        let mut outlines_buf;
        let outlines: &[Rect] = if own_skip {
            for (id, free_single, obs) in &cache.parts {
                let own = *free_single && pair.iter().any(|p| p.split_once('.').is_some_and(|(k, _)| k == *id));
                obstacles.extend(obs.iter().skip(usize::from(own)).copied());
            }
            outlines_buf = Vec::with_capacity(obstacles.len() + d.outlines.len());
            outlines_buf.extend(&obstacles);
            outlines_buf.extend(&d.outlines);
            &outlines_buf
        } else {
            for (_, _, obs) in &cache.parts {
                obstacles.extend(obs.iter().copied());
            }
            &cache.outlines
        };
        for (pin, covers) in &cache.marks {
            if !pair.iter().any(|p| p == pin) {
                obstacles.extend(covers.iter().copied());
            }
        }
        // Later wires have fixed pin exits too. Keep the first route
        // from taking the only lane out of an unrelated terminal.
        let leads: Vec<_> = self.order[self.done..]
            .iter()
            .flat_map(|&j| &d.wires[j])
            .filter(|pin| !pair.contains(pin))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|pin| {
                let (at, dir) = d.pins[pin];
                (dir != Vec2::ZERO).then_some([at, at + dir * route::PITCH])
            })
            .collect();
        let tracks: Vec<_> = self.order[..self.done]
            .iter()
            .filter(|&&j| i != j)
            .map(|&j| (self.paths[j].as_slice(), d.wires[j].iter().any(|pin| pair.contains(pin))))
            .chain(leads.iter().map(|lead| (lead.as_slice(), false)))
            .collect();
        route::path_with(
            d.pins[&pair[0]],
            d.pins[&pair[1]],
            &obstacles,
            outlines,
            &tracks,
            self.previous.get(i).map(Vec::as_slice).unwrap_or_default(),
            if self.preview { 32 } else { 80 },
            scratch,
        )
    }

    fn add_wire(&mut self, d: &Diagram, cache: &RouteObstacles<'_>, scratch: &mut route::Scratch, i: usize) {
        let pair = &d.wires[i];
        let mut path = self.route(d, cache, scratch, i);
        // Start at each endpoint in turn. Two reversals restore pair order.
        for pin in pair {
            let tree = self.order[..self.done].iter().filter_map(|&j| {
                d.wires[j].contains(pin).then_some((self.paths[j].as_slice(), &d.wires[j][1] == pin))
            });
            route::join(&mut path, tree);
            path.reverse();
        }
        self.paths[i] = path;
        for (rank, &j) in self.order[..self.done].iter().enumerate() {
            if let Some(pin) = pair.iter().find(|pin| d.wires[j].contains(pin)) {
                let oriented = |k: usize| route::oriented(&self.paths[k], &d.wires[k][1] == pin);
                if let Some(pt) = route::branch(oriented(i), oriented(j))
                    && !self.branches.iter().any(|(id, at)| id == pin && *at == pt)
                {
                    self.branches.push((pin.clone(), pt));
                }
            } else if !self.preview && route::intersections(&self.paths[i], &self.paths[j]) != 0 {
                self.retry.insert(rank);
            }
        }
        self.done += 1;
    }

    // Give earlier wires one chance to move around later ones. Keep shared
    // trunks fixed so existing branches remain attached.
    fn reconsider(&mut self, d: &Diagram, cache: &RouteObstacles<'_>, scratch: &mut route::Scratch, i: usize) {
        if d.wires.iter().enumerate().any(|(j, pair)| i != j && pair.iter().any(|pin| d.wires[i].contains(pin))) {
            return;
        }
        let conflicts = |path: &[Pos2]| {
            self.paths
                .iter()
                .enumerate()
                .filter(|(j, _)| i != *j)
                .map(|(_, other)| route::intersections(path, other))
                .sum::<usize>()
        };
        let before = conflicts(&self.paths[i]);
        if before != 0 {
            let candidate = self.route(d, cache, scratch, i);
            if conflicts(&candidate) < before {
                self.paths[i] = candidate;
            }
        }
    }

    // Yield between searches so a large plan cannot monopolize a frame.
    pub fn advance(&mut self, d: &Diagram) -> bool {
        if self.done >= self.order.len() && self.retry.is_empty() {
            if self.bounds.len() != self.paths.len() {
                self.finish_meta(d);
            }
            return false;
        }
        let cache = RouteObstacles::new(d);
        let mut scratch = route::Scratch::default();
        let budget = Duration::from_millis(if self.preview { 4 } else { 8 });
        let start = Instant::now();
        while self.done < self.order.len() || !self.retry.is_empty() {
            if let Some(&i) = self.order.get(self.done) {
                self.add_wire(d, &cache, &mut scratch, i);
            } else if let Some(rank) = self.retry.pop_first() {
                self.reconsider(d, &cache, &mut scratch, self.order[rank]);
            }
            if start.elapsed() > budget {
                break;
            }
        }
        let pending = self.done < self.order.len() || !self.retry.is_empty();
        if !pending {
            self.previous.clear();
            self.finish_meta(d);
        }
        pending
    }
}

#[test]
fn rgb_reference() {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::Canvas::load(&graph).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}

    // Compact Uno in fixtures/multi.json, successive elbow coordinates along alternating axes.
    // Symbols replace the wires without a path.
    let expected: &[Option<&[f32]>] = &[
        Some(&[25., 334., 147.14844, 416.]),
        Some(&[41., 136.]),
        None,
        None,
        Some(&[176.5, 162.]),
        Some(&[]),
        None,
        Some(&[13., 20., 432., 84.]),
        None,
        Some(&[567., 244., 451., 216.]),
        None,
        None,
        Some(&[444., 136.]),
        Some(&[]),
        Some(&[555., 162., 432., 110.]),
        Some(&[208., 188.]),
        None,
    ];
    assert_eq!(canvas.routes.paths.len(), expected.len());
    for (i, steps) in expected.iter().enumerate() {
        let [a, b] = &canvas.diagram.wires[i];
        let Some(steps) = steps else {
            assert!(canvas.routes.paths[i].is_empty(), "{a} to {b}");
            continue;
        };
        let mut at = canvas.diagram.pins[a].0;
        let mut points = vec![at];
        for (k, &v) in steps.iter().enumerate() {
            at[k % 2] = v;
            points.push(at);
        }
        points.push(canvas.diagram.pins[b].0);
        assert_eq!(canvas.routes.paths[i], points, "{a} to {b}");
    }
    assert_eq!(canvas.routes.branches, [("a.A".to_owned(), pos2(41., 86.))]);
}

#[test]
fn rgb_crossings_are_straight_and_clear_of_bends() {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::Canvas::load(&graph).unwrap();
    let d = &canvas.diagram;
    let routes = &mut canvas.routes;
    while routes.advance(d) {}

    let mut crossings = BTreeSet::new();
    for (i, pair) in d.wires.iter().enumerate() {
        for j in 0..i {
            if pair.iter().any(|pin| d.wires[j].contains(pin)) {
                continue;
            }
            let mut count = 0;
            for a in routes.paths[i].windows(2) {
                for b in routes.paths[j].windows(2) {
                    let first = Rect::from_two_pos(a[0], a[1]);
                    let second = Rect::from_two_pos(b[0], b[1]);
                    if first.intersects(second) {
                        assert_ne!(first.width() == 0., second.width() == 0.);
                        let at = first.intersect(second).min;
                        for point in a.iter().chain(b) {
                            assert!(point.distance(at) >= route::PITCH, "{pair:?} and {:?} at {at:?}", d.wires[j]);
                        }
                        assert!(routes.branches.iter().all(|(_, p)| p.distance(at) >= route::PITCH));
                        crossings.insert((at.x.to_bits(), at.y.to_bits()));
                        count += 1;
                    }
                }
            }
            assert!(count <= 1, "{pair:?} and {:?} cross twice", d.wires[j]);
        }
    }
    assert_eq!(crossings.len(), 2);
}

#[test]
fn moving_the_whole_design_and_adding_a_clear_part_preserve_routes() {
    let mut graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::Canvas::load(&graph).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}
    let before = canvas.routes.paths.clone();
    canvas.execute(&mut graph, super::Command::SelectAll);
    let start = canvas.diagram.parts["r1"].mid;
    canvas.free = true;
    canvas.gesture = Some(super::Gesture::Move { start, anchor: start, turns: 0 });
    let shift = vec2(-13., 21.);
    canvas.drag(&mut graph, start + shift, false);
    canvas.drag(&mut graph, start + shift, true);
    let mut next = graph.clone();
    canvas.add(&mut next, "Capacitor", None, vec2(1400., 890.), 0);
    canvas.apply(&mut graph, &next, true).unwrap();
    assert_eq!(canvas.routes.done, before.iter().filter(|path| !path.is_empty()).count());
    for (i, path) in before.iter().enumerate() {
        let translated: Vec<_> = path.iter().map(|&p| p + shift).collect();
        assert_eq!(canvas.routes.paths[i], translated);
    }
}

#[test]
fn board_pin_targets_are_distinct_and_inside_the_rotated_board() {
    let mut g = crate::project::Project::new("Circuit").graph.unwrap();
    for (id, count) in [
        ("uno", 20),
        ("nano168", 20),
        ("mega2560", 70),
        ("micro", 24),
        ("esp32", 35),
        ("esp32s2", 43),
        ("esp32s3", 45),
        ("esp32c3", 22),
        ("esp32c6", 31),
        ("xiao-s3", 11),
        ("nano-esp32", 22),
        ("nodemcu", 11),
        ("esp8266", 11),
    ] {
        g.as_object_mut().unwrap().remove("board_slots");
        g["parts"]["uno"] = serde_json::json!(embedded_lab::desktop::wiring_kind(id));
        // Explicitly expose every GPIO, including digital aliases, for this dense layout test.
        let prefix = embedded_lab::desktop::family(id).unwrap().pin_prefix();
        let mut map = super::board::Slots::new();
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&g).unwrap()).unwrap();
        for (i, label) in info["pins"]["uno"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with(prefix))
            .enumerate()
        {
            map.insert(label.into(), (1 + i / 2) as i8 * if i % 2 == 0 { 1 } else { -1 });
        }
        g["board_slots"] = serde_json::json!(map);
        for angle in [0, 90, 180, 270] {
            g["rotations"] = serde_json::json!({"uno":angle});
            let canvas = super::Canvas::load(&g).unwrap();
            let diagram = &canvas.diagram;
            let prefix = format!("uno.{prefix}");
            let names: Vec<_> = diagram.pins.keys().filter(|name| name.starts_with(&prefix)).cloned().collect();
            assert_eq!(names.len(), count);
            for name in names {
                let pt = diagram.pins[&name].0;
                assert!(diagram.parts["uno"].bounds.contains(pt));
                assert_eq!(diagram.hit(pt), Some(name));
            }
        }
    }
}

#[test]
fn drag_preview_keeps_unaffected_wires_and_tracks_crossings() {
    let g = serde_json::json!({"version":2,
        "parts":{"uno":"Uno Rev3","r1":"Resistor","a":"LED","r2":"Resistor","b":"LED"},
        "layout":{"uno":[0,0],"r1":[300,-120],"a":[460,-120],"r2":[300,120],"b":[460,120]},
        "wires":[["uno.D2","r1.1"],["r1.2","a.A"],["a.K","uno.GND"],["uno.D3","r2.1"],["r2.2","b.A"],["b.K","uno.GND"]]});
    let mut canvas = super::Canvas::load(&g).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}
    assert_eq!(canvas.routes.crosses.len(), canvas.diagram.wires.len());
    assert!(canvas.routes.crosses.iter().all(|&c| !c), "parallel non-crossing wires need no crossing halo");

    let untouched = canvas.diagram.wires.iter().position(|w| w.contains(&"r2.2".into())).unwrap();
    let before = canvas.routes.paths[untouched].clone();
    let mut moved_g = g.clone();
    moved_g["layout"]["r1"] = serde_json::json!([340, -120]);
    let next_d = canvas.diagram.moved(&moved_g, &canvas.info, &BTreeSet::from(["r1".into()]));
    let mut preview = canvas.routes.moved_preview(&canvas.diagram, &next_d);
    assert_eq!(preview.paths[untouched], before, "unaffected wire stays routed immediately");
    while preview.advance(&next_d) {}
    assert_eq!(preview.paths[untouched], before);
    let moved_wire = next_d.wires.iter().position(|w| w.contains(&"r1.1".into())).unwrap();
    let [a, b] = &next_d.wires[moved_wire];
    assert_eq!(
        (preview.paths[moved_wire].first().copied(), preview.paths[moved_wire].last().copied()),
        (Some(next_d.pins[a].0), Some(next_d.pins[b].0))
    );
    assert!(preview.is_preview());

    // Dropping a dragged part replaces preview routes with canonical full routes.
    let mut g_drop = g.clone();
    let start = canvas.diagram.parts["r1"].mid;
    canvas.gesture = Some(super::Gesture::Move { start, anchor: start, turns: 0 });
    canvas.select(super::Selection::from(["r1".into()]));
    canvas.drag(&mut g_drop, start + vec2(40., 0.), false);
    assert!(canvas.preview.as_ref().unwrap().2.is_preview());
    canvas.drag(&mut g_drop, start + vec2(40., 0.), true);
    assert!(canvas.preview.is_none());
    assert!(!canvas.routes.is_preview(), "dropping must switch back to canonical routing");
    while canvas.routes.advance(&canvas.diagram) {}
    assert!(!canvas.routes.is_preview());
}
