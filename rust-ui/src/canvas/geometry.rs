//! Layout, hit tests and routing all operate in the same unscaled coordinates.
use super::{origin, rotate, symbol, value::property};
use crate::route::{self, Path, Port};
use eframe::egui::*;
use serde_json::Value;
use std::{
    collections::BTreeMap,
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
        std::iter::once(self.bounds.expand(10.))
            .chain(self.label.is_positive().then(|| self.label.expand(6.)))
    }
    fn new(g: &Value, info: &Value, id: &str) -> Self {
        let comp = &info["components"][id];
        let kind = comp["kind"].as_str().unwrap_or_default();
        let angle = g["rotations"][id].as_u64().unwrap_or_default();
        let labels = info["pins"][id].as_array().map_or(&[][..], Vec::as_slice);
        let kit = id == "uno" && labels.len() == 5;
        let half = if kit { 107. } else { 183. };
        let mid = (origin(g, id)
            + if kit {
                vec2(79., half)
            } else {
                symbol::offset(kind)
            })
        .to_pos2();
        let map = |x, y| mid + rotate(vec2(x, y), angle);
        let span = symbol::lead(kind);
        let mut pins = vec![];
        for (i, name) in labels.iter().enumerate() {
            let (at, direction) = if id == "uno" {
                let side = if i < 12 { 1. } else { -1. };
                (
                    map(
                        side * 79.,
                        51. - half + (i % 12) as f32 * if kit { 34. } else { 27. },
                    ),
                    vec2(side, 0.),
                )
            } else if kind == "Junction" {
                (mid, Vec2::ZERO)
            } else if kind == "Ground" {
                (mid, -Vec2::Y)
            } else if labels.len() == 3 && i == 1 {
                (map(0., 32.), Vec2::Y)
            } else {
                let side = if i == 0 { -1. } else { 1. };
                (map(span * side, 0.), vec2(side, 0.))
            };
            pins.push((
                format!("{id}.{}", name.as_str().unwrap_or_default()),
                (at, rotate(direction, angle)),
            ));
        }
        let bounds = match kind {
            "Uno Rev3" => Rect::from_two_pos(map(-79., -half), map(79., half)),
            "Junction" => Rect::from_center_size(mid, Vec2::splat(20.)),
            "Ground" => Rect::from_two_pos(map(-18., 0.), map(18., 21.)),
            _ => {
                let top = match kind {
                    "Buzzer" => 37.,
                    "LED" | "Photoresistor" | "Pushbutton" => 28.,
                    _ => 23.,
                };
                Rect::from_two_pos(
                    map(-span, -top),
                    map(span, if labels.len() == 3 { 32. } else { 18. }),
                )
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
        let original = g["parts"][id].as_str().unwrap_or_default();
        let setting = property(kind).map(|q| q.display(comp)).unwrap_or_default();
        let caption = match kind {
            "Junction" => String::new(),
            "LED" => format!("{setting} LED"),
            "Potentiometer" if !setting.is_empty() => format!("Pot {setting}"),
            _ if !setting.is_empty() && original != "10 kΩ pull-up" => setting,
            _ => original.into(),
        };
        part.caption = if caption.is_empty() {
            id.into()
        } else {
            format!("{id}  {caption}")
        };
        // Qt's 14 px monospace advance, in 1/64 px. Using a stable metric
        // keeps wire paths independent of display scale and zoom.
        const ADVANCE: f32 = 537. / 64.;
        let width = part.caption.chars().count() as f32 * ADVANCE + 4.;
        let left = if angle.is_multiple_of(180) == (kind == "Ground") {
            pos2(
                if angle == 270 {
                    bounds.left() - width - 7.
                } else {
                    bounds.right() + 7.
                },
                mid.y - 10.,
            )
        } else {
            pos2(
                mid.x - width / 2.,
                if angle == 180 {
                    bounds.bottom() + 4.
                } else {
                    bounds.top() - 25.
                },
            )
        };
        part.label = Rect::from_min_size(left, vec2(width, 21.));
        part.name = Rect::from_min_size(left + vec2(2., 0.), vec2(id.len() as f32 * ADVANCE, 21.));
        if !caption.is_empty() {
            part.value = Rect::from_min_max(part.name.right_top(), part.label.max - vec2(2., 0.));
        }
        part
    }
}
#[derive(Default, Clone)]
pub struct Diagram {
    pub parts: BTreeMap<String, Part>,
    pub pins: BTreeMap<String, Port>,
    pub wires: Vec<[String; 2]>,
}
// Only construct a diagram from desktop::describe or a position/rotation
// preview of that graph. Every wire then has two catalogued pins. Route
// indices are local to this wire order and are rebuilt on topology edits.
impl Diagram {
    pub fn new(g: &Value, info: &Value) -> Self {
        let mut diagram = Self::default();
        for id in g["parts"].as_object().into_iter().flat_map(|m| m.keys()) {
            let part = Part::new(g, info, id);
            diagram.pins.extend(part.pins.iter().cloned());
            diagram.parts.insert(id.clone(), part);
        }
        for pair in g["wires"].as_array().into_iter().flatten() {
            if let (Some(a), Some(b)) = (pair[0].as_str(), pair[1].as_str()) {
                diagram.wires.push([a.into(), b.into()]);
            }
        }
        diagram
    }
    pub fn hit(&self, p: Pos2) -> Option<String> {
        self.pins
            .iter()
            .filter(|(_, (at, _))| at.distance(p) <= 13.)
            .min_by(|(_, a), (_, b)| a.0.distance_sq(p).total_cmp(&b.0.distance_sq(p)))
            .map(|(name, _)| name.clone())
    }
    pub fn body(&self, p: Pos2) -> Option<String> {
        self.parts
            .iter()
            .find(|(_, s)| s.body().contains(p))
            .map(|(id, _)| id.clone())
    }
}

#[derive(Default, Clone)]
pub struct Routes {
    pub paths: Vec<Path>,
    pub branches: Vec<(String, Pos2)>,
    order: Vec<usize>,
    previous: Vec<Path>,
    done: usize,
}
impl Routes {
    pub fn new(d: &Diagram) -> Self {
        let mut order: Vec<_> = (0..d.wires.len()).collect();
        order.sort_by_cached_key(|&i| {
            let [a, b] = &d.wires[i];
            let gap = (d.pins[a].0 - d.pins[b].0).abs();
            (gap.x + gap.y).to_bits()
        });
        Self {
            paths: vec![vec![]; order.len()],
            order,
            ..Self::default()
        }
    }
    pub fn moved(&self, d: &Diagram, translate: Option<Vec2>) -> Self {
        if let Some(delta) = translate
            && self.done == self.order.len()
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
            && old.parts.iter().all(|(id, p)| d.parts.get(id) == Some(p))
            && d.parts
                .iter()
                .filter(|(id, _)| !old.parts.contains_key(*id))
                .all(|(_, p)| {
                    p.obstacles().all(|r| {
                        self.paths.iter().all(|path| {
                            path.windows(2).all(|edge| {
                                !r.shrink(0.001)
                                    .intersects(Rect::from_two_pos(edge[0], edge[1]))
                            })
                        })
                    })
                })
    }
    // Yield between searches so a large plan cannot monopolize a frame.
    pub fn advance(&mut self, d: &Diagram) -> bool {
        let start = Instant::now();
        while let Some(&i) = self.order.get(self.done) {
            let pair = &d.wires[i];
            let obstacles: Vec<_> = d
                .parts
                .iter()
                .flat_map(|(id, part)| {
                    let own = part.pins.len() == 1
                        && part.pins[0].1.1 == Vec2::ZERO
                        && pair
                            .iter()
                            .any(|p| p.split_once('.').is_some_and(|(k, _)| k == id));
                    part.obstacles().skip(usize::from(own))
                })
                .collect();
            let tracks: Vec<_> = self.order[..self.done]
                .iter()
                .map(|&j| {
                    (
                        self.paths[j].as_slice(),
                        d.wires[j].iter().any(|pin| pair.contains(pin)),
                    )
                })
                .collect();
            self.paths[i] = route::path(
                d.pins[&pair[0]],
                d.pins[&pair[1]],
                &obstacles,
                &tracks,
                self.previous.get(i).map(Vec::as_slice).unwrap_or_default(),
            );
            for &j in &self.order[..self.done] {
                for pin in pair.iter().filter(|p| d.wires[j].contains(p)) {
                    let oriented = |k: usize| {
                        let mut line = self.paths[k].clone();
                        if &d.wires[k][1] == pin {
                            line.reverse()
                        }
                        line
                    };
                    if let Some(pt) = route::branch(&oriented(i), &oriented(j))
                        && !self.branches.contains(&(pin.clone(), pt))
                    {
                        self.branches.push((pin.clone(), pt));
                    }
                }
            }
            self.done += 1;
            if start.elapsed() > Duration::from_millis(8) {
                break;
            }
        }
        if self.done == self.order.len() {
            self.previous.clear();
        }
        self.done < self.order.len()
    }
}

#[test]
fn rgb_reference() {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::Canvas::load(&graph).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}

    // Interior coordinates from Qt Board::routeWires on fixtures/multi.json.
    // Each entry lists successive elbow coordinates along alternating axes.
    let expected: &[&[f32]] = &[
        &[17., 334., 180.71094, 416.],
        &[30.460938, 8., 414., 108.],
        &[210., 20., 402., 135.],
        &[41., 142., 210., 20., 402., 135.],
        &[210., 406., 390., 270.],
        &[],
        &[778.125, 135.],
        &[29., 130., 186., 81.],
        &[198., 418., 402., 135.],
        &[555., 244., 451., 216.],
        &[778.125, 135.],
        &[5., -16., 390., 81.],
        &[390., 162.],
        &[],
        &[555., -4., 198., 189.],
        &[420.5, 324.],
        &[747., 135.],
    ];
    assert_eq!(canvas.routes.paths.len(), expected.len());
    for (i, steps) in expected.iter().enumerate() {
        let [a, b] = &canvas.diagram.wires[i];
        let mut at = canvas.diagram.pins[a].0;
        let mut points = vec![at];
        for (k, &v) in steps.iter().enumerate() {
            at[k % 2] = v;
            points.push(at);
        }
        points.push(canvas.diagram.pins[b].0);
        assert_eq!(canvas.routes.paths[i], points, "{a} to {b}");
    }
    assert_eq!(canvas.routes.branches.len(), 5);
    for (name, x, y) in [
        ("uno.GND", 210., 86.),
        ("uno.GND", 402., 135.),
        ("a.A", 30.460938, 86.),
        ("uno.GND", 747., 135.),
        ("uno.GND", 778.125, 216.),
    ] {
        assert!(canvas.routes.branches.contains(&(name.into(), pos2(x, y))));
    }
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
    canvas.gesture = Some(super::Gesture::Move {
        start,
        anchor: start,
        turns: 0,
    });
    let shift = vec2(-13., 21.);
    canvas.drag(&mut graph, start + shift, false);
    canvas.drag(&mut graph, start + shift, true);
    let mut next = graph.clone();
    canvas.add(&mut next, "Capacitor", vec2(1400., 890.), 0);
    canvas.apply(&mut graph, next, true).unwrap();
    assert_eq!(canvas.routes.done, before.len());
    for (i, path) in before.iter().enumerate() {
        let translated: Vec<_> = path.iter().map(|&p| p + shift).collect();
        assert_eq!(canvas.routes.paths[i], translated);
    }
}
