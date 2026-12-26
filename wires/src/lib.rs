//! Finds ways for the wires of a schematic that are easy to follow: short, with few turns and crossings, and
//! never over a part.
//!
//! All pins of a net are joined by one tree, so its wires share their way and split where it is best. First
//! each net gets the best way around those before it. Then nets are taken out and laid again, alone and in
//! crossing pairs, while the whole drawing gets better. Last, the wires spread out in the room they have.
//! Nothing depends on time or chance, so a circuit always looks the same.
//!
//! After a change most nets can stay as they are. [`Router::resume`] takes their lines and only lays the rest.
mod grid;
mod search;
mod spread;

use grid::Grid;
use search::Search;
use std::collections::BTreeSet;

/// Wires stay this far apart, and leave a pin this far straight.
pub const PITCH: f32 = 12.;

/// A place in the drawing. The first number grows to the right and the second one down.
pub type Point = [f32; 2];
pub type Line = [Point; 2];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub min: Point,
    pub max: Point,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    pub at: Point,
    /// Where its wire leaves: one number is 1 or -1. With zeros it can leave to any side.
    pub out: Point,
}

/// Something that wires go around.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    pub area: Area,
    /// The room that a wire leaves beside it, if it can.
    pub margin: f32,
    pub kind: Kind,
    /// The net of this pin may pass.
    pub pin: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A wire over it would be wrong.
    Part,
    /// A wire over it only makes it harder to read.
    Text,
}

impl Area {
    fn grown(self, by: f32) -> Self {
        Self { min: self.min.map(|v| v - by), max: self.max.map(|v| v + by) }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub pins: Vec<Pin>,
    /// The pins of each net. A pin is in one net at most.
    pub nets: Vec<Vec<usize>>,
    pub walls: Vec<Wall>,
}

/// What a reader pays, in pixels of wire.
#[derive(Clone, Copy)]
struct Prices {
    bend: f32,
    crossing: f32,
    /// Wires of a net that split.
    dot: f32,
    /// Two nets that touch look connected.
    contact: f32,
    /// A wire over a part, close to one, near one, or over a text. The second number is for each pixel.
    part: [f32; 2],
    close: [f32; 2],
    near: [f32; 2],
    text: [f32; 2],
}

const PRICES: Prices = Prices {
    bend: 34.,
    crossing: 110.,
    dot: 12.,
    contact: 6_000.,
    part: [30_000., 100.],
    close: [250., 10.],
    near: [0., 0.5],
    text: [40., 2.],
};
/// A change has to be worth this much.
const GAIN: f32 = 4.;
/// And this much more if it moves a net that the reader has already found.
const STAY: f32 = 200.;
/// Places to look at in each round before the improvements end.
const BUDGET: usize = 1_000_000;
/// And in one search, before it heads for its end more directly. A drag has no time for more.
const PATIENCE: [usize; 2] = [600_000, 60_000];

/// The way of one net: each place on the grid with the directions in which it goes on.
type Tree = Vec<(u32, u8)>;

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    /// Lays the net with this rank for the first time.
    First(usize),
    /// Lays the net with this rank again. The second number counts those that got no better in a row.
    Again(usize, usize),
    /// Two nets that cross, and whether any were laid better.
    Pairs(Vec<(usize, usize)>, bool),
    Done,
}

/// Lays the wires step by step, so that a large plan does not hold up its caller.
#[derive(Clone)]
pub struct Router {
    plan: Plan,
    grid: Grid,
    search: Search,
    trees: Vec<Tree>,
    /// The nets to lay.
    order: Vec<usize>,
    /// Those that are still where they were before the last change.
    kept: Vec<bool>,
    stage: Stage,
    /// Nets that were kept stay so.
    draft: bool,
    /// How often the wires still spread.
    rounds: usize,
    tried: BTreeSet<(usize, usize)>,
    /// The places of the ends, turns and splits of each tree after the wires spread out.
    places: Vec<Vec<Option<Point>>>,
}

impl Router {
    pub fn new(plan: Plan) -> Self {
        let kept = vec![vec![]; plan.nets.len()];
        Self::resume(plan, kept, false)
    }

    /// Goes on after a change. The lines are those of [`Router::lines`] for each net that has its pins where
    /// they were, and none for the others. These nets only move for a real gain, or not at all in a `draft`,
    /// which is done sooner.
    pub fn resume(plan: Plan, lines: Vec<Vec<Line>>, draft: bool) -> Self {
        let grid = Grid::new(&plan, &lines);
        let search = Search::new(&grid, PATIENCE[usize::from(draft)]);
        let kept: Vec<_> = lines.iter().map(|lines| !lines.is_empty()).collect();
        let span = |net: usize| {
            (0..2)
                .map(|i| {
                    let all = plan.nets[net].iter().map(|&pin| plan.pins[pin].at[i]);
                    all.clone().fold(f32::MIN, f32::max) - all.fold(f32::MAX, f32::min)
                })
                .sum::<f32>()
        };
        let mut order: Vec<_> =
            (0..plan.nets.len()).filter(|&net| plan.nets[net].len() > 1 && !kept[net]).collect();
        order.sort_by(|&a, &b| span(a).total_cmp(&span(b)));
        let mut router = Self {
            trees: vec![vec![]; plan.nets.len()],
            places: vec![],
            stage: Stage::First(0),
            rounds: if draft { 1 } else { 2 },
            tried: BTreeSet::new(),
            draft,
            kept,
            grid,
            search,
            order,
            plan,
        };
        router.trace(lines);
        // Nobody else gets the start of a wire.
        for &net in &router.order {
            router.trees[net] = router.grid.stubs(&router.plan, &router.plan.nets[net]);
            router.grid.put(&router.trees[net], true);
        }
        router
    }

    /// Puts nets on an empty grid where these lines are.
    fn trace(&mut self, lines: Vec<Vec<Line>>) {
        for (tree, lines) in self.trees.iter_mut().zip(lines) {
            let runs = lines.into_iter().flat_map(|[a, b]| self.grid.run(self.grid.node(a), self.grid.node(b)));
            *tree = grid::merged(runs.collect());
            self.grid.put(tree, true);
        }
    }

    /// Spreads the wires. Then there can be room for better ways, so they get lines where the wires are now.
    fn settle(&mut self) {
        self.places = spread::spread(&self.plan, &self.grid, &self.trees, &self.kept);
        self.rounds -= 1;
        if self.rounds == 0 {
            return;
        }
        let lines: Vec<_> = (0..self.trees.len()).map(|net| self.lines(net)).collect();
        self.places.clear();
        self.grid = Grid::new(&self.plan, &lines);
        self.search = Search::new(&self.grid, PATIENCE[usize::from(self.draft)]);
        self.trace(lines);
        self.tried.clear();
        self.stage = Stage::Again(0, 0);
    }

    /// The straight lines of a net.
    pub fn lines(&self, net: usize) -> Vec<Line> {
        let mut lines = vec![];
        for axis in 0..2 {
            for run in self.grid.runs(&self.trees[net], axis) {
                let mut last = None;
                for at in run.into_iter().filter_map(|i| self.place(net, i)) {
                    // A step that was taken out leaves two places at one spot.
                    lines.extend(last.filter(|last| *last != at).map(|last| [last, at]));
                    last = Some(at);
                }
            }
        }
        lines
    }

    /// Whether every net has a way. The later steps only improve it.
    pub fn complete(&self) -> bool {
        !matches!(self.stage, Stage::First(_))
    }

    pub fn done(&self) -> bool {
        self.stage == Stage::Done
    }

    /// Does a bit of work.
    pub fn step(&mut self) {
        match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::First(rank) => {
                if let Some(&net) = self.order.get(rank) {
                    self.grid.put(&self.trees[net], false);
                    self.trees[net] = self.lay(net, !self.draft);
                    self.grid.put(&self.trees[net], true);
                    self.stage = Stage::First(rank + 1);
                } else {
                    if self.draft {
                        // This may be all that is shown of it.
                        self.places = spread::spread(&self.plan, &self.grid, &self.trees, &self.kept);
                    } else {
                        self.order.extend((0..self.kept.len()).filter(|&net| self.kept[net]));
                    }
                    self.stage = Stage::Again(0, 0);
                }
            }
            Stage::Again(rank, same) => {
                self.places.clear();
                if same >= self.order.len() || self.search.looked > BUDGET {
                    self.stage = Stage::Pairs(self.crossings(), false);
                    return;
                }
                let net = self.order[rank];
                self.grid.put(&self.trees[net], false);
                let tree = self.lay(net, true);
                let better = self.price(net, &tree) + self.gain(net) < self.price(net, &self.trees[net].clone());
                if better {
                    self.trees[net] = tree;
                    self.kept[net] = false;
                }
                self.grid.put(&self.trees[net], true);
                self.stage = Stage::Again((rank + 1) % self.order.len(), if better { 0 } else { same + 1 });
            }
            Stage::Pairs(mut pairs, mut better) => {
                if let Some((a, b)) = pairs.pop().filter(|_| self.search.looked <= BUDGET) {
                    if self.swap(a, b) {
                        better = true;
                        // Others may have a better way now.
                        self.tried.retain(|pair| ![pair.0, pair.1].iter().any(|net| [a, b].contains(net)));
                    }
                    self.tried.insert((a, b));
                    self.stage = Stage::Pairs(pairs, better);
                } else if better && self.search.looked <= BUDGET {
                    self.stage = Stage::Again(0, 0);
                } else {
                    self.settle();
                }
            }
            Stage::Done => (),
        }
    }

    /// How much better a net has to get to move.
    fn gain(&self, net: usize) -> f32 {
        if self.kept[net] { GAIN + STAY } else { GAIN }
    }

    /// The best way for a net around all others.
    fn lay(&mut self, net: usize, polish: bool) -> Tree {
        let pins = &self.plan.nets[net];
        self.grid.own_walls(&self.plan, net, false);
        let tree = self.search.tree(&mut self.grid, &self.plan, pins, polish);
        self.grid.own_walls(&self.plan, net, true);
        tree
    }

    /// What a tree costs its net.
    fn price(&mut self, net: usize, tree: &Tree) -> f32 {
        self.grid.own_walls(&self.plan, net, false);
        let price = self.grid.price(tree);
        self.grid.own_walls(&self.plan, net, true);
        price
    }

    /// Lays two nets again, each one first. Returns whether that was better.
    fn swap(&mut self, a: usize, b: usize) -> bool {
        let old = [self.trees[a].clone(), self.trees[b].clone()];
        self.grid.put(&old[0], false);
        let mut least = self.price(a, &old[0]);
        self.grid.put(&old[1], false);
        least += self.price(b, &old[1]);
        let mut best = None;
        for [first, second] in [[a, b], [b, a]] {
            // The start of the other one stays free.
            let stubs = self.grid.stubs(&self.plan, &self.plan.nets[second]);
            self.grid.put(&stubs, true);
            let one = self.lay(first, true);
            self.grid.put(&stubs, false);
            let mut price = self.price(first, &one);
            self.grid.put(&one, true);
            let two = self.lay(second, true);
            price += self.price(second, &two);
            self.grid.put(&one, false);
            let new = if first == a { [one, two] } else { [two, one] };
            for (net, i) in [(a, 0), (b, 1)] {
                price += if new[i] == old[i] { 0. } else { self.gain(net) };
            }
            if price < least {
                least = price;
                best = Some(new);
            }
        }
        let better = best.is_some();
        if let Some(new) = &best {
            self.kept[a] &= new[0] == old[0];
            self.kept[b] &= new[1] == old[1];
        }
        let [one, two] = best.unwrap_or(old);
        self.grid.put(&one, true);
        self.grid.put(&two, true);
        (self.trees[a], self.trees[b]) = (one, two);
        better
    }

    /// The pairs of nets that cross and were not tried like this, the last one first.
    fn crossings(&self) -> Vec<(usize, usize)> {
        let mut all: Vec<_> = self
            .trees
            .iter()
            .enumerate()
            .flat_map(|(net, tree)| tree.iter().map(move |node| (node.0, net)))
            .collect();
        all.sort_unstable();
        let pairs: BTreeSet<_> =
            all.windows(2).filter(|pair| pair[0].0 == pair[1].0).map(|pair| (pair[0].1, pair[1].1)).collect();
        let fixed = |net: usize| self.draft && self.kept[net];
        pairs
            .into_iter()
            .filter(|pair| !self.tried.contains(pair) && !fixed(pair.0) && !fixed(pair.1))
            .rev()
            .collect()
    }

    /// The way of each of these wires, from its first to its second pin, both of one net. Empty before
    /// that net was laid.
    pub fn paths(&self, wires: &[[usize; 2]]) -> Vec<Vec<Point>> {
        let mut nets = vec![usize::MAX; self.plan.pins.len()];
        for (net, pins) in self.plan.nets.iter().enumerate() {
            pins.iter().for_each(|&pin| nets[pin] = net);
        }
        wires
            .iter()
            .map(|&[a, b]| {
                let net = nets[a];
                let ends = [a, b].map(|pin| self.grid.node(self.plan.pins[pin].at));
                let way = self.grid.way(&self.trees[net], ends);
                simple(way.into_iter().filter_map(|i| self.place(net, i)))
            })
            .collect()
    }

    /// Where the wires of a net split.
    pub fn dots(&self, net: usize) -> Vec<Point> {
        let split = self.trees[net].iter().enumerate().filter(|(_, (_, ways))| ways.count_ones() > 2);
        split.filter_map(|(i, _)| self.place(net, i)).collect()
    }

    fn place(&self, net: usize, i: usize) -> Option<Point> {
        self.places.get(net).map_or_else(|| Some(self.grid.point(self.trees[net][i].0)), |all| all[i])
    }
}

/// Without the points inside a straight line.
fn simple(points: impl Iterator<Item = Point>) -> Vec<Point> {
    let mut all: Vec<Point> = vec![];
    for at in points {
        if all.last() == Some(&at) {
            continue;
        }
        if let [.., a, b] = all[..]
            && (0..2).any(|i| a[i] == b[i] && b[i] == at[i])
        {
            all.pop();
        }
        all.push(at);
    }
    all
}

#[cfg(test)]
mod tests;
