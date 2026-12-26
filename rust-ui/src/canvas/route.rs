//! The ways of the wires between the parts of a diagram. `siflux-wires` finds them.
use super::{geometry::Diagram, supply};
use eframe::egui::{Pos2, Rect, Vec2, pos2};
use siflux_wires::{Area, Kind, Line, Pin, Plan, Router, Wall};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    time::{Duration, Instant},
};

#[cfg(test)]
pub mod quality;
pub mod score;

pub const PITCH: f32 = siflux_wires::PITCH;
/// A gap this wide is cut in the lower wire at a crossing.
pub const CROSSING_GAP: f32 = 6.;
pub type Port = (Pos2, Vec2);
pub type Path = Vec<Pos2>;

#[derive(Default)]
pub struct Routes {
    /// The way of each wire. Those that a symbol replaces have none.
    pub paths: Vec<Path>,
    /// Where the wires of a net split, with one of its pins.
    pub branches: Vec<(String, Pos2)>,
    /// Bounding box of each routed wire path (for fast viewport culling and hit-testing).
    pub bounds: Vec<Rect>,
    /// Whether each wire intersects any other wire (used to skip crossing-gap halos when clear).
    pub crosses: Vec<bool>,
    /// The lines of each net in the [`Layout`], for those that are where they belong.
    lines: Vec<Vec<Line>>,
    work: Option<Work>,
    /// Stands in for the real ones while parts are dragged.
    preview: bool,
}

/// A thread that lays the wires. It ends when this is gone.
struct Work {
    ways: Receiver<Ways>,
    _wanted: Arc<()>,
    /// All wires have a way, and they only get better.
    complete: bool,
}

/// What is known about the wires so far.
struct Ways {
    paths: Vec<Path>,
    branches: Vec<(String, Pos2)>,
    lines: Vec<Vec<Line>>,
    done: bool,
}

/// What the router has to know about a diagram.
struct Layout<'a> {
    names: Vec<&'a str>,
    /// The pins of each wire. Hidden ones have none.
    wires: Vec<Option<[usize; 2]>>,
    plan: Plan,
}

impl<'a> Layout<'a> {
    fn new(d: &'a Diagram) -> Self {
        let names: Vec<&str> = d.pins.keys().map(String::as_str).collect();
        let id = |pin: &str| names.binary_search(&pin).unwrap();
        let pins = d.pins.values().map(|(at, out)| Pin { at: (*at).into(), out: (*out).into() }).collect();
        let wires: Vec<_> = d
            .wires
            .iter()
            .enumerate()
            .map(|(i, [a, b])| (!d.hidden.contains(&i)).then(|| [id(a), id(b)]))
            .collect();
        let mut nets = BTreeMap::<usize, Vec<usize>>::new();
        for (pin, net) in d.joined() {
            nets.entry(net).or_default().push(id(pin));
        }
        let wall = |r: Rect, margin: f32, kind: Kind, pin: Option<usize>| Wall {
            area: Area { min: r.min.into(), max: r.max.into() },
            margin,
            kind,
            pin,
        };
        let mut walls = vec![];
        for part in d.parts.values() {
            // Wires can go through a junction, but not those of other nets.
            let open = part.pins.len() == 1 && part.pins[0].1.1 == Vec2::ZERO;
            walls.push(wall(part.bounds, 10., Kind::Part, open.then(|| id(&part.pins[0].0))));
            if part.label.is_positive() {
                walls.push(wall(part.label, 6., Kind::Part, None));
            }
            walls.extend(part.names().map(|r| wall(r, 0., Kind::Text, None)));
        }
        for (pin, mark) in &d.marks {
            let own = names.binary_search(&pin.as_str()).ok();
            walls.extend(mark.covers.iter().map(|r| wall(*r, supply::CLEAR, Kind::Part, own)));
        }
        Self { wires, plan: Plan { pins, nets: nets.into_values().collect(), walls }, names }
    }

    /// Starts to lay the wires. These lines are there already.
    fn work(self, lines: Vec<Vec<Line>>, preview: bool) -> Work {
        let names: Vec<_> = self.plan.nets.iter().map(|net| self.names[net[0]].to_owned()).collect();
        let (wires, plan) = (self.wires, self.plan);
        let (send, ways) = channel();
        let wanted = Arc::new(());
        let asked = Arc::downgrade(&wanted);
        // If it cannot start, that shows as a closed channel.
        let _ = std::thread::Builder::new().name("siflux-wires".into()).spawn(move || {
            let mut router = Router::resume(plan, lines, preview);
            let mut first = true;
            while asked.strong_count() > 0 {
                let done = router.done();
                if done || first && router.complete() {
                    first = false;
                    let mut paths = router.paths(&wires.iter().flatten().copied().collect::<Vec<_>>()).into_iter();
                    let path = |wire: &Option<_>| wire.and_then(|_| paths.next()).unwrap_or_default();
                    let dots = |(net, pin): (usize, &String)| {
                        router.dots(net).into_iter().map(|at| (pin.clone(), at.into())).collect::<Vec<_>>()
                    };
                    let _ = send.send(Ways {
                        paths: wires.iter().map(path).map(|p| p.into_iter().map(Pos2::from).collect()).collect(),
                        branches: names.iter().enumerate().flat_map(dots).collect(),
                        lines: (0..names.len()).map(|net| router.lines(net)).collect(),
                        done,
                    });
                }
                if done {
                    return;
                }
                router.step();
            }
        });
        Work { ways, _wanted: wanted, complete: false }
    }

    /// The lines that nets had in another layout, for those that can stay as they are.
    fn kept(&self, old: &Self, lines: &[Vec<Line>]) -> Vec<Vec<Line>> {
        let ends = |layout: &Layout<'a>, net: &[usize]| -> Vec<_> {
            net.iter().map(|&pin| (layout.names[pin], layout.plan.pins[pin])).collect()
        };
        let place = |wall: &&Wall| [wall.area.min, wall.area.max, [wall.margin; 2]].map(|at| at.map(f32::to_bits));
        let known: BTreeSet<_> = old.plan.walls.iter().map(|wall| place(&wall)).collect();
        let new = |wall: &&Wall| wall.kind == Kind::Part && !known.contains(&place(wall));
        let walls: Vec<_> = self.plan.walls.iter().filter(new).collect();
        let free = |net: &[usize], [a, b]: Line| {
            walls.iter().filter(|wall| wall.pin.is_none_or(|pin| !net.contains(&pin))).all(|wall| {
                let [min, max] = [wall.area.min.map(|v| v - wall.margin), wall.area.max.map(|v| v + wall.margin)];
                (0..2).any(|i| a[i].max(b[i]) <= min[i] || a[i].min(b[i]) >= max[i])
            })
        };
        let before: BTreeMap<_, _> = old
            .plan
            .nets
            .iter()
            .zip(lines)
            .map(|(net, lines)| (old.names[net[0]], (ends(old, net), lines)))
            .collect();
        self.plan
            .nets
            .iter()
            .map(|net| {
                before
                    .get(self.names[net[0]])
                    .filter(|(pins, lines)| *pins == ends(self, net) && lines.iter().all(|line| free(net, *line)))
                    .map(|(_, lines)| lines.to_vec())
                    .unwrap_or_default()
            })
            .collect()
    }
}

impl Routes {
    pub fn is_preview(&self) -> bool {
        self.preview
    }

    pub fn new(d: &Diagram) -> Self {
        Self::default().next(&Diagram::default(), d, false)
    }

    /// The ways after a change. Wires that have nothing to do with it stay where they are, and for the others
    /// the old ones are shown until there are new ones. A preview is ready sooner.
    pub fn next(&self, old: &Diagram, d: &Diagram, preview: bool) -> Self {
        let (before, now) = (Layout::new(old), Layout::new(d));
        let lines = now.kept(&before, &self.lines);
        let kept = now.plan.nets.iter().zip(&lines).filter(|(_, lines)| !lines.is_empty());
        let kept: BTreeSet<_> = kept.flat_map(|(net, _)| net).map(|&pin| now.names[pin]).collect();
        let shown: BTreeMap<&[String; 2], &Path> = old.wires.iter().zip(&self.paths).collect();
        let follow = |(i, pair): (usize, &[String; 2])| {
            let path = shown.get(pair).filter(|_| !d.hidden.contains(&i)).copied().cloned().unwrap_or_default();
            stretched(path, d.pins[&pair[0]].0, d.pins[&pair[1]].0)
        };
        let mut next = Self {
            paths: d.wires.iter().enumerate().map(follow).collect(),
            branches: self.branches.iter().filter(|(pin, _)| kept.contains(pin.as_str())).cloned().collect(),
            work: Some(now.work(lines.clone(), preview)),
            lines,
            preview,
            ..Self::default()
        };
        if !preview {
            next.measure(d);
        }
        next
    }

    /// The ways after everything moved together.
    pub fn shifted(&self, by: Vec2) -> Self {
        Self {
            paths: self.paths.iter().map(|path| path.iter().map(|at| *at + by).collect()).collect(),
            branches: self.branches.iter().map(|(pin, at)| (pin.clone(), *at + by)).collect(),
            bounds: self.bounds.iter().map(|r| if r.is_finite() { r.translate(by) } else { *r }).collect(),
            crosses: self.crosses.clone(),
            lines: self
                .lines
                .iter()
                .map(|net| net.iter().map(|line| line.map(|[x, y]| [x + by.x, y + by.y])).collect())
                .collect(),
            ..Self::default()
        }
    }

    pub fn done(&self) -> bool {
        self.work.is_none()
    }

    /// Whether some wires have no way yet. Until then the old ones are shown.
    pub fn missing(&self) -> bool {
        self.work.as_ref().is_some_and(|work| !work.complete)
    }

    pub fn unchanged(&self, old: &Diagram, d: &Diagram) -> bool {
        self.done()
            && old.wires == d.wires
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

    /// Takes the ways that are ready, and waits a part of a frame for them. Returns whether there is more to come.
    pub fn advance(&mut self, d: &Diagram) -> bool {
        let missing = self.missing();
        let Some(work) = &mut self.work else { return false };
        let end = Instant::now() + Duration::from_millis(if missing { 8 } else { 1 });
        let mut last = None;
        let over = loop {
            match work.ways.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(ways) => {
                    work.complete = true;
                    let done = last.insert(ways).done;
                    if done || self.preview {
                        break done;
                    }
                }
                Err(RecvTimeoutError::Timeout) => break false,
                Err(RecvTimeoutError::Disconnected) => break true,
            }
        };
        if over {
            self.work = None;
        }
        if let Some(ways) = last {
            (self.paths, self.branches) = (ways.paths, ways.branches);
            // The next change goes on from the best ways only, and those of a preview are just for a look.
            if ways.done && !self.preview {
                self.lines = ways.lines;
            }
            self.measure(d);
        } else if over {
            // The thread broke. A wire without a good way is better than none.
            for (i, pair) in d.wires.iter().enumerate().filter(|(i, _)| !d.hidden.contains(i)) {
                if self.paths[i].is_empty() {
                    let [a, b] = [0, 1].map(|end| d.pins[&pair[end]].0);
                    self.paths[i] = vec![a, pos2(a.x, b.y), b];
                }
            }
            self.measure(d);
        }
        !over
    }

    fn measure(&mut self, d: &Diagram) {
        let nets = d.joined();
        let bounds = |path: &Path| if path.len() < 2 { Rect::NOTHING } else { Rect::from_points(path) };
        self.bounds = self.paths.iter().map(bounds).collect();
        self.crosses = vec![false; self.paths.len()];
        for i in 0..self.paths.len() {
            for j in i + 1..self.paths.len() {
                if !(self.crosses[i] && self.crosses[j])
                    && self.bounds[i].intersects(self.bounds[j])
                    && nets[d.wires[i][0].as_str()] != nets[d.wires[j][0].as_str()]
                    && meet(&self.paths[i], &self.paths[j])
                {
                    (self.crosses[i], self.crosses[j]) = (true, true);
                }
            }
        }
    }
}

/// A path whose ends follow their pins.
fn stretched(mut path: Path, from: Pos2, to: Pos2) -> Path {
    if path.len() < 2 || path[0] == from && path[path.len() - 1] == to {
        return path;
    }
    // A straight one gets a step in the middle.
    if path.len() == 2 {
        path.splice(1..1, [path[0].lerp(path[1], 0.5); 2]);
    }
    for end in [from, to] {
        // The line at the pin keeps its direction, and the next one gets longer or shorter.
        let along = usize::from(path[0].x == path[1].x);
        path[1][1 - along] = end[1 - along];
        path[0] = end;
        path.reverse();
    }
    path
}

/// Whether two wires cross, touch or overlap.
fn meet(a: &[Pos2], b: &[Pos2]) -> bool {
    a.windows(2).any(|edge| {
        let run = Rect::from_two_pos(edge[0], edge[1]);
        b.windows(2).any(|other| run.intersects(Rect::from_two_pos(other[0], other[1])))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Canvas, symbol};
    use serde_json::{Value, json};

    fn circuit() -> Value {
        json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","led":"LED"},
            "layout":{"uno":[0,0],"r":[500,-40],"led":[700,-40]},
            "wires":[["uno.D2","r.1"],["r.2","led.A"],["led.K","uno.D3"]]})
    }

    /// Replaces the thread of these routes.
    fn worker(routes: &mut Routes) -> std::sync::mpsc::Sender<Ways> {
        let (send, ways) = channel();
        routes.work = Some(Work { ways, _wanted: Arc::new(()), complete: false });
        send
    }

    #[test]
    fn wires_go_around_a_part_that_came_while_they_were_laid() {
        let mut g = circuit();
        let mut c = Canvas::load(&g).unwrap();
        let first = {
            let mut c = Canvas::load(&g).unwrap();
            c.settle_routes();
            c.routes.paths[0].clone()
        };
        let mid = first.windows(2).max_by(|a, b| a[0].distance(a[1]).total_cmp(&b[0].distance(b[1]))).unwrap();
        let at = mid[0].lerp(mid[1], 0.5) - symbol::offset("Resistor");
        let mut next = g.clone();
        next["parts"]["r2"] = json!("Resistor");
        next["layout"]["r2"] = json!([at.x as i32, at.y as i32]);
        assert!(!c.routes.done());
        c.apply(&mut g, &next, true).unwrap();
        c.settle_routes();
        let body = c.diagram.parts["r2"].bounds;
        let through = |path: &Path| path.windows(2).any(|s| body.intersects(Rect::from_two_pos(s[0], s[1])));
        assert!(through(&first), "the part is in the way");
        assert!(!c.routes.paths.iter().any(through));
    }

    #[test]
    fn a_change_does_not_go_on_from_unfinished_wires() {
        let mut g = circuit();
        let mut c = Canvas::load(&g).unwrap();
        let send = worker(&mut c.routes);
        let detour = |pair: &[String; 2]| {
            let [a, b] = [0, 1].map(|end| c.diagram.pins[&pair[end]].0);
            vec![a, pos2(a.x, 900.), pos2(b.x, 900.), b]
        };
        let paths: Vec<Path> = c.diagram.wires.iter().map(detour).collect();
        let lines = |path: &Path| path.windows(2).map(|s| [s[0].into(), s[1].into()]).collect();
        let lines = paths.iter().map(lines).collect();
        send.send(Ways { paths: paths.clone(), branches: vec![], lines, done: false }).unwrap();
        assert!(c.routes.advance(&c.diagram) && !c.routes.missing());
        assert_eq!(c.routes.paths, paths, "they are shown");
        let mut next = g.clone();
        next["layout"]["led"] = json!([760, -40]);
        c.apply(&mut g, &next, true).unwrap();
        c.settle_routes();
        let mut fresh = Canvas::load(&g).unwrap();
        fresh.settle_routes();
        assert_eq!(c.routes.paths, fresh.routes.paths);
    }

    #[test]
    fn wires_are_there_even_if_the_thread_breaks() {
        let mut c = Canvas::load(&circuit()).unwrap();
        drop(worker(&mut c.routes));
        assert!(!c.routes.advance(&c.diagram) && c.routes.done());
        for (pair, path) in c.diagram.wires.iter().zip(&c.routes.paths) {
            let ends = [0, 1].map(|end| c.diagram.pins[&pair[end]].0);
            assert_eq!([path[0], path[path.len() - 1]], ends);
        }
    }
}
