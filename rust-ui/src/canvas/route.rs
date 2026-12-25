//! Bounded orthogonal router. Only explicit pairs connect pins.
use eframe::egui::{Pos2, Rect, Vec2, pos2};
use std::{cmp::Reverse, collections::BinaryHeap};

pub const PITCH: f32 = 12.;
// A gap this wide is cut in the lower wire at a crossing. Keep a full
// gap between a crossing and a bend even when a full lane won't fit.
pub const CROSSING_GAP: f32 = 6.;
const CONTACT: f64 = 10_000.;
const REUSE: f64 = 0.68;
const BEND: f64 = 26.;
pub type Port = (Pos2, Vec2);
pub type Path = Vec<Pos2>;
fn distance(v: Vec2) -> f64 {
    (v.x.abs() + v.y.abs()) as f64
}

fn finish(lines: &mut Vec<f32>, a: f32, b: f32) {
    let (lo, hi) = (a.min(b), a.max(b));
    let mid = (a + b) / 2.;
    lines.extend([lo, hi, mid, lo - PITCH, hi + PITCH]);
    lines.sort_unstable_by(f32::total_cmp);
    lines.dedup();
    let n = lines.len();
    if n > 80 {
        // Retain the outside bypasses, terminals and middle track.
        lines[1..n - 1].sort_by_key(|&v| {
            if v == lo || v == hi || v == mid { 0 } else { (lo - v).max(v - hi).max(0.).to_bits() + 1 }
        });
        lines[79] = lines[n - 1];
        lines.truncate(80);
        lines.sort_unstable_by(f32::total_cmp);
    }
}
#[derive(Clone, Copy)]
struct Edge {
    cost: f64,
    rate: f64,
    penalty: f64,
    crossing: f64,
}
struct Grid {
    axes: [Vec<f32>; 2],
    edges: Vec<Edge>,
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Track {
    Shared,
    Independent,
    Previous,
}

impl Grid {
    fn index(&self, p: Pos2) -> usize {
        2 * (self.axes[0].partition_point(|&x| x < p.x)
            + self.axes[0].len() * self.axes[1].partition_point(|&y| y < p.y))
    }
    fn point(&self, i: usize) -> Pos2 {
        let w = self.axes[0].len();
        pos2(self.axes[0][i / 2 % w], self.axes[1][i / 2 / w])
    }
    // Open margins permit touching a boundary, including when the obstacle
    // lies entirely between two consecutive grid coordinates.
    fn visit(&mut self, area: Rect, axis: usize, mut f: impl FnMut(&mut Edge, f32, f32, f32)) {
        let along = &self.axes[axis];
        let across = &self.axes[1 - axis];
        let first = along.partition_point(|&x| x <= area.min[axis]).saturating_sub(1);
        let last = along.partition_point(|&x| x < area.max[axis]).min(along.len() - 1);
        let top = across.partition_point(|&x| x <= area.min[1 - axis]);
        let bottom = across.partition_point(|&x| x < area.max[1 - axis]);
        let w = self.axes[0].len();
        for (j, &at) in across.iter().enumerate().take(bottom).skip(top) {
            for i in first..last {
                let k = if axis == 0 { j * w + i } else { i * w + j };
                f(&mut self.edges[2 * k + axis], at, along[i], along[i + 1]);
            }
        }
    }
    fn wire(&mut self, path: &[Pos2], kind: Track) {
        for pair in path.windows(2) {
            let run = Rect::from_two_pos(pair[0], pair[1]);
            let axis = usize::from(run.width() == 0.);
            let lane = run.min[1 - axis];
            // Carry the clearance past both ends. A turn just beyond the
            // end of a run can otherwise look like a broken connection.
            self.visit(run.expand(PITCH), axis, |edge, at, lo, hi| {
                if kind != Track::Independent && at == lane {
                    if lo < run.max[axis] && hi > run.min[axis] {
                        edge.rate = if kind == Track::Previous {
                            (1. - 6. / run.size()[axis] as f64).max(REUSE)
                        } else {
                            REUSE
                        };
                    }
                } else if kind != Track::Previous {
                    let gap = (at - lane).abs();
                    edge.penalty = edge.penalty.max(if gap < CROSSING_GAP { 40. } else { 6. });
                    if kind == Track::Independent
                        && gap < CROSSING_GAP
                        && lo <= run.max[axis]
                        && hi >= run.min[axis]
                    {
                        // Even a single point of contact hides a corner under the crossing gap.
                        edge.cost = edge.cost.max(CONTACT);
                    }
                }
            });
            if kind == Track::Independent {
                self.visit(run.expand(PITCH), 1 - axis, |edge, at, lo, hi| {
                    if lo <= lane && lane <= hi {
                        let room = (at - run.min[axis]).min(run.max[axis] - at);
                        let cost = if room.abs() < CROSSING_GAP {
                            CONTACT
                        } else if room < PITCH {
                            220.
                        } else {
                            88.
                        };
                        // A bundle of shared paths is one visible crossing.
                        edge.crossing = edge.crossing.max(if lo == lane || hi == lane { cost / 2. } else { cost });
                    }
                });
            }
        }
    }
    fn search(&self, (start, from): Port, (end, to): Port) -> Path {
        let source = self.index(start);
        let target = self.index(end);
        // One state for each incoming axis, since a turn has its own cost.
        let mut states = vec![(f64::INFINITY, None); self.edges.len()];
        let mut queue = BinaryHeap::new();
        let priority = |node: usize, cost: f64| {
            // Non-negative finite f64 values have the same order as their bits.
            Reverse(((cost + REUSE * distance(self.point(node) - end)).to_bits(), node))
        };
        for axis in 0..2 {
            if from == Vec2::ZERO || from[axis] != 0. {
                states[source + axis].0 = 0.;
                queue.push(priority(source + axis, 0.));
            }
        }
        let mut best = f64::INFINITY;
        let mut finish = None;
        while let Some(Reverse((estimate, node))) = queue.pop() {
            if f64::from_bits(estimate) >= best {
                break;
            }
            let here = self.point(node);
            let cost = states[node].0;
            if estimate > priority(node, cost).0.0 {
                continue;
            }
            let base = node & !1;
            if base == target {
                let total = cost + if to == Vec2::ZERO || to[node % 2] != 0. { 0. } else { BEND };
                if total < best {
                    best = total;
                    finish = Some(node);
                }
                continue;
            }
            for axis in 0..2 {
                let step = if axis == 0 { 2 } else { 2 * self.axes[0].len() };
                let count = self.axes[axis].len();
                let at = base / step % count;
                for forward in [false, true] {
                    if (!forward && at == 0) || (forward && at + 1 == count) {
                        continue;
                    }
                    let next = if forward { base + step } else { base - step };
                    let edge = self.edges[base.min(next) + axis];
                    let delta = self.point(next) - here;
                    if (base == source && delta.dot(from) < 0.) || (next == target && delta.dot(to) > 0.) {
                        continue;
                    }
                    let turn =
                        if node % 2 == axis { 0. } else { BEND + 0.001 * distance(here - start.lerp(end, 0.5)) };
                    let value =
                        cost + turn + edge.cost + edge.crossing + (edge.rate + edge.penalty) * distance(delta);
                    if value < states[next + axis].0 {
                        states[next + axis] = (value, Some(node));
                        queue.push(priority(next + axis, value));
                    }
                }
            }
        }
        let mut path = Path::new();
        while let Some(node) = finish {
            path.push(self.point(node));
            finish = states[node].1;
        }
        path.reverse();
        path
    }
}

/// The way around `obstacles`. Wires turn at the sides of `outlines`, which are few to keep the search small.
pub fn path(
    (p, dp): Port,
    (q, dq): Port,
    obstacles: &[Rect],
    outlines: &[Rect],
    tracks: &[(&[Pos2], bool)],
    previous: &[Pos2],
) -> Path {
    let gap = q - p;
    if distance(gap) < 2. * f64::from(PITCH) && dp == -dq && gap.dot(dp) as f64 == distance(gap) {
        return vec![p, q];
    }
    let start = p + dp * PITCH;
    let end = q + dq * PITCH;
    let mut axes = [vec![], vec![]];
    for rect in outlines {
        for (axis, lines) in axes.iter_mut().enumerate() {
            lines.extend([rect.min[axis], rect.max[axis]]);
        }
    }
    for &(wire, shared) in tracks {
        for point in wire {
            for axis in 0..2 {
                if shared {
                    axes[axis].push(point[axis]);
                }
                axes[axis].extend([point[axis] - PITCH, point[axis] + PITCH]);
            }
        }
    }
    for axis in 0..2 {
        finish(&mut axes[axis], start[axis], end[axis]);
    }
    let mut grid = Grid {
        edges: vec![Edge { cost: 0., rate: 1., penalty: 0., crossing: 0. }; 2 * axes[0].len() * axes[1].len()],
        axes,
    };
    for &rect in obstacles {
        for axis in 0..2 {
            grid.visit(rect, axis, |e, _, _, _| e.cost = 1e9);
        }
    }
    // Prefer the old side of a detour only while the same obstacle intervenes.
    let span = Rect::from_two_pos(start, end);
    for pair in previous.windows(2) {
        let run = Rect::from_two_pos(pair[0], pair[1]);
        let i = usize::from(run.width() == 0.);
        let j = 1 - i;
        for r in obstacles {
            if span.min[i] < r.min[i]
                && span.max[i] > r.max[i]
                && run.min[i] <= r.min[i]
                && run.max[i] >= r.max[i]
                && (run.min[j] == r.min[j] || run.min[j] == r.max[j])
            {
                let mut segment = [r.min, r.max];
                segment[0][j] = run.min[j];
                segment[1][j] = run.min[j];
                grid.wire(&segment, Track::Previous);
                break;
            }
        }
    }
    for shared in [true, false] {
        for &(wire, common) in tracks {
            if shared == common {
                grid.wire(wire, if shared { Track::Shared } else { Track::Independent });
            }
        }
    }
    let points = grid.search((start, dp), (end, dq));
    simplify([p].into_iter().chain(points).chain([q]))
}

fn simplify(points: impl Iterator<Item = Pos2>) -> Path {
    let mut result = Path::new();
    for point in points {
        let n = result.len();
        let Some(&last) = result.last() else {
            result.push(point);
            continue;
        };
        if point == last {
            continue;
        }
        if n >= 2 && (0..2).any(|i| point[i] == last[i] && last[i] == result[n - 2][i]) {
            result.pop();
        }
        result.push(point);
    }
    result
}

// Only used between independent wires. Touching corners and collinear
// overlaps also count as conflicts, even when they have zero length.
pub fn intersections(a: &[Pos2], b: &[Pos2]) -> usize {
    a.windows(2)
        .map(|edge| {
            let run = Rect::from_two_pos(edge[0], edge[1]);
            b.windows(2).filter(|other| run.intersects(Rect::from_two_pos(other[0], other[1]))).count()
        })
        .sum()
}

// A shortest path can leave a shared trunk and meet it again after a
// shortcut. Walk back from the new leaf to its first contact with the
// existing tree, then follow that tree all the way to the common pin.
// The caller supplies only wires incident to that exact pin.
pub fn join<'a>(path: &mut Path, tree: impl Iterator<Item = (&'a [Pos2], bool)> + Clone) {
    if tree.clone().next().is_none() {
        return;
    }
    for (i, edge) in path.windows(2).enumerate().rev() {
        let run = Rect::from_two_pos(edge[0], edge[1]);
        let mut best = None;
        let mut nearest = f64::INFINITY;
        for (wire, reverse) in tree.clone() {
            for (j, segment) in wire.windows(2).enumerate() {
                let overlap = run.intersect(Rect::from_two_pos(segment[0], segment[1]));
                if overlap.is_negative() {
                    continue;
                }
                // Includes collinear overlaps, a corner or a single crossing.
                let at = overlap.clamp(edge[1]);
                let gap = distance(at - edge[1]);
                if gap < nearest {
                    nearest = gap;
                    best = Some((wire, reverse, j, at));
                }
            }
        }
        if let Some((wire, reverse, j, at)) = best {
            let trunk = if reverse { &wire[j + 1..] } else { &wire[..=j] };
            let prefix = oriented(trunk, reverse);
            *path = simplify(prefix.chain([at]).chain(path[i + 1..].iter().copied()));
            return;
        }
    }
}

pub fn oriented(line: &[Pos2], reverse: bool) -> impl Iterator<Item = Pos2> + '_ {
    (0..line.len()).map(move |n| line[if reverse { line.len() - 1 - n } else { n }])
}

// Only the first divergence from a shared terminal is a real branch.
pub fn branch(a: impl Iterator<Item = Pos2>, b: impl Iterator<Item = Pos2>) -> Option<Pos2> {
    let mut points = a.zip(b);
    let (start, other) = points.next()?;
    if start != other {
        return None;
    }
    let mut turn = start;
    for (p, q) in points {
        if p == q {
            turn = p;
            continue;
        }
        let (u, v) = (p - turn, q - turn);
        if u.dot(v) > 0. {
            turn += if distance(u) < distance(v) { u } else { v };
        }
        return (turn != start).then_some(turn);
    }
    None
}
#[test]
fn obstacle_weave_detour_and_lane_separation() {
    let left = (pos2(0., 0.), Vec2::X);
    let right = (pos2(380., 0.), -Vec2::X);
    let direct = path(left, (pos2(18., 0.), -Vec2::X), &[], &[], &[], &[]);
    assert_eq!(direct, [pos2(0., 0.), pos2(18., 0.)]);
    let obstacles = [
        Rect::from_min_size(pos2(70., -180.), Vec2::new(40., 215.)),
        Rect::from_min_size(pos2(170., -35.), Vec2::new(40., 215.)),
        Rect::from_min_size(pos2(270., -180.), Vec2::new(40., 215.)),
    ];
    let weave = path(left, right, &obstacles, &obstacles, &[], &[]);
    assert_eq!(weave.first().copied(), Some(left.0));
    assert_eq!(weave.last().copied(), Some(right.0));
    assert!(weave.len() >= 8);
    let crosses = |edge: &[Pos2], box_: Rect| {
        let run = Rect::from_two_pos(edge[0], edge[1]);
        run.min.x < box_.max.x && run.max.x > box_.min.x && run.min.y < box_.max.y && run.max.y > box_.min.y
    };
    for edge in weave.windows(2) {
        assert!(edge[0].x == edge[1].x || edge[0].y == edge[1].y);
        for obstacle in &obstacles {
            assert!(!crosses(edge, *obstacle));
        }
    }
    let middle = [Rect::from_min_size(pos2(120., -50.), Vec2::new(140., 100.))];
    let detour = path(left, right, &middle, &middle, &[], &[]);
    assert!(detour.len() >= 4);
    for edge in detour.windows(2) {
        assert!(!crosses(edge, middle[0]));
    }
    let inner = path(left, (pos2(0., 100.), Vec2::X), &[], &[], &[], &[]);
    let outer = path((pos2(0., -30.), Vec2::X), (pos2(0., 130.), Vec2::X), &[], &[], &[(&inner, false)], &[]);
    assert!(outer[1].x >= inner[1].x + PITCH);
}

#[test]
fn centered_elbows_detours_and_shared_branches() {
    let a = (Pos2::ZERO, Vec2::X);
    let b = (pos2(100., 40.), -Vec2::X);
    let direct = path(a, b, &[], &[], &[], &[]);
    assert_eq!(direct, [a.0, pos2(50., 0.), pos2(50., 40.), b.0]);
    let block = Rect::from_center_size(pos2(50., 20.), Vec2::new(40., 80.));
    let around = path(a, b, &[block], &[block], &[], &direct);
    for edge in around.windows(2) {
        assert!(edge[0].x == edge[1].x || edge[0].y == edge[1].y);
        assert!(!Rect::from_two_pos(edge[0], edge[1]).intersects(block.shrink(0.01)));
    }
    assert_eq!(
        branch(direct.iter().copied(), [a.0, pos2(70., 0.), pos2(70., 10.)].into_iter()),
        Some(pos2(50., 0.))
    );
    assert_eq!(branch(direct.into_iter(), [a.0, pos2(0., 20.)].into_iter()), None);
}

#[test]
fn shared_wires_do_not_split_then_rejoin() {
    let pin = pos2(0., 160.);
    let trunk = [pin, pos2(0., 120.), pos2(50., 120.), pos2(50., -80.)];
    // A shortcut across the two vertical runs would leave a horizontal
    // stub each time another wire overpaints the right side.
    for y in [60., 100.] {
        let mut path = vec![pin, pos2(0., y), pos2(50., y), pos2(50., 0.), pos2(110., 0.)];
        let mut reversed = trunk;
        reversed.reverse();
        join(&mut path, [(reversed.as_slice(), true)].into_iter());
        assert_eq!(path, [pin, pos2(0., 120.), pos2(50., 120.), pos2(50., 0.), pos2(110., 0.)]);
        assert_eq!(branch(trunk.into_iter(), path.into_iter()), Some(pos2(50., 0.)));
    }
}

#[test]
fn avoid_unrelated_elbows_even_when_they_barely_touch() {
    let a = (pos2(0., 0.), Vec2::X);
    let b = (pos2(100., 60.), -Vec2::X);
    for x in [49., 50., 51.] {
        let wire = [pos2(x, -60.), pos2(x, 0.), pos2(130., 0.)];
        let routed = path(a, b, &[], &[], &[(&wire, false)], &[]);
        assert_eq!(intersections(&wire, &routed), 0);
        assert!(routed[1].x <= x - PITCH, "{routed:?}");
    }
}
