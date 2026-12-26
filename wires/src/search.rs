//! The cheapest way from a pin to the tree of its net.
use super::grid::{DOWN, LEFT, RIGHT, UP, merged};
use super::*;

const NOWHERE: u32 = u32::MAX;

/// A node reached along one axis.
#[derive(Clone, Copy)]
struct State {
    cost: f32,
    from: u32,
    /// The search that this belongs to, one more after it was looked at.
    age: u32,
}

/// Entries by a price that never falls below that of the last one taken. Each has a place by the highest bit
/// in which its price differs from that, so entries move only a few times.
#[derive(Clone, Default)]
struct Queue {
    places: [Vec<(u32, u32)>; 32],
    last: u32,
}

impl Queue {
    fn clear(&mut self) {
        self.places.iter_mut().for_each(Vec::clear);
        self.last = 0;
    }

    fn push(&mut self, price: f32, state: u32) {
        // The bits of positive numbers sort like the numbers.
        let price = price.to_bits().max(self.last);
        self.places[(u32::BITS - (price ^ self.last).leading_zeros()) as usize].push((price, state));
    }

    /// Prices all entries again.
    fn reprice(&mut self, price: impl Fn(u32) -> f32) {
        let all: Vec<_> = self.places.iter_mut().flat_map(|place| place.drain(..)).collect();
        self.last = 0;
        all.into_iter().for_each(|(_, state)| self.push(price(state), state));
    }

    fn pop(&mut self) -> Option<(f32, u32)> {
        if self.places[0].is_empty() {
            let i = self.places.iter().position(|place| !place.is_empty())?;
            let mut all = std::mem::take(&mut self.places[i]);
            self.last = all.iter().map(|entry| entry.0).min()?;
            for (price, state) in all.drain(..) {
                self.push(f32::from_bits(price), state);
            }
            self.places[i] = all;
        }
        self.places[0].pop().map(|(price, state)| (f32::from_bits(price), state))
    }
}

#[derive(Clone)]
pub struct Search {
    states: Vec<State>,
    /// States by what it costs at least through them.
    queue: Queue,
    age: u32,
    /// The ways of the tree at each node, with [`MINE`] for all its nodes and [`LEAD`].
    mine: Vec<u8>,
    /// How far each node is at least from the tree.
    far: Vec<f32>,
    /// How many places were looked at in all.
    pub looked: usize,
    /// After so many places a search heads for its end more directly.
    patience: usize,
}

const MINE: u8 = 128;
/// A pin of this net and the way from there to where its wire may turn first.
const LEAD: u8 = 64;
/// A wire goes there only without any other way.
const LEAD_PRICE: f32 = 600.;

impl Search {
    pub fn new(grid: &Grid, patience: usize) -> Self {
        Self {
            states: vec![State { cost: 0., from: NOWHERE, age: 0 }; 2 * grid.len()],
            queue: Queue::default(),
            age: 0,
            mine: vec![0; grid.len()],
            far: vec![],
            looked: 0,
            patience,
        }
    }

    /// Joins these pins, always the one that is nearest to those before. It takes much longer to `polish`
    /// a tree of many pins.
    pub fn tree(&mut self, grid: &mut Grid, plan: &Plan, pins: &[usize], polish: bool) -> Tree {
        let mut leads = vec![];
        for &pin in pins {
            let exit = grid.exit(plan.pins[pin]);
            leads.extend(grid.stubs(plan, &[pin]).into_iter().map(|(node, _)| node).filter(|node| *node != exit));
        }
        for &node in &leads {
            self.mine[node as usize] = LEAD;
        }
        // The way out of a place that is hard to get to is found soon, but the way in only after all others.
        let price = |pin: usize| grid.price(&grid.stubs(plan, &[pin]));
        let prices: Vec<_> = pins.iter().map(|&pin| price(pin)).collect();
        let mut left = pins.to_vec();
        let first = left.remove((0..pins.len()).min_by(|&a, &b| prices[a].total_cmp(&prices[b])).unwrap());
        let mut tree = grid.stubs(plan, &[first]);
        while !left.is_empty() {
            let gap = |pin: usize| {
                let at = grid.point(grid.exit(plan.pins[pin]));
                let far = |node: u32| {
                    let to = grid.point(node);
                    (at[0] - to[0]).abs() + (at[1] - to[1]).abs()
                };
                tree.iter().map(|&(node, _)| far(node)).fold(f32::MAX, f32::min)
            };
            let gaps: Vec<_> = left.iter().map(|&pin| gap(pin)).collect();
            let next = (0..left.len()).min_by(|&a, &b| gaps[a].total_cmp(&gaps[b])).unwrap();
            let pin = left.remove(next);
            let stub = grid.stubs(plan, &[pin]);
            tree = self.join(grid, stub, tree);
        }
        if polish && pins.len() > 2 {
            tree = self.polish(grid, plan, pins, tree);
        }
        for node in leads {
            self.mine[node as usize] = 0;
        }
        tree
    }

    /// Takes each part of the way between two pins or splits out and looks for a better one.
    fn polish(&mut self, grid: &mut Grid, plan: &Plan, pins: &[usize], mut tree: Tree) -> Tree {
        let ends = |&pin: &usize| [grid.exit(plan.pins[pin]), grid.node(plan.pins[pin].at)];
        let stops: Vec<u32> = pins.iter().flat_map(ends).collect();
        let stubs = grid.stubs(plan, pins);
        let mut price = grid.price(&tree);
        let mut done = vec![];
        let end = self.looked + 8 * self.patience;
        while self.looked < end {
            let links = grid.links(&tree, &stops, &stubs);
            let Some(link) = links.into_iter().find(|link| !done.contains(link)) else { break };
            let (from, to) = grid.cut(&tree, &link);
            if to.is_empty() {
                // It is one more way between two places that are joined already.
                (price, tree) = (grid.price(&from), from);
                done.clear();
                continue;
            }
            let next = self.join(grid, from, to);
            let better = grid.price(&next);
            if better + GAIN < price {
                (tree, price) = (next, better);
                done.clear();
            } else {
                done.push(link);
            }
        }
        tree
    }

    /// Joins two parts of a net.
    fn join(&mut self, grid: &mut Grid, from: Tree, mut to: Tree) -> Tree {
        for &(node, ways) in &to {
            self.mine[node as usize] |= ways | MINE;
        }
        // A net keeps apart from itself too.
        grid.crowd(&to, true);
        let way = self.way(grid, &from, &to);
        grid.crowd(&to, false);
        for &(node, _) in &to {
            self.mine[node as usize] &= LEAD;
        }
        for pair in way.windows(2) {
            to.extend(grid.run(pair[0], pair[1]));
        }
        to.extend(from);
        merged(to)
    }

    fn way(&mut self, grid: &Grid, from: &Tree, tree: &Tree) -> Vec<u32> {
        if from.iter().any(|&(node, _)| self.mine[node as usize] & MINE != 0) {
            return vec![];
        }
        let w = grid.lines[0].len();
        // The tree is somewhere in this box.
        let (mut low, mut high) = ([usize::MAX; 2], [0; 2]);
        for &(node, _) in tree {
            let cell = grid.cell(node);
            for i in 0..2 {
                low[i] = low[i].min(cell[i]);
                high[i] = high[i].max(cell[i]);
            }
        }
        let gaps = [0, 1].map(|i| {
            let lines = &grid.lines[i];
            let (low, high) = (lines[low[i]], lines[high[i]]);
            lines.iter().map(|&line| (low - line).max(line - high).max(0.)).collect::<Vec<f32>>()
        });
        // A tree with turns fills little of its box, so the real distance leads there sooner.
        let wide = low[0] != high[0] && low[1] != high[1];
        if wide {
            self.distances(grid, tree);
        }
        let far = std::mem::take(&mut self.far);
        let ahead = |cell: [usize; 2], axis: usize| {
            let gap = [gaps[0][cell[0]], gaps[1][cell[1]]];
            let least = if wide { far[cell[1] * w + cell[0]] } else { gap[0] + gap[1] };
            least + if gap[1 - axis] > 0. { PRICES.bend } else { 0. }
        };
        self.age += 2;
        self.queue.clear();
        for &(node, ways) in from {
            let mut cost = if ways.count_ones() == 2 { PRICES.dot } else { 0. };
            if ways.count_ones() > 1 && grid.others[node as usize] != 0 {
                cost += PRICES.contact;
            }
            if self.mine[node as usize] & LEAD != 0 {
                cost += LEAD_PRICE;
            }
            for (axis, along) in [LEFT | RIGHT, UP | DOWN].into_iter().enumerate() {
                // From an end it goes on straight or turns.
                if ways.count_ones() != 1 || ways & along != 0 {
                    let state = 2 * node + axis as u32;
                    self.states[state as usize] = State { cost, from: NOWHERE, age: self.age };
                    self.queue.push(cost + ahead(grid.cell(node), axis), state);
                }
            }
        }
        let (mut best, mut end) = (f32::MAX, (NOWHERE, NOWHERE));
        let (mut haste, mut patience) = (1., self.looked + self.patience);
        while let Some((guess, state)) = self.queue.pop() {
            if guess >= best {
                break;
            }
            let State { cost, age, .. } = self.states[state as usize];
            if age != self.age {
                continue;
            }
            self.states[state as usize].age += 1;
            self.looked += 1;
            if self.looked == patience {
                (haste, patience) = (4. * haste, patience + self.patience);
                let states = &self.states;
                self.queue.reprice(|state| {
                    let (node, axis) = (state / 2, (state % 2) as usize);
                    states[state as usize].cost + haste * ahead(grid.cell(node), axis)
                });
            }
            let (node, axis) = ((state / 2) as usize, (state % 2) as usize);
            let cell = [node % w, node / w];
            let others = grid.others[node];
            for (way, turn) in [(RIGHT, 0), (LEFT, 0), (DOWN, 1), (UP, 1)] {
                let on = way == RIGHT || way == DOWN;
                let i = cell[turn];
                if if on { i + 1 == grid.lines[turn].len() } else { i == 0 } {
                    continue;
                }
                let stride = grid.stride(turn);
                let next = if on { node + stride } else { node - stride };
                let mut price = cost + grid.prices[turn][node.min(next)];
                if turn != axis {
                    price += PRICES.bend + if others != 0 { PRICES.contact } else { 0. };
                }
                let known = self.states[2 * next + turn];
                if known.age >= self.age && known.cost <= price {
                    continue;
                }
                let there = grid.others[next];
                if there != 0 {
                    let across = if turn == 0 { UP | DOWN } else { LEFT | RIGHT };
                    price += if there == across { PRICES.crossing } else { PRICES.contact };
                }
                let mine = self.mine[next];
                if mine & LEAD != 0 {
                    price += LEAD_PRICE;
                }
                if mine & MINE != 0 {
                    let ways = mine & !(MINE | LEAD);
                    price += match ways.count_ones() {
                        0 => 0.,
                        1 if ways == way => 0.,
                        1 => PRICES.bend,
                        2 => PRICES.dot,
                        _ => 0.,
                    };
                    // Two nets that cross where one of them splits look like one.
                    if there != 0 && ways != way {
                        price += PRICES.contact;
                    }
                    if price < best {
                        best = price;
                        end = (next as u32, state);
                    }
                    continue;
                }
                let known = &mut self.states[2 * next + turn];
                if known.age < self.age || price < known.cost {
                    *known = State { cost: price, from: state, age: self.age };
                    let mut to = cell;
                    to[turn] = if on { i + 1 } else { i - 1 };
                    let guess = price + haste * ahead(to, turn);
                    if guess < best {
                        self.queue.push(guess, 2 * next as u32 + turn as u32);
                    }
                }
            }
        }
        self.far = far;
        let (last, mut state) = end;
        if last == NOWHERE {
            return vec![];
        }
        let mut way = vec![last];
        while state != NOWHERE {
            let node = state / 2;
            // Without the circles that it makes to get past a place where it cannot turn.
            if let Some(i) = way.iter().position(|known| *known == node) {
                way.truncate(i);
            }
            way.push(node);
            // It can come back to where it began.
            if from.binary_search_by_key(&node, |entry| entry.0).is_ok() {
                break;
            }
            state = self.states[state as usize].from;
        }
        way
    }

    /// The length of the shortest way to the tree from everywhere, as if nothing was in between.
    fn distances(&mut self, grid: &Grid, tree: &Tree) {
        self.far.clear();
        self.far.resize(grid.len(), f32::MAX);
        for &(node, _) in tree {
            self.far[node as usize] = 0.;
        }
        let [xs, ys] = &grid.lines;
        let w = xs.len();
        for row in self.far.chunks_mut(w) {
            for i in 1..w {
                row[i] = row[i].min(row[i - 1] + xs[i] - xs[i - 1]);
            }
            for i in (1..w).rev() {
                row[i - 1] = row[i - 1].min(row[i] + xs[i] - xs[i - 1]);
            }
        }
        for y in 1..ys.len() {
            let (before, row) = self.far[(y - 1) * w..(y + 1) * w].split_at_mut(w);
            row.iter_mut().zip(before).for_each(|(far, near)| *far = far.min(*near + ys[y] - ys[y - 1]));
        }
        for y in (1..ys.len()).rev() {
            let (row, before) = self.far[(y - 1) * w..(y + 1) * w].split_at_mut(w);
            row.iter_mut().zip(before).for_each(|(far, near)| *far = far.min(*near + ys[y] - ys[y - 1]));
        }
    }
}
