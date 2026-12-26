//! Tidy up: places all parts anew. Parts that are wired to each other form a group whose signals go away from
//! the board, and the groups stand beside the board in the order of its pins.
use super::{
    apart::stacked,
    geometry::Part,
    route::{PITCH, score::score},
    tidy::cost,
    *,
};
use std::sync::{
    Arc,
    mpsc::{Receiver, TryRecvError, channel},
};

/// Between two parts of a group, with their captions and symbols.
const BESIDE: f32 = 14.;
/// Between two groups, so that wires fit through.
const BETWEEN: f32 = 44.;
/// More parts at one pin of the board stay apart, such as the keys of a keypad.
const SHARED: usize = 4;
/// The most arrangements that are compared, and those whose wires are laid for it.
const COMPARED: usize = 240;
const LAID: usize = 4;
/// Groups that are higher than this together get another column.
const HIGH: f32 = 2400.;

/// The part of a pin.
fn owner(pin: &str) -> &str {
    pin.split_once('.').map_or(pin, |(id, _)| id)
}

/// A part in a group. Its place and all others here are seen from the middle of the group's first column.
struct Member {
    id: String,
    angle: u64,
    at: Vec2,
}

/// Parts that belong together, as they stand on one side of the board.
struct Form {
    members: Vec<Member>,
    room: Rect,
}

struct Group {
    /// The family and number of its pins on the board. Groups without any come last.
    rank: (usize, f32),
    pins: usize,
    /// The group on the left and on the right.
    forms: [Form; 2],
    /// The side that its displays need, as they stay upright.
    side: Option<usize>,
}

/// Where the groups go.
#[derive(Clone)]
struct Arrangement {
    /// The side of each group.
    sides: Vec<usize>,
    /// The most columns on each side.
    columns: usize,
    /// How far each side is above or below the middle of the board.
    lift: [f32; 2],
}

/// What a part needs around its middle, turned in this way.
struct Shape {
    room: Rect,
    bounds: Rect,
    /// Each pin and the way its wire leaves.
    pins: BTreeMap<String, route::Port>,
}

struct Plan<'a> {
    info: &'a Value,
    diagram: Diagram,
    /// The pins of each net that needs wires.
    nets: Vec<Vec<&'a str>>,
    /// The nets of each part.
    of: BTreeMap<&'a str, Vec<usize>>,
    /// How many parts a signal passes on its way from the board.
    depth: BTreeMap<&'a str, usize>,
}

/// The tidy circuit, or nothing if it is tidy already.
type Answer = std::result::Result<Option<Value>, &'static str>;

/// A thread that tidies up. It ends when this is gone.
pub(super) struct Tidying {
    /// The circuit that it was asked for.
    pub graph: Value,
    result: Receiver<Answer>,
    _wanted: Arc<()>,
}

impl Tidying {
    pub fn start(graph: &Value) -> Result<Self> {
        let mut next = graph.clone();
        next["version"] = json!(2);
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&next)?)?;
        let (send, result) = channel();
        let wanted = Arc::new(());
        let asked = Arc::downgrade(&wanted);
        std::thread::Builder::new().name("siflux-tidy".into()).spawn(move || {
            let _ = send.send(neat(&info, &|| asked.strong_count() > 0));
        })?;
        Ok(Self { graph: graph.clone(), result, _wanted: wanted })
    }

    /// The answer when it is ready.
    pub fn take(&self) -> Option<Answer> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Tidying up failed. The circuit is as it was.")),
        }
    }
}

/// Places the parts of a circuit anew.
fn neat(old: &Value, wanted: &dyn Fn() -> bool) -> Answer {
    let now = Diagram::new(&old["graph"], old);
    // The board goes to the grid first, so that parts can be right beside its pins.
    let mid = now.parts["uno"].mid.to_vec2();
    let mut info = old.clone();
    info["graph"]["layout"]["uno"] = position(origin(&old["graph"], "uno") + snap(mid, false) - mid);
    let info = &info;
    let plan = Plan::new(info);
    let groups = plan.groups();
    let height: f32 = groups.iter().map(|group| group.forms[1].room.height() + BETWEEN).sum();
    let least = (height / 2. / HIGH).ceil().max(1.) as usize;
    let mut found: Vec<(f32, Arrangement)> = vec![];
    for sides in sides(&groups) {
        for columns in least..least + 3 {
            if !wanted() {
                return Ok(None);
            }
            let all = Arrangement { sides: sides.clone(), columns, lift: [0.; 2] };
            // With few groups, more columns change nothing.
            let Some((used, g)) = plan.place(&groups, &all) else { continue };
            if used < columns && columns > least {
                break;
            }
            found.push((guess(&Diagram::new(&g, info)), all));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(LAID);
    if found.is_empty() {
        let far = origin(&info["graph"], "uno").abs().max_elem() > 1000.;
        return Err(if far {
            "There is no room beside the board. Move it to the middle first."
        } else {
            "This circuit is too big to tidy up."
        });
    }
    // A little higher or lower, more parts may be right beside their pins.
    for (least, best) in &mut found {
        for side in 0..2 {
            for by in [-3., -2., -1., 1., 2., 3.] {
                let mut other = best.clone();
                other.lift[side] = by * GRID;
                let Some((_, g)) = plan.place(&groups, &other) else { continue };
                let cost = guess(&Diagram::new(&g, info));
                if cost < *least {
                    (*least, *best) = (cost, other);
                }
            }
        }
    }
    // The circuit as it is goes last, so it only stays if it is better.
    let all = found
        .iter()
        .filter_map(|(_, all)| plan.place(&groups, all))
        .map(|(_, g)| (Diagram::new(&g, info), Some(g)));
    let now = (!stacked(&now)).then_some((now, None));
    let mut all: Vec<_> = all.chain(now).map(|(d, g)| (Routes::new(&d), d, g)).collect();
    while all.iter_mut().fold(false, |more, (routes, d, _)| routes.advance(d) | more) {
        if !wanted() {
            return Ok(None);
        }
    }
    let price = |(routes, d, _): &(Routes, Diagram, _)| score(d, routes).total() + spread(d);
    let best = all.into_iter().map(|all| (price(&all), all.2)).min_by(|a, b| a.0.total_cmp(&b.0));
    let same = |g: &Value| ["layout", "rotations"].iter().all(|key| g[key] == old["graph"][key]);
    Ok(best.and_then(|(_, g)| g).filter(|g| !same(g)))
}

/// A drawing that is much wider or higher than others is harder to read.
fn spread(d: &Diagram) -> f32 {
    let size = d.parts.values().map(Part::body).fold(Rect::NOTHING, Rect::union).size();
    0.5 * (size.x + 1.6 * size.y)
}

/// About what the wires will cost.
fn guess(d: &Diagram) -> f32 {
    let wires = d.wires.iter().enumerate().filter(|(i, _)| !d.hidden.contains(i));
    let ends: Vec<_> = wires.map(|(_, pair)| (pair, pair.each_ref().map(|pin| d.pins[pin]))).collect();
    let turn = |a: Pos2, b: Pos2, c: Pos2| (b - a).x * (c - a).y - (b - a).y * (c - a).x;
    let mut sum = spread(d);
    for (i, (pair, [a, b])) in ends.iter().enumerate() {
        sum += cost(*a, *b);
        for (other, [c, e]) in &ends[..i] {
            let cross =
                turn(a.0, b.0, c.0) * turn(a.0, b.0, e.0) < 0. && turn(c.0, e.0, a.0) * turn(c.0, e.0, b.0) < 0.;
            sum += if cross && d.pin_net[&pair[0]] != d.pin_net[&other[0]] { 90. } else { 0. };
        }
    }
    sum
}

/// Which groups go to the left. The board has low numbers there, and then the others in their order.
fn sides(groups: &[Group]) -> Vec<Vec<usize>> {
    let of = |family: usize| {
        (0..groups.len()).filter(|&i| groups[i].side.is_none() && groups[i].rank.0 == family).collect::<Vec<_>>()
    };
    let (digital, analog) = (of(1), of(2));
    let cuts = |count: usize, most: usize| (0..=count.min(most)).map(move |i| i * count / count.min(most).max(1));
    let most = (COMPARED / 3 / (analog.len().min(6) + 1)).max(2);
    let mut all = vec![];
    for left in cuts(digital.len(), most) {
        for low in cuts(analog.len(), 6) {
            let mut sides: Vec<_> = groups.iter().map(|group| group.side.unwrap_or(1)).collect();
            digital[..left].iter().chain(&analog[..low]).for_each(|&i| sides[i] = 0);
            all.push(sides);
        }
    }
    all
}

/// The places closest to these that keep the order and leave enough room: each at least `gaps` after the one
/// before.
fn settle(wish: &[f32], gaps: &[f32]) -> Vec<f32> {
    let mut after = 0.;
    let offsets: Vec<f32> = gaps
        .iter()
        .map(|gap| {
            after += gap;
            after
        })
        .collect();
    let mut blocks: Vec<(f32, usize)> = vec![];
    for (wish, offset) in wish.iter().zip(&offsets) {
        blocks.push((wish - offset, 1));
        while let [.., (a, n), (b, m)] = blocks[..]
            && a > b
        {
            blocks.truncate(blocks.len() - 2);
            blocks.push(((a * n as f32 + b * m as f32) / (n + m) as f32, n + m));
        }
    }
    let base = blocks.iter().flat_map(|&(at, count)| std::iter::repeat_n(at, count));
    let mut last = f32::NEG_INFINITY;
    let on_grid = base.zip(&offsets).zip(gaps).map(|((base, offset), gap)| {
        let at = ((base + offset) / GRID).round() * GRID;
        last = if at < last + gap { ((last + gap) / GRID).ceil() * GRID } else { at };
        last
    });
    on_grid.collect()
}

impl<'a> Plan<'a> {
    fn new(info: &'a Value) -> Self {
        let diagram = Diagram::new(&info["graph"], info);
        let nets = info["nets"].as_array().into_iter().flatten().filter_map(Value::as_array);
        let nets: Vec<Vec<&str>> = nets
            .map(|net| net.iter().filter_map(Value::as_str).collect::<Vec<_>>())
            .filter(|net| net.len() > 1 && !net.iter().any(|pin| diagram.supplied.contains_key(*pin)))
            .collect();
        let ids = info["graph"]["parts"].as_object().into_iter().flat_map(|parts| parts.keys());
        let mut of: BTreeMap<&str, Vec<usize>> = ids.map(|id| (id.as_str(), vec![])).collect();
        for (i, net) in nets.iter().enumerate() {
            for id in net.iter().map(|pin| owner(pin)).collect::<BTreeSet<_>>() {
                of.entry(id).or_default().push(i);
            }
        }
        let mut plan = Self { info, diagram, nets, of, depth: BTreeMap::new() };
        plan.measure();
        plan
    }

    fn at_board(&self, net: usize) -> bool {
        self.nets[net].iter().any(|pin| owner(pin) == "uno")
    }

    fn measure(&mut self) {
        let mut open: Vec<&str> = self.of.keys().copied().filter(|id| *id != "uno").collect();
        let first = |plan: &Self, id: &&str| plan.of[*id].iter().any(|net| plan.at_board(*net));
        let mut now: Vec<_> = open.iter().copied().filter(|id| first(self, id)).collect();
        let mut depth = 0;
        while !open.is_empty() {
            if now.is_empty() {
                // Nothing of the rest reaches the board. The part with the most wires leads.
                depth = 0;
                let most = open.iter().copied().rev().max_by_key(|id| self.of[id].len());
                now.extend(most);
            }
            for id in &now {
                self.depth.insert(id, depth);
            }
            open.retain(|id| !self.depth.contains_key(id));
            let nets: BTreeSet<_> =
                now.iter().flat_map(|id| &self.of[id]).filter(|net| !self.at_board(**net)).collect();
            now = open.iter().copied().filter(|id| self.of[id].iter().any(|net| nets.contains(net))).collect();
            depth += 1;
        }
    }

    /// The parts that stand together.
    fn together(&self) -> Vec<Vec<&'a str>> {
        let mut group: BTreeMap<&str, usize> = self.depth.keys().enumerate().map(|(i, id)| (*id, i)).collect();
        let mut order: Vec<_> = (0..self.nets.len()).collect();
        order.sort_by_key(|net| self.at_board(*net));
        for net in order {
            let own: BTreeSet<_> =
                self.nets[net].iter().filter_map(|pin| group.get(owner(pin)).copied()).collect();
            let Some(&to) = own.first() else { continue };
            let count = group.iter().filter(|(id, i)| own.contains(i) && self.depth[*id] == 0).count();
            if self.at_board(net) && count > SHARED {
                continue;
            }
            group.values_mut().filter(|i| own.contains(i)).for_each(|i| *i = to);
        }
        let mut all: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for (id, i) in group {
            all.entry(i).or_default().push(id);
        }
        all.into_values().collect()
    }

    /// How the part should be turned on this side: with its pins to what they are wired to.
    fn angle(&self, id: &str, side: usize) -> u64 {
        let part = &self.diagram.parts[id];
        let value = Some(&self.info["components"][id]["value"]);
        if matches!(part.kind.as_str(), "Junction" | "Ground")
            || symbol::display_bounds(&part.kind, value).is_some()
        {
            return 0;
        }
        let away = if side == 0 { -Vec2::X } else { Vec2::X };
        let turns: &[u64] =
            if part.pins.len() == 3 && !symbol::tall(&part.kind) { &[0, 90, 180, 270] } else { &[0, 180] };
        let fit = |angle: u64| {
            let pins = part.pins.iter().map(|(pin, (_, out))| {
                let out = rotate(*out, (angle + 360 - part.angle) % 360);
                let net = self.of[id].iter().find(|net| self.nets[**net].contains(&pin.as_str()));
                match (net, self.diagram.supplied.get(pin)) {
                    (Some(net), _) => {
                        let peers = self.nets[*net].iter().map(|pin| owner(pin)).filter(|other| *other != id);
                        let near =
                            peers.map(|other| self.depth.get(other).map_or(-1, |depth| *depth as i32)).min();
                        match near.map(|near| near.cmp(&(self.depth[id] as i32))) {
                            Some(std::cmp::Ordering::Less) => -out.dot(away),
                            Some(std::cmp::Ordering::Greater) => out.dot(away),
                            _ => 0.,
                        }
                    }
                    (_, Some(rail)) => 0.1 * if *rail == "GND" { out.y } else { -out.y },
                    _ => 0.,
                }
            });
            pins.sum::<f32>()
        };
        turns.iter().copied().rev().max_by(|a, b| fit(*a).total_cmp(&fit(*b))).unwrap_or(0)
    }

    /// The room of all parts if they are turned for this side.
    fn shapes(&self, side: usize) -> BTreeMap<&'a str, (u64, Shape)> {
        // Far from each other, the supplies get the symbols that they like best.
        let most = self.diagram.parts.values().map(|part| part.body().size().max_elem()).fold(0., f32::max);
        let mut g = self.info["graph"].clone();
        g["rotations"] = json!({});
        for (i, id) in self.of.keys().enumerate() {
            let part = &self.diagram.parts[*id];
            let to = vec2((i % 16) as f32, (i / 16) as f32) * (2. * most + 400.);
            g["layout"][*id] = position(origin(&g, id) + to - part.mid.to_vec2());
            if *id != "uno" {
                g["rotations"][*id] = json!(self.angle(id, side));
            }
        }
        let d = Diagram::new(&g, self.info);
        let shape = |id: &&'a str| {
            let part = &d.parts[*id];
            let marks = part.pins.iter().filter_map(|(pin, _)| d.marks.get(pin)).map(|mark| mark.area);
            let mid = part.mid.to_vec2();
            let room = marks.fold(part.body(), Rect::union).translate(-mid);
            let pins = part.pins.iter().map(|(pin, (at, out))| (pin.clone(), (*at - mid, *out))).collect();
            (*id, (part.angle, Shape { room, bounds: part.bounds.translate(-mid), pins }))
        };
        self.of.keys().filter(|id| **id != "uno").map(shape).collect()
    }

    fn groups(&self) -> Vec<Group> {
        let shapes = [0, 1].map(|side| self.shapes(side));
        let mut groups: Vec<_> = self
            .together()
            .into_iter()
            .map(|ids| {
                let pins: BTreeSet<_> = ids
                    .iter()
                    .flat_map(|id| &self.of[id])
                    .flat_map(|net| &self.nets[*net])
                    .filter_map(|pin| pin.strip_prefix("uno."))
                    .map(|pin| board::order(self.info, pin))
                    .collect();
                let family = pins.first().map_or(3, |pin| pin.0);
                let own: Vec<_> = pins.iter().filter(|pin| pin.0 == family).map(|pin| f32::from(pin.1)).collect();
                let number = own.iter().sum::<f32>() / own.len().max(1) as f32;
                // The terminals of a display do not turn, so they choose the side.
                let ways = ids.iter().filter(|id| {
                    let value = Some(&self.info["components"][**id]["value"]);
                    symbol::display_bounds(&self.diagram.parts[**id].kind, value).is_some()
                });
                let way: f32 = ways.flat_map(|id| shapes[1][id].1.pins.values()).map(|(_, out)| out.x).sum();
                Group {
                    rank: (family, number),
                    pins: pins.len(),
                    side: (way != 0.).then_some(usize::from(way < 0.)),
                    forms: [0, 1].map(|side| self.form(&ids, &shapes[side], side)),
                }
            })
            .collect();
        groups.sort_by(|a, b| a.rank.0.cmp(&b.rank.0).then(a.rank.1.total_cmp(&b.rank.1)));
        groups
    }

    /// Places the parts of a group in columns, one for each step away from the board.
    fn form(&self, ids: &[&'a str], shapes: &BTreeMap<&'a str, (u64, Shape)>, side: usize) -> Form {
        let shape = |id: &str| &shapes[id].1;
        // A junction stands before the parts that it joins.
        let column = |id: &str| (self.depth[id], self.diagram.parts[id].kind != "Junction");
        let mut columns: BTreeMap<_, Vec<&str>> = BTreeMap::new();
        for id in ids {
            columns.entry(column(id)).or_default().push(id);
        }
        let mut columns: Vec<_> = columns.into_values().collect();
        let mut y: BTreeMap<&str, f32> = BTreeMap::new();
        // Where the wires to these parts would be straight.
        let wish = |y: &BTreeMap<&str, f32>, id: &str, near: &[&str]| {
            let mut wishes = vec![];
            for net in &self.of[id] {
                let of = |own: bool| self.nets[*net].iter().filter(move |pin| (owner(pin) == id) == own);
                for pin in of(true) {
                    let others = of(false).filter(|pin| near.contains(&owner(pin)));
                    wishes.extend(others.map(|other| {
                        y[owner(other)] + shape(owner(other)).pins[*other].0.y - shape(id).pins[*pin].0.y
                    }));
                }
            }
            (!wishes.is_empty()).then(|| wishes.iter().sum::<f32>() / wishes.len() as f32)
        };
        let stack = |y: &mut BTreeMap<&'a str, f32>, column: &[&'a str], wishes: &[f32]| {
            let rooms: Vec<_> = column.iter().map(|id| shape(id).room).collect();
            let gap = |i: usize| if i == 0 { 0. } else { rooms[i - 1].bottom() - rooms[i].top() + BESIDE };
            let gaps: Vec<_> = (0..rooms.len()).map(gap).collect();
            y.extend(column.iter().copied().zip(settle(wishes, &gaps)));
        };
        // By the pins of the board, then what comes from a supply, and what goes to ground below.
        let rank = |id: &str| {
            let nets = self.of[id].iter().flat_map(|net| &self.nets[*net]);
            let mut pins: Vec<_> =
                nets.filter_map(|pin| pin.strip_prefix("uno.")).map(|pin| board::order(self.info, pin)).collect();
            pins.sort_unstable();
            let supplied = shape(id).pins.keys().filter_map(|pin| self.diagram.supplied.get(pin));
            (
                pins,
                supplied.map(|rail| usize::from(*rail == "GND")).sum::<usize>(),
                std::cmp::Reverse(shape(id).pins.len()),
            )
        };
        for i in 0..columns.len() {
            let (before, rest) = columns.split_at_mut(i);
            let column = &mut rest[0];
            if i == 0 {
                column.sort_by_cached_key(|id| (rank(id), id.len(), *id));
                stack(&mut y, column, &vec![0.; column.len()]);
                continue;
            }
            let near: Vec<_> = before.concat();
            let mut wishes: Vec<_> = column.iter().map(|id| (wish(&y, id, &near).unwrap_or(0.), *id)).collect();
            wishes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
            *column = wishes.iter().map(|(_, id)| *id).collect();
            stack(&mut y, column, &wishes.iter().map(|(at, _)| *at).collect::<Vec<_>>());
        }
        // What is before a column can get closer to it too, and then the column again.
        for i in (0..columns.len().saturating_sub(1)).rev().chain(1..columns.len()) {
            let near = if i + 1 < columns.len() {
                [&columns[i + 1][..], if i > 0 { &columns[i - 1] } else { &[] }].concat()
            } else {
                columns[i - 1].clone()
            };
            let wishes: Vec<_> = columns[i].iter().map(|id| wish(&y, id, &near).unwrap_or(y[id])).collect();
            stack(&mut y, &columns[i], &wishes);
        }
        let away = if side == 0 { -1. } else { 1. };
        // How far a rectangle goes to the board and away from it.
        let ends = |r: Rect| if side == 0 { [-r.right(), -r.left()] } else { [r.left(), r.right()] };
        let mut form = Form { members: vec![], room: Rect::NOTHING };
        let mut edge = 0.;
        for (i, column) in columns.iter().enumerate() {
            let wires: BTreeSet<_> = column.iter().flat_map(|id| &self.of[id]).collect();
            let lanes = if i == 0 { 0. } else { 24. + PITCH * wires.len().min(8) as f32 };
            // The pins of a column are below each other.
            let front =
                column.iter().map(|id| ends(shape(id).room)[0] - ends(shape(id).bounds)[0]).fold(0., f32::min);
            let start = edge + lanes - front;
            for id in column {
                let x = ((start - ends(shape(id).bounds)[0]) / GRID).ceil() * GRID;
                edge = edge.max(x + ends(shape(id).room)[1]);
                let at = vec2(away * x, y[id]);
                form.room = form.room.union(shape(id).room.translate(at));
                form.members.push(Member { id: (*id).to_owned(), angle: shapes[id].0, at });
            }
        }
        form
    }

    /// The circuit in this arrangement, and how many columns it has.
    fn place(&self, groups: &[Group], all: &Arrangement) -> Option<(usize, Value)> {
        let &Arrangement { ref sides, columns: count, lift } = all;
        let board = &self.diagram.parts["uno"];
        let mut g = self.info["graph"].clone();
        g["rotations"] = json!({});
        if board.angle != 0 {
            g["rotations"]["uno"] = json!(board.angle);
        }
        let mut used = 1;
        for (side, lift) in lift.iter().enumerate() {
            let all: Vec<_> =
                groups.iter().zip(sides).filter(|(_, at)| **at == side).map(|(group, _)| group).collect();
            let height = |group: &Group| group.forms[side].room.height() + BETWEEN;
            let total: f32 = all.iter().map(|group| height(group)).sum();
            let mut columns: Vec<(f32, Vec<&Group>)> = vec![];
            let mut done = 0.;
            for group in all {
                // Each column takes its share.
                let new = columns.is_empty()
                    || columns.len() < count
                        && done + height(group) / 2. > total / count as f32 * columns.len() as f32;
                if new {
                    columns.push((0., vec![]));
                }
                let column = columns.last_mut()?;
                column.0 += height(group);
                column.1.push(group);
                done += height(group);
            }
            used = used.max(columns.len());
            let away = if side == 0 { -1. } else { 1. };
            let wires: usize = columns.iter().flat_map(|(_, groups)| groups).map(|group| group.pins).sum();
            let mut edge = board.bounds.width() / 2. + 36. + PITCH * wires.min(10) as f32 * 0.7;
            for (height, groups) in columns {
                let mut y = board.bounds.center().y - (height - BETWEEN) / 2. + lift;
                let mut next = edge;
                for group in groups {
                    let form = &group.forms[side];
                    let near = if side == 0 { -form.room.right() } else { form.room.left() };
                    let x = board.bounds.center().x + away * (edge - near);
                    let at = snap(vec2(x, y - form.room.top()), false);
                    for member in &form.members {
                        let part = &self.diagram.parts[&member.id];
                        g["layout"][&member.id] =
                            position(origin(&g, &member.id) + at + member.at - part.mid.to_vec2());
                        if member.angle != 0 {
                            g["rotations"][&member.id] = json!(member.angle);
                        }
                    }
                    y = at.y + form.room.bottom() + BETWEEN;
                    next = next.max(edge + form.room.width());
                }
                edge = next + BETWEEN + 16.;
            }
        }
        if g["rotations"] == json!({}) {
            g.as_object_mut()?.remove("rotations");
        }
        let fits = g["layout"].as_object()?.keys().all(|id| origin(&g, id).abs().max_elem() <= 4096.);
        fits.then_some((used, g))
    }
}

#[cfg(test)]
mod tests {
    use super::{super::route::quality, *};

    fn tidy(g: &mut Value) -> Canvas {
        let mut c = Canvas::load(g).unwrap();
        c.execute(g, Command::Tidy);
        c.settle_tidy(g);
        c
    }

    #[test]
    fn usual_circuits_get_easier_to_read_and_stay_the_same_circuits() {
        let mut all = quality::circuits(0);
        // The one with only a matrix is tidy from the start.
        all.retain(|(name, _)| !name.starts_with("mixed10") && !name.ends_with("around") && name != "matrix");
        let totals = quality::each(&all, |name, mut before| {
            before.settle_routes();
            let old = before.info["graph"].clone();
            let mut g = old.clone();
            let mut c = tidy(&mut g);
            assert_eq!(c.error, "", "{name}");
            c.settle_routes();
            assert!(!stacked(&c.diagram), "{name}");
            assert_eq!((&g["parts"], &g["wires"]), (&old["parts"], &old["wires"]), "{name}");
            let by = origin(&g, "uno") - origin(&old, "uno");
            assert!(by.abs().max_elem() <= GRID / 2., "{name}: the board stays about where it is");
            for (id, part) in &c.diagram.parts {
                let mid = part.mid.to_vec2();
                assert!(snap(mid, false) == mid, "{name}: {id} is on the grid");
                let display = matches!(part.kind.as_str(), symbol::MATRIX | symbol::OLED | symbol::LCD);
                assert!(!display || part.angle == 0, "{name}: {id} is upright");
            }
            let again = g.clone();
            c.execute(&mut g, Command::Tidy);
            c.settle_tidy(&mut g);
            assert_eq!((c.error.as_str(), &g), ("This circuit is tidy already.", &again), "{name}");
            c.execute(&mut g, Command::Undo);
            assert_eq!(g, old, "{name} is back after one step");
            let total = |c: &Canvas| score(&c.diagram, &c.routes).total();
            c.execute(&mut g, Command::Redo);
            c.settle_routes();
            (total(&before), total(&c))
        });
        let sum = |i: usize| totals.values().map(|t| [t.0, t.1][i]).sum::<f32>();
        assert!(sum(1) * 3. < sum(0), "{totals:?}");
    }

    #[test]
    fn a_signal_goes_away_from_the_board_in_a_straight_line() {
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED","R2":"Resistor",
            "SW1":"Pushbutton"},"layout":{"uno":[0,0],"R1":[37,411],"LED1":[-301,-200],"R2":[41,415],"SW1":[500,3]},
            "rotations":{"R1":90,"LED1":180},"wires":[["uno.D9","R1.1"],["R1.2","LED1.A"],["LED1.K","uno.GND"],
            ["uno.D2","SW1.A"],["SW1.B","uno.GND"],["R2.1","uno.5V"],["R2.2","uno.D2"]]});
        let c = tidy(&mut g);
        let at = |pin: &str| c.diagram.pins[pin].0;
        let away = (at("uno.D9").x - c.diagram.parts["uno"].mid.x).signum();
        let way = ["uno.D9", "R1.1", "R1.2", "LED1.A", "LED1.K"].map(|pin| at(pin).x * away);
        assert!(way.is_sorted(), "{way:?}");
        assert_eq!(at("R1.2").y, at("LED1.A").y);
        assert!(at("R2.2").y < at("SW1.A").y, "the pull-up is above the button");
    }

    #[test]
    fn a_part_goes_level_with_its_pin_also_if_the_board_was_off_the_grid() {
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED"},
            "layout":{"uno":[7,-4],"R1":[37,411],"LED1":[-301,-200]},
            "wires":[["uno.D9","R1.1"],["R1.2","LED1.A"],["LED1.K","uno.GND"]]});
        let mut c = tidy(&mut g);
        c.settle_routes();
        assert_eq!(g["layout"]["uno"], json!([0, -10]));
        assert!(c.routes.paths.iter().all(|path| path.len() <= 2), "{:?}", c.routes.paths);
    }

    #[test]
    fn unusual_circuits_are_tidied_too_or_say_why_not() {
        // Parts without wires, some without a board, a junction, two supplies on one net and a turned board.
        let parts = json!({"uno":"Uno Rev3","A":"Resistor","B":"Battery","C":"DC motor","D":"Junction","E":"LED",
            "F":"Ground","G":"Potentiometer","H":"Buzzer","I":"Diode"});
        let wires = json!([
            ["B.+", "C.+"],
            ["C.-", "B.-"],
            ["uno.D3", "D.J"],
            ["D.J", "E.A"],
            ["D.J", "H.+"],
            ["E.K", "F.GND"],
            ["F.GND", "uno.GND"],
            ["I.A", "uno.5V"],
            ["I.A", "uno.GND"],
            ["G.W", "uno.A0"]
        ]);
        for angle in [0, 90, 180, 270] {
            let layout: serde_json::Map<_, _> =
                parts.as_object().unwrap().keys().map(|id| (id.clone(), json!([10, 20]))).collect();
            let mut g = json!({"version":2,"parts":parts,"layout":layout,"wires":wires});
            if angle != 0 {
                g["rotations"] = json!({"uno":angle});
            }
            let c = tidy(&mut g);
            assert_eq!(c.error, "", "{angle}");
            assert!(!stacked(&c.diagram), "{angle}");
            assert_eq!(c.diagram.parts["uno"].angle, angle);
        }
        // The board stays where it is, so parts may not fit beside it.
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","M":"LED matrix"},"wires":[["M.DIN","uno.D11"]],
            "layout":{"uno":[-4090,0],"M":[0,0]}});
        let before = g.clone();
        assert!(tidy(&mut g).error.contains("no room"));
        assert_eq!(g, before);
        // The first examples had no places for more parts.
        let mut g: Value = serde_json::from_str(include_str!("../../../fixtures/button.json")).unwrap();
        let g = g.get_mut("graph").map(Value::take).unwrap_or(g);
        assert!(!tidy(&mut g.clone()).error.contains("failed"));
    }

    #[test]
    fn an_edit_or_escape_ends_tidying() {
        let mut g = crate::project::Project::new("RGB").graph.unwrap();
        let mut c = Canvas::load(&g).unwrap();
        c.execute(&mut g, Command::Tidy);
        assert!(c.tidying.is_some() && !c.enabled(Command::Tidy));
        c.edit(&mut g, |_, next| next["layout"]["r1"] = json!([800, 40]));
        assert!(c.tidying.is_none());
        c.execute(&mut g, Command::Tidy);
        c.cancel();
        assert!(c.tidying.is_none() && c.undo.len() == 1);
    }

    #[test]
    fn a_run_ends_tidying_even_if_it_is_ready() {
        let mut g = crate::project::Project::new("RGB").graph.unwrap();
        let mut c = Canvas::load(&g).unwrap();
        let before = c.info["graph"].clone();
        g.clone_from(&before);
        c.execute(&mut g, Command::Tidy);
        let work = c.tidying.take().unwrap();
        let (send, result) = channel();
        send.send(work.result.recv().unwrap()).unwrap();
        c.tidying = Some(Tidying { result, ..work });
        let _ = Context::default().run(RawInput::default(), |ctx| {
            CentralPanel::default()
                .show(ctx, |ui| c.draw(ui, &mut g, Default::default(), true, &mut Default::default()));
        });
        assert!(c.tidying.is_none() && c.undo.is_empty());
        assert_eq!(g, before);
    }

    #[test]
    fn many_parts_on_one_pin_are_tidied_or_too_many() {
        for (count, error) in [(60, false), (200, true)] {
            let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","B":"Battery"},
                "layout":{"uno":[0,0],"B":[300,0]},"wires":[]});
            for i in 0..count {
                let id = format!("R{i}");
                (g["parts"][&id], g["layout"][&id]) = (json!("Resistor"), json!([600 + i % 7 * 9, i * 7]));
                g["wires"].as_array_mut().unwrap().push(json!(["B.+", format!("{id}.1")]));
            }
            let c = tidy(&mut g);
            assert_eq!(c.error.contains("too big"), error, "{count}: {}", c.error);
            assert_eq!(stacked(&c.diagram), error, "{count}");
        }
    }

    /// Prints how much better each circuit gets. `SIFLUX_ONLY`, `SIFLUX_SEED` and `SIFLUX_ROUTES` work as for the
    /// routing report. The folder gets pictures from before and after.
    #[test]
    #[ignore = "benchmark: tidies up many circuits"]
    fn tidy_report() {
        let folder = std::env::var_os("SIFLUX_ROUTES").map(std::path::PathBuf::from);
        let results = quality::each(&quality::chosen(folder.as_deref()), |name, mut before| {
            before.settle_routes();
            let start = std::time::Instant::now();
            let work = Tidying::start(&before.info["graph"]).unwrap();
            let next = work.result.recv().unwrap().unwrap();
            let took = start.elapsed().as_secs_f64() * 1000.;
            let mut after = Canvas::load(next.as_ref().unwrap_or(&before.info["graph"])).unwrap();
            after.settle_routes();
            quality::save(folder.as_deref(), &format!("{name}-1"), &before);
            quality::save(folder.as_deref(), &format!("{name}-2"), &after);
            let of = |c: &Canvas| (score(&c.diagram, &c.routes), spread(&c.diagram));
            (before.diagram.parts.len(), of(&before), of(&after), took)
        });
        println!("circuit parts total-before total-after crossings bends length spread stacked ms");
        for (name, (parts, (a, wide), (b, now), took)) in results {
            println!(
                "{name} {parts} {:.0} {:.0} {}>{} {}>{} {:.0}>{:.0} {wide:.0}>{now:.0} {}>{} {took:.0}",
                a.total(),
                b.total(),
                a.crossings,
                b.crossings,
                a.bends,
                b.bends,
                a.length,
                b.length,
                a.stacked,
                b.stacked
            );
        }
    }
}
