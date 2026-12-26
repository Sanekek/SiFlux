//! The lines that wires can run on, and what is on them.
use super::*;

pub const RIGHT: u8 = 1;
pub const DOWN: u8 = 2;
pub const LEFT: u8 = 4;
pub const UP: u8 = 8;

/// Below this the gaps of two crossings would touch.
const NARROW: f32 = 6.;
/// The price of a pixel beside a wire that is as near as this, or at least less than a lane away.
const TIGHT: u16 = 20;
const BESIDE: u16 = 2;
/// The price of a line at a place as near to the end or turn of another net. A way has two lines there.
const CORNER: u32 = 100;

#[derive(Clone)]
pub struct Grid {
    /// The places of the lines, first those that go down.
    pub lines: [Vec<f32>; 2],
    /// For each node, how many nets go on to the right and down from it.
    used: [Vec<u8>; 2],
    /// The directions in which nets go on from each node.
    pub others: Vec<u8>,
    /// What walls and the corners of nets add to the price of the lines to the right and down from each node.
    /// Whole numbers, so that nothing stays behind.
    walls: [Vec<u32>; 2],
    /// What nets beside these lines add for each pixel.
    beside: [Vec<u16>; 2],
    /// The price of these lines in all.
    pub prices: [Vec<f32>; 2],
    /// For each line, those near it on both sides, with their distance in lines and the price of a pixel beside
    /// a wire on them.
    near: [Vec<Vec<(isize, u16)>>; 2],
}

/// Lines for wires beside each other, close to both ends of a gap and wider apart in the middle.
fn fill(lines: &mut Vec<f32>, from: f32, to: f32) {
    let (mut a, mut b, mut step) = (from, to, PITCH);
    for n in 0.. {
        if b - a < 1.6 * step {
            return;
        }
        a += step;
        lines.push(a);
        if b - a < 1.6 * step {
            return;
        }
        b -= step;
        lines.push(b);
        if n > 0 {
            step *= 2.;
        }
    }
}

impl Grid {
    /// The lines for a plan. These wires get theirs too.
    pub fn new(plan: &Plan, wires: &[Vec<Line>]) -> Self {
        let lines = [0, 1].map(|axis| {
            let mut lines: Vec<f32> = plan
                .nets
                .iter()
                .filter(|net| net.len() > 1)
                .flatten()
                .flat_map(|&pin| {
                    let pin = plan.pins[pin];
                    [pin.at[axis], pin.at[axis] + pin.out[axis] * PITCH]
                })
                .chain(wires.iter().flatten().flatten().map(|at| at[axis]))
                .collect();
            if lines.is_empty() {
                return lines;
            }
            lines.sort_by(f32::total_cmp);
            lines.dedup();
            // A gap between two parts may have room for just one wire.
            let mut sides: Vec<f32> = plan
                .walls
                .iter()
                .filter(|wall| wall.kind == Kind::Part)
                .map(|wall| wall.area.grown(wall.margin))
                .flat_map(|area| [area.min[axis], area.max[axis]])
                .collect();
            sides.sort_by(f32::total_cmp);
            for side in sides {
                let i = lines.partition_point(|&line| line < side);
                let free = |line: Option<&f32>| line.is_none_or(|line| (line - side).abs() >= NARROW);
                if free(lines.get(i)) && free(i.checked_sub(1).and_then(|i| lines.get(i))) {
                    lines.insert(i, side);
                }
            }
            for i in 1..lines.len() {
                let (from, to) = (lines[i - 1], lines[i]);
                fill(&mut lines, from, to);
            }
            let (low, high) = lines.iter().fold((f32::MAX, f32::MIN), |(a, b), &line| (a.min(line), b.max(line)));
            for n in 1..=plan.nets.len().clamp(4, 12) {
                lines.extend([low - n as f32 * PITCH, high + n as f32 * PITCH]);
            }
            lines.sort_by(f32::total_cmp);
            lines
        });
        let count = lines[0].len() * lines[1].len();
        let near = [0, 1].map(|axis| {
            let across = &lines[1 - axis];
            let near = |i: usize| {
                let mut near = vec![];
                for (j, line) in across.iter().enumerate() {
                    let gap = (line - across[i]).abs();
                    if i != j && gap < PITCH - 0.5 {
                        near.push((j as isize - i as isize, if gap < NARROW { TIGHT } else { BESIDE }));
                    }
                }
                near
            };
            (0..across.len()).map(near).collect()
        });
        let mut grid = Self {
            near,
            used: [vec![0; count], vec![0; count]],
            others: vec![0; count],
            walls: [vec![0; count], vec![0; count]],
            beside: [vec![0; count], vec![0; count]],
            prices: [vec![0.; count], vec![0.; count]],
            lines,
        };
        for axis in 0..2 {
            for node in 0..count {
                grid.reprice(axis, node);
            }
        }
        for wall in &plan.walls {
            grid.wall(wall, true);
        }
        grid
    }

    pub fn len(&self) -> usize {
        self.others.len()
    }

    /// Adds up the price of a line.
    fn reprice(&mut self, axis: usize, node: usize) {
        let i = self.cell(node as u32)[axis];
        // The last one leads nowhere.
        let length = self.lines[axis].get(i + 1).map_or(0., |end| end - self.lines[axis][i]);
        self.prices[axis][node] =
            self.walls[axis][node] as f32 + length * (1. + f32::from(self.beside[axis][node]));
    }

    /// From a node to the next one along an axis.
    pub fn stride(&self, axis: usize) -> usize {
        if axis == 0 { 1 } else { self.lines[0].len() }
    }

    pub fn node(&self, at: Point) -> u32 {
        let [x, y] = [0, 1].map(|axis| self.lines[axis].partition_point(|&line| line < at[axis]));
        (y * self.lines[0].len() + x) as u32
    }

    pub fn cell(&self, node: u32) -> [usize; 2] {
        let w = self.lines[0].len();
        [node as usize % w, node as usize / w]
    }

    pub fn point(&self, node: u32) -> Point {
        let [x, y] = self.cell(node);
        [self.lines[0][x], self.lines[1][y]]
    }

    fn wall(&mut self, wall: &Wall, build: bool) {
        if wall.kind == Kind::Text {
            self.cover(wall.area, PRICES.text, build);
            return;
        }
        self.cover(wall.area, PRICES.part, build);
        if wall.margin > 0. {
            // A bit too close is better than a turn.
            self.cover(wall.area.grown(wall.margin), PRICES.near, build);
            self.cover(wall.area.grown(0.6 * wall.margin), PRICES.close, build);
        }
    }

    fn cover(&mut self, area: Area, [once, rate]: [f32; 2], build: bool) {
        for axis in 0..2 {
            let (along, across) = (&self.lines[axis], &self.lines[1 - axis]);
            let (min, max) = (area.min, area.max);
            // A wire may touch the side of a wall.
            let first = along.partition_point(|&line| line <= min[axis]).saturating_sub(1);
            let last = along.partition_point(|&line| line < max[axis]).min(along.len().saturating_sub(1));
            let from = across.partition_point(|&line| line <= min[1 - axis]);
            let to = across.partition_point(|&line| line < max[1 - axis]);
            let (step, side) = (self.stride(axis), self.stride(1 - axis));
            for i in first..last {
                let price = (once + rate * (self.lines[axis][i + 1] - self.lines[axis][i])) as u32;
                for j in from..to {
                    let node = j * side + i * step;
                    let wall = &mut self.walls[axis][node];
                    *wall = if build { *wall + price } else { *wall - price };
                    self.reprice(axis, node);
                }
            }
        }
    }

    /// Takes down the walls that only this net may pass, or builds them again.
    pub fn own_walls(&mut self, plan: &Plan, net: usize, build: bool) {
        for wall in plan.walls.iter().filter(|wall| wall.pin.is_some_and(|pin| plan.nets[net].contains(&pin))) {
            self.wall(wall, build);
        }
    }

    /// The straight start at each pin.
    pub fn stubs(&self, plan: &Plan, pins: &[usize]) -> Tree {
        let mut tree = Tree::new();
        for &pin in pins {
            tree.extend(self.stub(plan.pins[pin]));
        }
        merged(tree)
    }

    fn stub(&self, pin: Pin) -> Tree {
        let from = self.node(pin.at);
        let to = self.node([0, 1].map(|axis| pin.at[axis] + pin.out[axis] * PITCH));
        self.run(from, to)
    }

    /// Where the wire of a pin may turn first.
    pub fn exit(&self, pin: Pin) -> u32 {
        self.node([0, 1].map(|axis| pin.at[axis] + pin.out[axis] * PITCH))
    }

    /// A straight line between two nodes.
    pub fn run(&self, from: u32, to: u32) -> Tree {
        let (a, b) = (from.min(to), from.max(to));
        if a == b {
            return vec![(a, 0)];
        }
        let axis = usize::from(self.cell(a)[0] == self.cell(b)[0]);
        let (on, back) = [(RIGHT, LEFT), (DOWN, UP)][axis];
        (a..=b)
            .step_by(self.stride(axis))
            .map(|node| {
                (
                    node,
                    if node == a {
                        on
                    } else if node == b {
                        back
                    } else {
                        on | back
                    },
                )
            })
            .collect()
    }

    /// Puts a net on the grid or takes it off.
    pub fn put(&mut self, tree: &Tree, on: bool) {
        for &(node, ways) in tree {
            for (axis, way) in [RIGHT, DOWN].into_iter().enumerate() {
                if ways & way != 0 {
                    let node = node as usize;
                    let next = node + self.stride(axis);
                    let count = &mut self.used[axis][node];
                    *count = if on { *count + 1 } else { *count - 1 };
                    // The last net that goes makes the line free, and the first one takes it.
                    if *count == u8::from(on) {
                        let back = [LEFT, UP][axis];
                        self.others[node] ^= way;
                        self.others[next] ^= back;
                    }
                }
            }
        }
        self.crowd(tree, on);
    }

    /// Makes the lines beside a net dearer, or puts them back.
    pub fn crowd(&mut self, tree: &Tree, on: bool) {
        for &(node, ways) in tree {
            if ways != RIGHT | LEFT && ways != DOWN | UP {
                self.corner(node, on);
            }
            for (axis, way) in [RIGHT, DOWN].into_iter().enumerate() {
                if ways & way != 0 {
                    let side = self.stride(1 - axis) as isize;
                    let lane = self.cell(node)[1 - axis];
                    for i in 0..self.near[axis][lane].len() {
                        let (lines, rate) = self.near[axis][lane][i];
                        let beside = (node as isize + lines * side) as usize;
                        let sum = &mut self.beside[axis][beside];
                        *sum = if on { *sum + rate } else { *sum - rate };
                        self.reprice(axis, beside);
                    }
                }
            }
        }
    }

    /// Another net that comes this close to an end or a turn looks like it goes on there.
    fn corner(&mut self, node: u32, on: bool) {
        let cell = self.cell(node);
        let [xs, ys] = [0, 1].map(|axis| {
            let near = self.near[1 - axis][cell[axis]].iter().filter(|(_, rate)| *rate == TIGHT);
            near.map(|(lines, _)| *lines).chain([0]).collect::<Vec<_>>()
        });
        let [w, h] = [0, 1].map(|axis| self.lines[axis].len() as isize);
        for (&x, &y) in xs.iter().flat_map(|x| ys.iter().map(move |y| (x, y))).filter(|at| *at != (&0, &0)) {
            let (x, y) = (cell[0] as isize + x, cell[1] as isize + y);
            let beside = (y * w + x) as usize;
            let around = [(x + 1 < w, 0, beside), (x > 0, 0, beside.wrapping_sub(1))]
                .into_iter()
                .chain([(y + 1 < h, 1, beside), (y > 0, 1, beside.wrapping_sub(w as usize))]);
            for (_, axis, edge) in around.filter(|edge| edge.0) {
                let sum = &mut self.walls[axis][edge];
                *sum = if on { *sum + CORNER } else { *sum - CORNER };
                self.reprice(axis, edge);
            }
        }
    }

    /// The straight parts of a tree along an axis, as places in it.
    pub fn runs(&self, tree: &Tree, axis: usize) -> Vec<Vec<usize>> {
        let (on, back) = [(RIGHT, LEFT), (DOWN, UP)][axis];
        let starts = (0..tree.len()).filter(|&i| tree[i].1 & on != 0 && tree[i].1 & back == 0);
        starts
            .map(|start| {
                let mut run = vec![start];
                while tree[run[run.len() - 1]].1 & on != 0 {
                    let next = tree[run[run.len() - 1]].0 + self.stride(axis) as u32;
                    run.push(tree.binary_search_by_key(&next, |entry| entry.0).unwrap());
                }
                run
            })
            .collect()
    }

    /// The price of a net between all others.
    pub fn price(&self, tree: &Tree) -> f32 {
        let mut price = 0.;
        for &(node, ways) in tree {
            let node = node as usize;
            for (axis, way) in [RIGHT, DOWN].into_iter().enumerate() {
                if ways & way != 0 {
                    price += self.prices[axis][node];
                }
            }
            price += match ways.count_ones() {
                0 | 1 => 0.,
                2 if ways == RIGHT | LEFT || ways == DOWN | UP => 0.,
                2 => PRICES.bend,
                _ => PRICES.dot,
            };
            let others = self.others[node];
            if others != 0 {
                let straight = |ways: u8| ways == RIGHT | LEFT || ways == DOWN | UP;
                price += if straight(ways) && straight(others) && ways != others {
                    PRICES.crossing
                } else {
                    PRICES.contact
                };
            }
        }
        price
    }

    fn neighbors(&self, node: u32) -> [(u8, u32); 4] {
        let w = self.lines[0].len() as u32;
        [(RIGHT, node + 1), (DOWN, node + w), (LEFT, node.wrapping_sub(1)), (UP, node.wrapping_sub(w))]
    }

    /// The ways between two of these places or splits, without a stop on them. The straight start at a pin is
    /// in none.
    pub fn links(&self, tree: &Tree, stops: &[u32], stubs: &Tree) -> Vec<Vec<u32>> {
        let ways = |node: u32| tree[tree.binary_search_by_key(&node, |entry| entry.0).unwrap()].1;
        let fixed = |node: u32, way: u8| {
            stubs.binary_search_by_key(&node, |entry| entry.0).is_ok_and(|i| stubs[i].1 & way != 0)
        };
        let stop = |node: u32, ways: u8| ways.count_ones() != 2 || stops.contains(&node);
        let mut links = vec![];
        for &(start, all) in tree.iter().filter(|(node, ways)| stop(*node, *ways)) {
            for (way, next) in self.neighbors(start) {
                if all & way == 0 || fixed(start, way) {
                    continue;
                }
                let mut link = vec![start, next];
                while !stop(link[link.len() - 1], ways(link[link.len() - 1])) {
                    let (last, at) = (link[link.len() - 2], link[link.len() - 1]);
                    let on = ways(at);
                    let next = self.neighbors(at).into_iter().find(|(way, next)| on & way != 0 && *next != last);
                    link.push(next.unwrap().1);
                }
                if link[0] < link[link.len() - 1] {
                    links.push(link);
                }
            }
        }
        links
    }

    /// The two parts of a tree without this link.
    pub fn cut(&self, tree: &Tree, link: &[u32]) -> (Tree, Tree) {
        let mut left = tree.clone();
        for pair in link.windows(2) {
            for (node, ways) in self.run(pair[0], pair[1]) {
                let i = left.binary_search_by_key(&node, |entry| entry.0).unwrap();
                left[i].1 &= !ways;
            }
        }
        left.retain(|&(node, ways)| ways != 0 || node == link[0] || node == link[link.len() - 1]);
        let mut found = vec![false; left.len()];
        let mut open = vec![link[0]];
        while let Some(node) = open.pop() {
            let i = left.binary_search_by_key(&node, |entry| entry.0).unwrap();
            if !std::mem::replace(&mut found[i], true) {
                open.extend(
                    self.neighbors(node).into_iter().filter(|(way, _)| left[i].1 & way != 0).map(|(_, n)| n),
                );
            }
        }
        let part =
            |side: bool| left.iter().zip(&found).filter(|(_, found)| **found == side).map(|(n, _)| *n).collect();
        (part(true), part(false))
    }

    /// The nodes of a tree on the way between two of them, as their places in it.
    pub fn way(&self, tree: &Tree, [from, to]: [u32; 2]) -> Vec<usize> {
        let find = |node: u32| tree.binary_search_by_key(&node, |entry| entry.0).ok();
        let (Some(start), Some(end)) = (find(from), find(to)) else { return vec![] };
        let mut before = vec![usize::MAX; tree.len()];
        before[end] = end;
        let mut queue = std::collections::VecDeque::from([end]);
        while let Some(i) = queue.pop_front() {
            if i == start {
                break;
            }
            let (node, ways) = tree[i];
            for (way, next) in self.neighbors(node) {
                if ways & way != 0
                    && let Some(j) = find(next)
                    && before[j] == usize::MAX
                {
                    before[j] = i;
                    queue.push_back(j);
                }
            }
        }
        if before[start] == usize::MAX {
            return vec![];
        }
        let mut way = vec![start];
        let mut at = start;
        while at != end {
            at = before[at];
            way.push(at);
        }
        way
    }
}

/// Puts the parts of a tree together.
pub fn merged(mut tree: Tree) -> Tree {
    tree.sort_unstable();
    tree.dedup_by(|b, a| {
        let same = a.0 == b.0;
        if same {
            a.1 |= b.1;
        }
        same
    });
    tree
}
