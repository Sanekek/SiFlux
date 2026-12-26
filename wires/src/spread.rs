//! Gives the wires the room that they have. No wire gets past another one or a wall here.
use super::grid::{DOWN, LEFT, RIGHT, UP};
use super::*;

/// A straight part of a tree.
struct Run {
    net: usize,
    axis: usize,
    /// Where it is on the other axis.
    at: f32,
    /// Where it begins and ends.
    span: [f32; 2],
    /// A pin is on it, or it has to stay.
    fixed: bool,
    /// The nodes on it that matter, in order, as their places in the tree.
    nodes: Vec<usize>,
}

/// The runs through each node of a tree, one for each axis.
type Joints = Vec<[Option<usize>; 2]>;

struct Wires<'a> {
    plan: &'a Plan,
    grid: &'a Grid,
    trees: &'a [Tree],
    runs: Vec<Run>,
    joints: Vec<Joints>,
    /// The nodes of the pins of each net.
    pins: Vec<Vec<u32>>,
}

/// The places of the ends, turns and splits of each tree. Those that are kept do not move.
pub fn spread(plan: &Plan, grid: &Grid, trees: &[Tree], kept: &[bool]) -> Vec<Vec<Option<Point>>> {
    let pins = plan.nets.iter().map(|net| net.iter().map(|&pin| grid.node(plan.pins[pin].at)).collect()).collect();
    let mut wires = Wires { plan, grid, trees, runs: vec![], joints: vec![], pins };
    for (net, &kept) in kept.iter().enumerate() {
        wires.add(net, kept);
    }
    for _ in 0..10 {
        let mut most = 0_f32;
        for run in 0..wires.runs.len() {
            if let Some(at) = wires.better(run) {
                most = most.max((at - wires.runs[run].at).abs());
                wires.shift(run, at);
            }
        }
        if most < 0.5 {
            break;
        }
    }
    for run in 0..wires.runs.len() {
        wires.straighten(run);
    }
    (0..trees.len())
        .map(|net| (0..trees[net].len()).map(|i| wires.matters(net, i).then(|| wires.place(net, i))).collect())
        .collect()
}

impl Wires<'_> {
    /// Whether a node is more than a place on a straight line.
    fn matters(&self, net: usize, i: usize) -> bool {
        let (node, ways) = self.trees[net][i];
        ways != RIGHT | LEFT && ways != DOWN | UP || self.pins[net].contains(&node)
    }

    fn add(&mut self, net: usize, kept: bool) {
        let tree = &self.trees[net];
        let mut joints: Joints = vec![[None; 2]; tree.len()];
        for axis in [0, 1] {
            for all in self.grid.runs(tree, axis) {
                for &i in &all {
                    joints[i][axis] = Some(self.runs.len());
                }
                self.runs.push(Run {
                    net,
                    axis,
                    at: self.grid.point(tree[all[0]].0)[1 - axis],
                    span: [all[0], all[all.len() - 1]].map(|i| self.grid.point(tree[i].0)[axis]),
                    fixed: kept || all.iter().any(|&i| self.pins[net].contains(&tree[i].0)),
                    nodes: all.into_iter().filter(|&i| self.matters(net, i)).collect(),
                });
            }
        }
        self.joints.push(joints);
    }

    fn place(&self, net: usize, i: usize) -> Point {
        let mut at = self.grid.point(self.trees[net][i].0);
        for axis in 0..2 {
            if let Some(run) = self.joints[net][i][axis] {
                at[1 - axis] = self.runs[run].at;
            }
        }
        at
    }

    /// Moves a run, and with it the ends of those on it.
    fn shift(&mut self, id: usize, at: f32) {
        self.runs[id].at = at;
        let (net, axis) = (self.runs[id].net, self.runs[id].axis);
        for k in 0..self.runs[id].nodes.len() {
            let node = self.runs[id].nodes[k];
            if let Some(other) = self.joints[net][node][1 - axis] {
                let nodes = &self.runs[other].nodes;
                let ends = [nodes[0], nodes[nodes.len() - 1]];
                self.runs[other].span = ends.map(|i| self.place(net, i)[1 - axis]);
            }
        }
    }

    /// A better place for a run, if it can move.
    fn better(&self, id: usize) -> Option<f32> {
        let (low, high, pull) = self.room(id, None)?;
        let target = match pull {
            0 => (low + high) / 2.,
            1.. => high,
            _ => low,
        };
        // Half pixels are sharp enough, and keep the lines few.
        (target.is_finite() && low <= high).then_some((target * 2.).round() / 2.)
    }

    /// Takes the steps at the ends of a run out, where one side can move to the other one and that is worth it.
    fn straighten(&mut self, id: usize) {
        let (net, axis) = (self.runs[id].net, self.runs[id].axis);
        let nodes = &self.runs[id].nodes;
        let ends = [[nodes[0], nodes[1]], [nodes[nodes.len() - 1], nodes[nodes.len() - 2]]];
        for [a, b] in ends {
            let turn = |i: usize| self.trees[net][i].1.count_ones() == 2;
            let [Some(one), Some(two)] = [a, b].map(|i| self.joints[net][i][1 - axis]) else { continue };
            if !turn(a) || self.runs[one].at == self.runs[two].at {
                continue;
            }
            let mut best = (if turn(b) { 2. * PRICES.bend } else { PRICES.bend }, None);
            for (side, other, gone) in [(one, two, b), (two, one, a)] {
                let Some((low, high, pull)) = self.room(side, Some(gone)) else { continue };
                let to = self.runs[other].at;
                let way = to - self.runs[side].at;
                let longer = -way * pull as f32 - way.abs();
                if (low..=high).contains(&to) && longer < best.0 {
                    best = (longer, Some((side, to)));
                }
            }
            if let (_, Some((side, to))) = best {
                self.shift(side, to);
            }
        }
    }

    /// How far a run can move, and how many more of the wires on it get shorter with a higher place than with a
    /// lower one. The node that is `gone` holds nothing back.
    fn room(&self, id: usize, gone: Option<usize>) -> Option<(f32, f32, i32)> {
        let run = &self.runs[id];
        if run.fixed {
            return None;
        }
        let (axis, at) = (run.axis, run.at);
        let [from, to] = run.span;
        let (mut low, mut high) = (f32::NEG_INFINITY, f32::INFINITY);
        // It keeps a lane, or what it has if that is less.
        let mut keep = |place: f32, below: bool, room: f32| {
            if below {
                low = low.max(place + room.min(at - place));
            } else {
                high = high.min(place - room.min(place - at));
            }
        };
        // The runs that end on it get longer or shorter. How many go to each side?
        let mut pull = 0_i32;
        let mut attached = vec![id];
        for &node in &run.nodes {
            let Some(other) = self.joints[run.net][node][1 - axis] else { continue };
            attached.push(other);
            let nodes = &self.runs[other].nodes;
            let i = nodes.iter().position(|&n| n == node).unwrap();
            if i > 0 && gone != Some(nodes[i - 1]) {
                pull -= 1;
                keep(self.place(run.net, nodes[i - 1])[1 - axis], true, PITCH);
            }
            if i + 1 < nodes.len() && gone != Some(nodes[i + 1]) {
                pull += 1;
                keep(self.place(run.net, nodes[i + 1])[1 - axis], false, PITCH);
            }
        }
        for wall in &self.plan.walls {
            if wall.pin.is_some_and(|pin| self.plan.nets[run.net].contains(&pin)) {
                continue;
            }
            let area = wall.area.grown(wall.margin);
            if area.min[axis] < to && area.max[axis] > from {
                let (min, max) = (area.min[1 - axis], area.max[1 - axis]);
                if max <= at || min >= at {
                    keep(if max <= at { max } else { min }, max <= at, 0.);
                } else if wall.kind == Kind::Part {
                    return None;
                }
            }
        }
        for (i, other) in self.runs.iter().enumerate() {
            if attached.contains(&i) {
                continue;
            }
            let [start, end] = other.span;
            // Beside its own net only what it would really touch counts.
            let beside = if other.net == run.net { 0. } else { PITCH - 0.5 };
            if other.axis == axis {
                if start < to + beside && end > from - beside {
                    keep(other.at, other.at < at, PITCH);
                }
            } else if other.at > from - beside && other.at < to + beside {
                if start < at && end > at {
                    // They go on to cross, away from the turns.
                    if other.at >= from && other.at <= to {
                        keep(start, true, PITCH);
                        keep(end, false, PITCH);
                    }
                } else {
                    keep(if end <= at { end } else { start }, end <= at, PITCH);
                }
            }
        }
        Some((low, high, pull))
    }
}
