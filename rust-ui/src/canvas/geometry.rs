//! Layout, hit tests and routing all operate in the same unscaled coordinates.
use super::{origin, rotate, supply, symbol, value::property};
use crate::canvas::route::{self, Path, Port};
use eframe::egui::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq)]
pub struct Part {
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

        let mid = (origin(g, id) + if kit { vec2(79., half) } else { symbol::offset(kind) }).to_pos2();
        let map = |x, y| mid + rotate(vec2(x, y), angle);
        let span = symbol::lead(kind);
        let mut pins = vec![];
        if id == "uno" && !kit {
            let (bounds, pins) = super::board::geometry(g, info, diagram, mid, angle);
            return Self {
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
        let mut diagram = Self::default();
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
    order: Vec<usize>,
    previous: Vec<Path>,
    done: usize,
    // Ranks in the first pass, ordered shortest wire first.
    retry: BTreeSet<usize>,
}
impl Routes {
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
            return shifted;
        }
        let mut next = Self::new(d);
        next.previous.clone_from(&self.paths);
        next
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
    fn route(&self, d: &Diagram, i: usize) -> Path {
        let pair = &d.wires[i];
        let mut obstacles: Vec<_> = d
            .parts
            .iter()
            .flat_map(|(id, part)| {
                let own = part.pins.len() == 1
                    && part.pins[0].1.1 == Vec2::ZERO
                    && pair.iter().any(|p| p.split_once('.').is_some_and(|(k, _)| k == id));
                part.obstacles().skip(usize::from(own))
            })
            .collect();
        let outlines: Vec<_> = obstacles.iter().chain(&d.outlines).copied().collect();
        let marks = d.marks.iter().filter(|(pin, _)| !pair.contains(pin));
        obstacles.extend(marks.flat_map(|(_, mark)| mark.covers.iter().map(|r| r.expand(supply::CLEAR))));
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
        route::path(
            d.pins[&pair[0]],
            d.pins[&pair[1]],
            &obstacles,
            &outlines,
            &tracks,
            self.previous.get(i).map(Vec::as_slice).unwrap_or_default(),
        )
    }

    fn add_wire(&mut self, d: &Diagram, i: usize) {
        let pair = &d.wires[i];
        let mut path = self.route(d, i);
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
            } else if route::intersections(&self.paths[i], &self.paths[j]) != 0 {
                self.retry.insert(rank);
            }
        }
        self.done += 1;
    }

    // Give earlier wires one chance to move around later ones. Keep shared
    // trunks fixed so existing branches remain attached.
    fn reconsider(&mut self, d: &Diagram, i: usize) {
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
            let candidate = self.route(d, i);
            if conflicts(&candidate) < before {
                self.paths[i] = candidate;
            }
        }
    }

    // Yield between searches so a large plan cannot monopolize a frame.
    pub fn advance(&mut self, d: &Diagram) -> bool {
        let start = Instant::now();
        while self.done < self.order.len() || !self.retry.is_empty() {
            if let Some(&i) = self.order.get(self.done) {
                self.add_wire(d, i);
            } else if let Some(rank) = self.retry.pop_first() {
                self.reconsider(d, self.order[rank]);
            }
            if start.elapsed() > Duration::from_millis(8) {
                break;
            }
        }
        let pending = self.done < self.order.len() || !self.retry.is_empty();
        if !pending {
            self.previous.clear();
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
