//! A one-shot connection reveal. Distances follow routed wires, including shared
//! trunks. Crossings and matching wire colors never imply connectivity.
use super::*;
use std::{cmp::Reverse, collections::BinaryHeap, time::Duration};

/// Seconds that something has to stay under the pointer before it lights up.
const ENTER: f64 = 0.12;
/// The same if something else is lit or still fading, and how long that stays lit when the
/// pointer leaves it. Just enough for the gap between a pin and its part.
const SWITCH: f64 = 0.07;
const LEAVE: f64 = 0.04;
/// Seconds of the way along the wires.
const REVEAL: f32 = 0.32;
/// Seconds that a pin takes to light up after the light arrives.
const ARRIVE: f32 = 0.12;
/// Seconds to full light, and back.
const GLOW: [f32; 2] = [0.14, 0.16];
/// Seconds to full darkness, and back.
const SHADE: [f32; 2] = [0.22, 0.18];

#[derive(PartialEq, Clone)]
enum Target {
    /// Chosen in the pin inspector.
    Chosen(String),
    /// Named in the code. The parts light up too.
    Called(Vec<String>),
    /// These are pointed at in the highlight mode. All the rest goes dark.
    Pin(String),
    Parts(Vec<String>),
    Wire(usize),
}

impl Target {
    fn alone(&self) -> bool {
        matches!(self, Self::Pin(_) | Self::Parts(_) | Self::Wire(_))
    }
}

fn part_kind<'a>(c: &'a Canvas, id: &str) -> &'a str {
    c.diagram
        .parts
        .get(id)
        .map(|part| part.kind.as_str())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| c.info["components"][id]["kind"].as_str().unwrap_or_default())
}

fn part_target(c: &Canvas, id: String) -> Target {
    // These stand for the place that their only pin is wired to.
    let node = matches!(part_kind(c, &id), "Ground" | "Junction");
    match c.diagram.parts.get(&id).and_then(|part| part.pins.first()) {
        Some((pin, _)) if node => Target::Pin(pin.clone()),
        _ => Target::Parts(vec![id]),
    }
}

fn hit(c: &Canvas, pt: Pos2, z: f32) -> Option<Target> {
    let d = &c.diagram;
    if let Some(pin) = d.hit(pt) {
        return Some(Target::Pin(pin));
    }
    if let Some(id) = d.body(pt) {
        return Some(part_target(c, id));
    }
    if let Some(pin) = d.mark_at(pt) {
        return Some(Target::Pin(pin.to_owned()));
    }
    let tol = (5. / z).clamp(3., 8.);
    // Reverse paint order breaks ties at a crossing.
    c.routes
        .paths
        .iter()
        .enumerate()
        .rev()
        .filter(|(i, _)| c.routes.bounds.get(*i).is_none_or(|b| !b.is_finite() || b.expand(tol).contains(pt)))
        .flat_map(|(i, path)| {
            path.windows(2).map(move |s| (i, Rect::from_two_pos(s[0], s[1]).distance_to_pos(pt)))
        })
        .filter(|(_, dist)| *dist <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| Target::Wire(i))
}

/// A pin on the wire or symbol at this place, if no part or pin is there.
pub(super) fn wire_at(c: &Canvas, pt: Pos2, z: f32) -> Option<&str> {
    if c.diagram.hit(pt).is_some() || c.diagram.body(pt).is_some() {
        return None;
    }
    match hit(c, pt, z)? {
        Target::Wire(i) => Some(&c.diagram.wires[i][0]),
        _ => c.diagram.mark_at(pt),
    }
}

/// The pins that light up for a target of the highlight mode. A part shows its own supply symbols, but not
/// everything else on those supplies.
fn reach(c: &Canvas, target: &Target) -> BTreeSet<String> {
    let d = &c.diagram;
    let from: Vec<String> = match target {
        Target::Parts(ids) => ids
            .iter()
            .filter_map(|id| d.parts.get(id))
            .flat_map(|part| &part.pins)
            .map(|(pin, _)| pin.clone())
            .collect(),
        Target::Wire(i) => d.wires[*i].to_vec(),
        Target::Pin(pin) => vec![pin.clone()],
        Target::Chosen(_) | Target::Called(_) => return BTreeSet::new(),
    };
    let mut found = c.signal(from.clone());
    // A signal ends at a supply, but a resistor or fuse between them shows which one.
    let ends: Vec<_> = found.iter().filter_map(|pin| c.passed(pin)).filter(|end| !found.contains(end)).collect();
    // Where a supply pin has no room for a symbol, follow its drawn wires to the next symbol or rail.
    let kind = |pin: &str| pin.split_once('.').map(|(id, _)| part_kind(c, id)).unwrap_or_default();
    let named = |pin: &str| {
        supply::RAILS.iter().any(|rail| pin.strip_prefix("uno.") == Some(*rail)) || kind(pin) == "Ground"
    };
    let follow_supply = |start: String, found: &mut BTreeSet<String>| {
        let mut left = vec![start];
        while let Some(pin) = left.pop() {
            if !found.insert(pin.clone()) || d.marks.contains_key(&pin) || named(&pin) {
                continue;
            }
            for (pair, _) in d.wires.iter().zip(&c.routes.paths).filter(|(_, path)| path.len() > 1) {
                if pair[0] == pin {
                    left.push(pair[1].clone());
                } else if pair[1] == pin {
                    left.push(pair[0].clone());
                }
            }
        }
    };
    for pin in from.into_iter().filter(|pin| !found.contains(pin)).collect::<Vec<_>>() {
        if matches!(target, Target::Parts(_)) {
            follow_supply(pin, &mut found);
        } else {
            if let Some(&idx) = d.pin_net.get(&pin) {
                found.extend(d.nets[idx].iter().cloned());
            } else {
                let nets = c.info["nets"].as_array().into_iter().flatten().filter_map(Value::as_array);
                let net = nets.into_iter().find(|net| net.iter().any(|end| *end == *pin));
                found.extend(net.into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
            }
            found.insert(pin);
        }
    }
    for end in ends {
        follow_supply(end, &mut found);
    }
    found
}

/// A value from 0 to 1 that never jumps. It turns around wherever it is.
#[derive(Default, Clone, Copy, PartialEq)]
struct Level(f32);

impl Level {
    const FULL: Self = Self(1.);

    fn eased(self) -> f32 {
        self.0 * self.0 * (3. - 2. * self.0)
    }

    /// Moves up or down. Returns whether there is more to go.
    fn step(&mut self, up: bool, dt: f32, seconds: [f32; 2]) -> bool {
        self.0 = if up { self.0 + dt / seconds[0] } else { self.0 - dt / seconds[1] }.clamp(0., 1.);
        self.0 != f32::from(up)
    }
}

struct Pin {
    /// How far it is from the target along the wires.
    distance: f32,
    glow: Level,
    /// How much it is kept from the dark.
    cover: Level,
}

struct Wire {
    path: Vec<Pos2>,
    spans: Vec<Span>,
    glow: Level,
}

/// The light that one target sends along its connections. It goes on and fades by itself when another target
/// takes over, so any number of them can overlap.
struct Wave {
    target: Target,
    /// The circuit changed since.
    stale: bool,
    age: f32,
    extent: f32,
    glow: Level,
    pins: BTreeMap<String, Pin>,
    /// How much each part is kept from the dark.
    parts: BTreeMap<String, Level>,
    /// The parts that are marked because the code points at them.
    called: BTreeMap<String, Level>,
    wires: BTreeMap<[String; 2], Wire>,
    /// The dots where wires meet, for the pin in [`Routes::branches`]: how far they are, and a pin that glows
    /// like them.
    branches: BTreeMap<String, Vec<(Pos2, f32, String)>>,
}

impl Wave {
    /// The share of the way that the light has gone.
    fn way(&self) -> f32 {
        1. - (1. - (self.age / REVEAL).min(1.)).powi(2)
    }

    fn radius(&self) -> f32 {
        self.extent * self.way()
    }

    fn arrived(&self, distance: f32) -> f32 {
        let left = 1. - (distance / self.extent).clamp(0., 1.);
        let time = REVEAL * (1. - left.sqrt());
        Level(((self.age - time) / ARRIVE).clamp(0., 1.)).eased()
    }

    fn settled(&self) -> bool {
        self.age >= REVEAL + ARRIVE && self.glow == Level::FULL
    }
}

#[derive(Default)]
pub(super) struct Trace {
    /// The light of the last one belongs to the current target, if there is one.
    waves: Vec<Wave>,
    lit: bool,
    /// What the pointer is on now, and since when.
    next: Option<(Option<Target>, f64)>,
    /// When the last step was, while something moves.
    last: Option<f64>,
    /// How dark all the rest is.
    shade: Level,
    /// A lighter dark for wires alone, for targets that are not pointed at.
    veil: Level,
}

pub(super) struct Span {
    pub a: Pos2,
    pub b: Pos2,
    pub start: f32,
    pub end: f32,
}

/// The light on a wire, as the lines that it has reached so far.
pub(super) struct Light {
    pub glow: f32,
    pub lines: Vec<[Pos2; 2]>,
}

impl Wire {
    /// The lit lines on this path when the light has gone so far.
    fn lines(&self, path: &[Pos2], radius: f32) -> Vec<[Pos2; 2]> {
        let mut lines = vec![];
        for span in &self.spans {
            let len = span.a.distance(span.b);
            let (left, right) = ((radius - span.start).max(0.), (radius - span.end).max(0.));
            if left + right >= len {
                lines.push([span.a, span.b]);
            } else {
                lines.extend((left > 0.).then(|| [span.a, span.a.lerp(span.b, left / len)]));
                lines.extend((right > 0.).then(|| [span.b.lerp(span.a, right / len), span.b]));
            }
        }
        if self.path == path {
            return lines;
        }
        // The wire moved meanwhile. The same shares of its new way are lit.
        let length = |path: &[Pos2]| path.windows(2).map(|s| s[0].distance(s[1])).sum::<f32>();
        let scale = length(path) / length(&self.path).max(f32::EPSILON);
        let mut start = 0.;
        let mut shares = vec![];
        for s in self.path.windows(2) {
            let on = Rect::from_two_pos(s[0], s[1]).expand(0.01);
            for [a, b] in lines.iter().filter(|[a, b]| on.contains(*a) && on.contains(*b)) {
                let (a, b) = (start + s[0].distance(*a), start + s[0].distance(*b));
                shares.push([a.min(b) * scale, a.max(b) * scale]);
            }
            start += s[0].distance(s[1]);
        }
        let (mut start, mut moved) = (0., vec![]);
        for s in path.windows(2) {
            let len = s[0].distance(s[1]);
            for [from, to] in &shares {
                let (from, to) = ((from - start).max(0.), (to - start).min(len));
                if to > from {
                    moved.push([s[0].lerp(s[1], from / len), s[0].lerp(s[1], to / len)]);
                }
            }
            start += len;
        }
        moved
    }
}

impl Trace {
    fn current(&self) -> Option<&Wave> {
        self.waves.last().filter(|_| self.lit)
    }

    /// Whether the code points at something that this part is wired to.
    #[cfg(test)]
    pub fn calls(&self, part: &str) -> bool {
        self.current().is_some_and(|wave| wave.called.contains_key(part))
    }

    /// How much this part is marked because the code points at it.
    pub fn called(&self, part: &str) -> f32 {
        let levels = self.waves.iter().filter_map(|wave| wave.called.get(part));
        levels.map(|level| level.eased()).fold(0., f32::max)
    }

    pub fn shade(&self) -> f32 {
        self.shade.eased()
    }

    pub fn veil(&self) -> f32 {
        self.veil.eased()
    }

    /// How dark this part is.
    pub fn shade_of(&self, part: &str) -> f32 {
        let covers = self.waves.iter().filter_map(|wave| wave.parts.get(part));
        self.shade() * (1. - covers.map(|cover| cover.eased()).fold(0., f32::max))
    }

    /// How dark this pin of the board is.
    pub fn shade_of_pin(&self, pin: &str) -> f32 {
        let covers = self.waves.iter().filter_map(|wave| wave.pins.get(pin));
        self.shade() * (1. - covers.map(|pin| pin.cover.eased()).fold(0., f32::max))
    }

    /// How bright this pin or its symbol is.
    pub fn glow(&self, pin: &str) -> f32 {
        let pins = self.waves.iter().filter_map(|wave| Some((wave, wave.pins.get(pin)?)));
        pins.map(|(wave, pin)| pin.glow.eased() * wave.arrived(pin.distance)).fold(0., f32::max)
    }

    /// The same for the dot at this place, where wires of the pin meet.
    pub fn glow_of_branch(&self, pin: &str, at: Pos2) -> f32 {
        let light = |wave: &Wave| {
            // It may have moved since.
            let dots = wave.branches.get(pin)?.iter();
            let (_, distance, like) = dots.min_by(|a, b| a.0.distance_sq(at).total_cmp(&b.0.distance_sq(at)))?;
            // The light does not come to every dot of a supply.
            distance.is_finite().then_some(())?;
            Some(wave.pins.get(like)?.glow.eased() * wave.arrived(*distance))
        };
        self.waves.iter().filter_map(light).fold(0., f32::max)
    }

    /// The lights on this wire, the brightest last.
    pub fn lights(&self, pair: &[String; 2], path: &[Pos2]) -> Vec<Light> {
        let wires = self.waves.iter().filter_map(|wave| Some((wave, wave.wires.get(pair)?)));
        let lit = wires.filter(|(_, wire)| wire.glow.0 > 0.);
        let mut lights: Vec<_> = lit
            .map(|(wave, wire)| {
                // Rounding must not leave a gap where two lights meet.
                let radius = if wave.age >= REVEAL { f32::INFINITY } else { wave.radius() };
                Light { glow: wire.glow.eased(), lines: wire.lines(path, radius) }
            })
            .collect();
        lights.sort_by(|a, b| a.glow.total_cmp(&b.glow));
        lights
    }

    fn wanted(canvas: &Canvas, pointer: Option<Pos2>, z: f32) -> Option<Target> {
        if canvas.highlight {
            let parts = &canvas.selected;
            match &canvas.menu {
                Some(CanvasMenu::Pin(pin)) => return Some(Target::Pin(pin.clone())),
                Some(CanvasMenu::Edit(_)) => match parts.len() {
                    0 => return None,
                    1 => return Some(part_target(canvas, parts.iter().next().unwrap().clone())),
                    _ => return Some(Target::Parts(parts.iter().cloned().collect())),
                },
                None => {
                    if let Some(target) = pointer.and_then(|pt| hit(canvas, pt, z)) {
                        return Some(target);
                    }
                }
            }
        }
        canvas.inspection_seed().map(|pin| Target::Chosen(pin.to_owned())).or_else(|| {
            let pins = canvas.called_signal();
            (!pins.is_empty()).then(|| Target::Called(pins.into_iter().collect()))
        })
    }

    pub fn update(&mut self, ctx: &Context, canvas: &Canvas, pointer: Option<Pos2>, z: f32) {
        let now = ctx.input(|i| i.time);
        let next = Self::wanted(canvas, pointer, z);
        let lit = self.current().map(|wave| &wave.target);
        if next.as_ref() == lit {
            self.next = None;
        } else {
            let alone = |target: Option<&Target>| target.is_some_and(Target::alone);
            let delay = match (alone(lit), alone(next.as_ref())) {
                (true, true) => SWITCH,
                (true, false) if canvas.highlight => LEAVE,
                (false, true) if self.shade.0 > 0. => SWITCH,
                (false, true) => ENTER,
                _ => 0.,
            };
            let since = match &self.next {
                Some((target, since)) if *target == next => *since,
                _ => now,
            };
            if now - since >= delay {
                self.next = None;
                self.lit = next.is_some();
                if let Some(target) = next {
                    self.light(canvas, target, pointer.unwrap_or_default());
                }
            } else {
                self.next = Some((next, since));
                ctx.request_repaint_after(Duration::from_secs_f64(delay - (now - since)));
            }
        }
        self.advance(ctx, now);
    }

    /// Lets the light fade while the pointer does something else.
    pub fn rest(&mut self, ctx: &Context) {
        (self.lit, self.next) = (false, None);
        self.advance(ctx, ctx.input(|i| i.time));
    }

    /// The circuit is another one now. What is still in it fades from where it is.
    pub fn changed(&mut self) {
        (self.lit, self.next) = (false, None);
        for wave in &mut self.waves {
            wave.stale = true;
        }
    }

    fn light(&mut self, canvas: &Canvas, target: Target, pt: Pos2) {
        // The light of a target that the pointer comes back to is still there.
        let known = self.waves.iter().position(|wave| !wave.stale && wave.target == target);
        let mut wave = known.map(|i| self.waves.remove(i)).unwrap_or_else(|| Self::build(canvas, target, pt));
        if self.shade.0 == 0. {
            // Nothing is dark yet, so these can stay as they are.
            wave.parts.values_mut().chain(wave.pins.values_mut().map(|pin| &mut pin.cover)).for_each(|cover| {
                *cover = Level::FULL;
            });
        }
        self.waves.push(wave);
    }

    fn advance(&mut self, ctx: &Context, now: f64) {
        // A late frame slows the light down. It does not make it jump.
        let dt = self.last.map_or(0., |last| (now - last).clamp(0., 0.04) as f32);
        self.last = self.step(dt).then_some(now);
        if self.last.is_some() {
            crate::theme::request_animation_frame(ctx);
        }
    }

    /// Moves everything on by some seconds. Returns whether there is more to come.
    fn step(&mut self, dt: f32) -> bool {
        let (current, old) = match self.waves.split_last_mut() {
            Some((last, old)) if self.lit => (Some(last), old),
            _ => (None, self.waves.as_mut_slice()),
        };
        let alone = current.as_ref().is_some_and(|wave| wave.target.alone());
        // On the way from one thing to another the rest turns dark again at once, not only
        // when the next thing lights up. Otherwise it would flash at every gap.
        let coming = self.shade.0 > 0. && matches!(&self.next, Some((Some(target), _)) if target.alone());
        let mut more = self.shade.step(alone || coming, dt, SHADE);
        more |= self.veil.step(current.is_some() && !alone, dt, GLOW);
        if let Some(wave) = &current {
            more |= !wave.settled();
        }
        // With nothing pointed at, the covers stay as they are: the shade alone brings the light back.
        // What the current light has yet to reach stays lit by the old one, so it does not blink.
        let ahead = current.as_deref().filter(|wave| !wave.settled());
        for wave in old {
            wave.age += dt;
            more |= wave.glow.step(false, dt, GLOW);
            for (name, pin) in &mut wave.pins {
                let kept = ahead.is_some_and(|wave| wave.pins.contains_key(name));
                more |= pin.glow.step(kept, dt, GLOW) && !kept;
                more |= alone && pin.cover.step(kept, dt, GLOW) && !kept;
            }
            for (name, cover) in &mut wave.parts {
                let kept = ahead.is_some_and(|wave| wave.parts.contains_key(name));
                more |= alone && cover.step(kept, dt, GLOW) && !kept;
            }
            for (name, level) in &mut wave.called {
                let kept = ahead.is_some_and(|wave| wave.called.contains_key(name));
                more |= level.step(kept, dt, GLOW) && !kept;
            }
            for (pair, wire) in &mut wave.wires {
                let kept = ahead.is_some_and(|wave| wave.wires.contains_key(pair));
                more |= wire.glow.step(kept, dt, GLOW) && !kept;
            }
        }
        if let Some(wave) = current {
            wave.age += dt;
            wave.glow.step(true, dt, GLOW);
            wave.wires.values_mut().for_each(|wire| _ = wire.glow.step(true, dt, GLOW));
            wave.parts
                .values_mut()
                .chain(wave.called.values_mut())
                .for_each(|level| _ = level.step(true, dt, GLOW));
            for pin in wave.pins.values_mut() {
                pin.glow.step(true, dt, GLOW);
                if alone {
                    pin.cover.step(true, dt, GLOW);
                }
            }
        }
        let (count, lit, dark) = (self.waves.len(), self.lit, self.shade.0 > 0.);
        let mut index = 0;
        self.waves.retain(|wave| {
            index += 1;
            lit && index == count
                || wave.glow.0 > 0.
                || wave.pins.values().any(|pin| pin.glow.0 > 0. || dark && pin.cover.0 > 0.)
                || wave.wires.values().any(|wire| wire.glow.0 > 0.)
                || wave.called.values().any(|level| level.0 > 0.)
                || dark && wave.parts.values().any(|cover| cover.0 > 0.)
        });
        more
    }

    fn build(c: &Canvas, target: Target, pt: Pos2) -> Wave {
        let d = &c.diagram;
        let r = &c.routes;
        let alone = target.alone();
        let reach = reach(c, &target);
        let lit = |pin: &String| !alone || reach.contains(pin);
        let seeds: Vec<&String> = match &target {
            Target::Called(pins) => pins.iter().collect(),
            Target::Chosen(pin) | Target::Pin(pin) => vec![pin],
            Target::Parts(ids) => ids
                .iter()
                .filter_map(|id| d.parts.get(id))
                .flat_map(|part| part.pins.iter().map(|(pin, _)| pin))
                .collect(),
            Target::Wire(_) => vec![],
        };
        let source = if let Target::Wire(i) = target {
            r.paths[i]
                .windows(2)
                .map(|s| Rect::from_two_pos(s[0], s[1]).clamp(pt))
                .min_by(|a, b| a.distance_sq(pt).total_cmp(&b.distance_sq(pt)))
                .map(|at| (i, at))
        } else {
            None
        };
        // The engine joins wired ground parts even without a drawn line.
        let ground = |pin: &str| {
            pin == "uno.GND" || pin.split_once('.').is_some_and(|(id, _)| part_kind(c, id) == "Ground")
        };
        let ids: BTreeMap<_, _> = d.pins.keys().enumerate().map(|(i, p)| (p, i)).collect();
        let branch = ids.len();
        let origin = branch + r.branches.len();
        let mut graph = vec![vec![]; origin + 1];
        let mut spans = Vec::with_capacity(d.wires.len());
        let nets = d.joined();
        let mut ends: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (&pin, net) in &nets {
            ends.entry(net).or_default().extend(d.pins.get_key_value(pin).map(|(pin, (at, _))| (pin, *at)));
        }
        let mut like = vec![None; r.branches.len()];
        for (pair, path) in d.wires.iter().zip(&r.paths) {
            if !pair.iter().all(lit) {
                spans.push(vec![]);
                continue;
            }
            let mut a = ids[&pair[0]];
            let mut wire = vec![];
            let net = nets.get(pair[0].as_str());
            let ends = net.and_then(|net| ends.get(net)).map_or(&[][..], |ends| ends);
            for (k, s) in path.windows(2).enumerate() {
                let rect = Rect::from_two_pos(s[0], s[1]);
                let mut stops = vec![];
                for (j, (pin, at)) in r.branches.iter().enumerate() {
                    if nets.get(pin.as_str()) == net && rect.contains(*at) {
                        stops.push((*at, branch + j));
                        like[j] = Some(&pair[0]);
                    }
                }
                // It can also pass a pin that it does not end on.
                for (pin, at) in ends.iter().filter(|(pin, at)| !pair.contains(pin) && rect.contains(*at)) {
                    stops.push((*at, ids[*pin]));
                }
                if let Some((j, at)) = source
                    && nets.get(d.wires[j][0].as_str()) == net
                    && rect.contains(at)
                {
                    stops.push((at, origin));
                }
                stops.sort_by(|(a, _), (b, _)| a.distance_sq(s[0]).total_cmp(&b.distance_sq(s[0])));
                let end = if k + 2 == path.len() {
                    ids[&pair[1]]
                } else {
                    graph.push(vec![]);
                    graph.len() - 1
                };
                let mut from = s[0];
                for (to, b) in stops.into_iter().chain([(s[1], end)]) {
                    let len = from.distance(to);
                    graph[a].push((b, len));
                    graph[b].push((a, len));
                    if len > 0. {
                        wire.push((from, to, a, b));
                    }
                    a = b;
                    from = to;
                }
            }
            spans.push(wire);
        }
        for rail in supply::RAILS {
            let joined = |pin: &str| match d.marks.get(pin) {
                Some(mark) => mark.rail == rail,
                None if d.supplied.get(pin) == Some(&rail) && pin.strip_prefix("uno.") == Some(rail) => true,
                None => rail == "GND" && ground(pin) && c.colors.is_ground(pin),
            };
            let joined: Vec<_> = ids.iter().filter(|(pin, _)| lit(pin) && joined(pin)).map(|(_, &i)| i).collect();
            for w in joined.windows(2) {
                graph[w[0]].push((w[1], 0.));
                graph[w[1]].push((w[0], 0.));
            }
        }
        // The way through a resistor or fuse.
        for pin in &reach {
            if let Some(end) = c.passed(pin).filter(|end| reach.contains(end))
                && let (Some(&a), Some(&b)) = (ids.get(pin), ids.get(&end))
            {
                graph[a].push((b, d.pins[pin].0.distance(d.pins[&end].0)));
            }
        }
        let mut distances = vec![f32::INFINITY; graph.len()];
        let mut queue = BinaryHeap::new();
        for i in seeds.iter().filter_map(|p| ids.get(*p).copied()).chain(source.map(|_| origin)) {
            queue.push(Reverse((0u32, i)));
        }
        // Nonnegative float bits sort in distance order.
        while let Some(Reverse((bits, i))) = queue.pop() {
            let dist = f32::from_bits(bits);
            if dist >= distances[i] {
                continue;
            }
            distances[i] = dist;
            for &(j, len) in &graph[i] {
                if dist + len < distances[j] {
                    queue.push(Reverse(((dist + len).to_bits(), j)));
                }
            }
        }
        let pins: BTreeMap<_, _> = ids
            .into_iter()
            .filter(|(_, i)| distances[*i].is_finite() && (alone || !graph[*i].is_empty()))
            .map(|(p, i)| (p.clone(), Pin { distance: distances[i], glow: Level(0.), cover: Level(0.) }))
            .collect();
        // Symbols and parts without pins light up without a wire between them.
        let mut extent = pins.values().fold(1., |a: f32, pin| a.max(pin.distance));
        let mut wires = BTreeMap::new();
        for ((pair, path), wire) in d.wires.iter().zip(&r.paths).zip(spans) {
            let mut spans = vec![];
            for (a, b, i, j) in wire {
                let (start, end) = (distances[i], distances[j]);
                if start.is_finite() {
                    extent = extent.max((start + end + a.distance(b)) * 0.5);
                    spans.push(Span { a, b, start, end });
                }
            }
            if !spans.is_empty() {
                wires.insert(pair.clone(), Wire { path: path.clone(), spans, glow: Level(0.) });
            }
        }
        let mut parts = BTreeMap::new();
        if alone {
            let wired = pins.keys().filter_map(|pin| pin.split_once('.')).map(|(id, _)| id.to_owned());
            parts.extend(wired.map(|id| (id, Level(0.))));
            if let Target::Parts(ids) = &target {
                parts.extend(ids.iter().map(|id| (id.clone(), Level(0.))));
            }
        }
        let mut branches = BTreeMap::<_, Vec<_>>::new();
        for (((pin, at), distance), like) in r.branches.iter().zip(&distances[branch..origin]).zip(like) {
            branches.entry(pin.clone()).or_default().push((*at, *distance, like.unwrap_or(pin).clone()));
        }
        let mut called = BTreeMap::new();
        if let Target::Called(pins) = &target {
            let ids =
                pins.iter().filter_map(|pin| pin.split_once('.')).map(|(id, _)| id).filter(|id| *id != "uno");
            called.extend(ids.map(|id| (id.to_owned(), Level(0.))));
        }
        Wave { target, stale: false, age: 0., extent, glow: Level(0.), pins, parts, called, wires, branches }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Canvas {
        let mut c = Canvas::default();
        for (id, x, y) in [("a", 0., 0.), ("b", 100., 0.), ("c", 40., 60.), ("d", 70., -50.), ("e", 70., 50.)] {
            c.diagram.pins.insert(id.into(), (pos2(x, y), Vec2::ZERO));
        }
        c.diagram.wires =
            vec![["a", "b"], ["a", "c"], ["d", "e"]].into_iter().map(|p| p.map(String::from)).collect();
        c.routes.paths = vec![
            vec![pos2(0., 0.), pos2(100., 0.)],
            vec![pos2(0., 0.), pos2(40., 0.), pos2(40., 60.)],
            vec![pos2(70., -50.), pos2(70., 50.)],
        ];
        c.routes.branches.push(("a".into(), pos2(40., 0.)));
        c.info = json!({"nets":[["a", "b", "c"], ["d", "e"]]});
        c
    }

    #[test]
    fn follows_branches_without_shortcuts_through_crossings() {
        let c = fixture();
        let at = |pt| Trace::build(&c, hit(&c, pt, 1.).unwrap(), pt);
        let t = Trace::build(&c, Target::Pin("b".into()), Pos2::ZERO);
        assert_eq!(t.branches["a"], [(pos2(40., 0.), 60., "a".to_owned())]);
        assert_eq!(t.pins["c"].distance, 120.);
        assert!(!t.wires.contains_key(&c.diagram.wires[2]) && t.wires.len() == 2);
        let t = at(pos2(20., 1.));
        assert_eq!(t.pins["a"].distance, 20.);
        assert_eq!(t.pins["c"].distance, 80.);
        assert_eq!(t.pins["b"].distance, 80.);
        let t = at(pos2(70., 0.));
        assert_eq!(t.pins.len(), 2);
        assert_eq!(t.pins["d"].distance, 50.);
        assert_eq!(t.pins["e"].distance, 50.);
    }

    fn rgb() -> Canvas {
        circuit(&crate::project::Project::new("RGB").graph.unwrap())
    }

    fn circuit(graph: &Value) -> Canvas {
        let mut c = Canvas::load(graph).unwrap();
        while c.routes.advance(&c.diagram) {}
        c.highlight = true;
        c
    }

    const FRAME: f64 = 1. / 144.;

    /// One frame at this time.
    fn frame(trace: &mut Trace, c: &Canvas, time: f64, pt: Option<Pos2>) {
        let input = RawInput { time: Some(time), ..Default::default() };
        let _ = Context::default().run(input, |ctx| trace.update(ctx, c, pt, 1.));
    }

    /// Goes on for some seconds with the pointer at one place.
    fn stay(trace: &mut Trace, c: &Canvas, time: &mut f64, seconds: f64, pt: Option<Pos2>) {
        for _ in 0..(seconds / FRAME).round() as usize {
            *time += FRAME;
            frame(trace, c, *time, pt);
        }
    }

    fn settled(c: &Canvas, pt: Option<Pos2>) -> Trace {
        let mut trace = Trace::default();
        stay(&mut trace, c, &mut 0., 1., pt);
        assert!(trace.last.is_none(), "it comes to rest");
        trace
    }

    /// What stays lit at this place: the parts, and the pins.
    fn lit(c: &Canvas, pt: Pos2) -> (Vec<String>, Vec<String>) {
        let trace = settled(c, Some(pt));
        assert_eq!((trace.shade(), trace.waves.len()), (1., 1));
        let wave = trace.current().unwrap();
        assert!(wave.pins.keys().all(|pin| trace.glow(pin) == 1. && trace.shade_of_pin(pin) == 0.));
        assert!(wave.parts.keys().all(|part| trace.shade_of(part) == 0.));
        (wave.parts.keys().cloned().collect(), wave.pins.keys().cloned().collect())
    }

    /// Two LEDs with resistors, a button with a pull-up and a part without wires.
    fn leds() -> Canvas {
        circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","a":"LED","s":"Resistor","b":"LED",
            "up":"Resistor","key":"Pushbutton","lone":"LED","G":"Ground"},
            "layout":{"uno":[0,0],"r":[300,-200],"a":[460,-200],"s":[300,-60],"b":[460,-60],
                "up":[300,80],"key":[460,80],"lone":[300,220],"G":[460,220]},
            "wires":[["uno.D2","r.1"],["r.2","a.A"],["a.K","uno.GND"],["uno.D3","s.1"],["s.2","b.A"],
                ["b.K","uno.GND"],["up.1","uno.5V"],["up.2","uno.D4"],["key.A","uno.D4"],["key.B","uno.GND"],
                ["G.GND","uno.GND"]]}))
    }

    #[test]
    fn a_part_a_pin_and_a_wire_show_only_what_they_are_connected_to() {
        let c = leds();
        let own = |parts: &[&str], pins: &[&str]| {
            (parts.iter().map(|s| s.to_string()).collect(), pins.iter().map(|s| s.to_string()).collect())
        };
        let mid = |id: &str| c.diagram.parts[id].mid;
        let pin = |id: &str| c.diagram.pins[id].0;
        let first = own(&["a", "r", "uno"], &["a.A", "r.1", "r.2", "uno.D2"]);
        assert_eq!(lit(&c, mid("r")), first);
        for id in ["uno.D2", "r.1", "r.2", "a.A"] {
            assert_eq!(lit(&c, pin(id)), first, "{id}");
        }
        let wire = c.diagram.wires.iter().position(|pair| pair.contains(&"a.A".into())).unwrap();
        let on = c.routes.paths[wire].windows(2).map(|s| s[0].lerp(s[1], 0.5));
        let on = on.into_iter().find(|pt| wire_at(&c, *pt, 1.).is_some()).unwrap();
        assert_eq!(lit(&c, on), first);
        // A part has its own symbol, not everything on that supply.
        assert_eq!(lit(&c, mid("a")), own(&["a", "r", "uno"], &["a.A", "a.K", "r.1", "r.2", "uno.D2"]));
        // The resistor of a signal leads to its supply.
        let pulled = own(&["key", "uno", "up"], &["key.A", "uno.D4", "up.1", "up.2"]);
        assert_eq!(lit(&c, pin("uno.D4")), pulled);
        // The symbol, a pin on it and the ground part of the user show the whole supply.
        let ground = own(&["G", "a", "b", "key", "uno"], &["G.GND", "a.K", "b.K", "key.B", "uno.GND"]);
        let symbol = c.diagram.marks["a.K"].area.center_bottom();
        for at in [symbol, pin("b.K"), pin("uno.GND"), mid("G")] {
            assert_eq!(lit(&c, at), ground);
        }
        assert_eq!(lit(&c, mid("lone")), own(&["lone"], &["lone.A", "lone.K"]));
        let (parts, pins) = lit(&c, c.diagram.parts["uno"].bounds.center());
        assert_eq!(
            parts,
            ["a", "key", "r", "s", "b", "uno", "up"]
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
        );
        assert!(!pins.contains(&"a.K".into()) && pins.contains(&"uno.GND".into()));
    }

    #[test]
    fn a_supply_without_room_for_a_symbol_shows_its_wire() {
        let mut c = leds();
        let wire = c.diagram.wires.iter().position(|pair| pair.contains(&"a.K".into())).unwrap();
        c.diagram.marks.remove("a.K");
        c.routes.paths[wire] = vec![c.diagram.pins["a.K"].0, c.diagram.pins["uno.GND"].0];
        let (_, pins) = lit(&c, c.diagram.parts["a"].mid);
        assert!(pins.contains(&"uno.GND".into()) && !pins.contains(&"b.K".into()), "{pins:?}");

        // The same holds behind a resistor when its supply pin has no symbol.
        let supply = c.diagram.wires.iter().position(|pair| pair.contains(&"up.1".into())).unwrap();
        c.diagram.marks.remove("up.1");
        c.routes.paths[supply] = vec![c.diagram.pins["up.1"].0, c.diagram.pins["uno.5V"].0];
        let (_, pins) = lit(&c, c.diagram.pins["uno.D4"].0);
        assert!(pins.contains(&"up.1".into()) && pins.contains(&"uno.5V".into()), "{pins:?}");

        // A multi-hop fallback follows drawn wires until a symbol or named rail.
        let mut chain = circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","a":"LED","b":"LED","c":"LED"},
            "layout":{"uno":[0,0],"a":[300,-120],"b":[300,0],"c":[300,120]},
            "wires":[["a.K","b.K"],["b.K","c.K"],["c.K","uno.GND"]]}));
        chain.diagram.marks.remove("a.K");
        chain.diagram.marks.remove("b.K");
        for (i, pair) in chain.diagram.wires.iter().enumerate() {
            if pair.contains(&"a.K".into()) || pair.contains(&"b.K".into()) {
                chain.routes.paths[i] = vec![chain.diagram.pins[&pair[0]].0, chain.diagram.pins[&pair[1]].0];
            }
        }
        let (_, pins) = lit(&chain, chain.diagram.parts["a"].mid);
        assert!(pins.contains(&"b.K".into()) && pins.contains(&"c.K".into()), "{pins:?}");
    }

    #[test]
    fn nothing_lights_up_while_the_mode_is_off() {
        let mut c = leds();
        c.highlight = false;
        let wire = c.routes.paths.iter().find(|path| path.len() > 1).unwrap();
        let places = [
            c.diagram.parts["r"].mid,
            c.diagram.pins["uno.D2"].0,
            c.diagram.marks["a.K"].area.center_bottom(),
            wire[0].lerp(wire[1], 0.5),
        ];
        for pt in places {
            let trace = settled(&c, Some(pt));
            assert!(trace.waves.is_empty() && trace.shade() == 0. && trace.veil() == 0.);
        }
        c.select(Selection::from(["r".into()]));
        for menu in [CanvasMenu::Edit(Pos2::ZERO), CanvasMenu::Pin("uno.D2".into())] {
            c.menu = Some(menu);
            assert!(settled(&c, None).waves.is_empty());
        }
        // What the code points at still lights up, and nothing goes dark for it.
        c.menu = None;
        c.called = vec!["D2".into()];
        let trace = settled(&c, None);
        assert_eq!((trace.glow("uno.D2"), trace.veil(), trace.shade()), (1., 1., 0.));
        assert_eq!((trace.called("a"), trace.called("b")), (1., 0.));
        assert!(trace.calls("a") && !trace.calls("b"));
    }

    #[test]
    fn only_what_is_connected_keeps_its_light() {
        let mut c = leds();
        // The brightest line of each part, wire and board pin.
        let light = |c: &Canvas| {
            let view = paint::View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
            let output = Context::default().run(RawInput::default(), |ctx| {
                c.render(&ctx.debug_painter(), view, None, None, None);
            });
            let lines: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::LineSegment { points, stroke } => {
                        Some((Rect::from_two_pos(points[0], points[1]), stroke.color))
                    }
                    Shape::Path(path) => match path.stroke.color {
                        epaint::ColorMode::Solid(color) => Some((Rect::from_points(&path.points), color)),
                        epaint::ColorMode::UV(_) => None,
                    },
                    _ => None,
                })
                .collect();
            // Lit wires also cross the area of others.
            move |area: Rect, whole: bool| {
                let inside = lines
                    .iter()
                    .filter(|(line, _)| if whole { *line == area } else { area.expand(1.).contains_rect(*line) });
                inside.map(|(_, color)| color.r().max(color.g()).max(color.b())).max().unwrap()
            }
        };
        let part = |c: &Canvas, id: &str| c.diagram.parts[id].bounds;
        let wire = |c: &Canvas, pin: &str| {
            let i = c.diagram.wires.iter().position(|pair| pair.contains(&pin.into())).unwrap();
            Rect::from_points(&c.routes.paths[i])
        };
        let stub = |c: &Canvas, pin: &str| {
            let (at, out) = c.diagram.pins[pin];
            Rect::from_two_pos(at, at - out * 18.)
        };
        let symbol = |c: &Canvas, pin: &str| c.diagram.marks[pin].area;
        let before = light(&c);
        c.trace = settled(&c, Some(c.diagram.parts["r"].mid));
        let after = light(&c);
        for area in [part(&c, "r"), part(&c, "a"), wire(&c, "uno.D2"), stub(&c, "uno.D2")] {
            assert!(before(area, false) > 120 && after(area, false) >= before(area, false), "{area}");
        }
        for area in [part(&c, "s"), stub(&c, "uno.D3"), symbol(&c, "b.K")] {
            assert!(before(area, false) > 120 && after(area, false) < 60, "{area}");
        }
        // Without a wire it is never as bright.
        let lone = part(&c, "lone");
        assert!((80..120).contains(&before(lone, false)) && after(lone, false) < 60);
        let other = wire(&c, "uno.D3");
        assert!(before(other, true) > 120 && after(other, true) < 60);
    }

    #[test]
    fn a_menu_lights_up_every_selected_part() {
        let mut c = rgb();
        c.select(Selection::from(["pull".into(), "a".into()]));
        c.menu = Some(CanvasMenu::Edit(Pos2::ZERO));
        let trace = settled(&c, None);
        let pins = &trace.current().unwrap().pins;
        for pin in ["pull.1", "pull.2", "a.A", "a.B"] {
            assert_eq!(pins[pin].distance, 0., "{pin}");
        }
        assert!(pins.contains_key("uno.D2") && !pins.contains_key("uno.D3"));
    }

    /// Every light in the drawing.
    fn lights(t: &Trace, c: &Canvas) -> Vec<(String, f32)> {
        let mut all = vec![("shade".into(), t.shade()), ("veil".into(), t.veil())];
        for id in c.diagram.parts.keys() {
            all.push((format!("dark {id}"), t.shade_of(id)));
            all.push((format!("called {id}"), t.called(id)));
        }
        for pin in c.diagram.pins.keys() {
            all.push((format!("dark {pin}"), t.shade_of_pin(pin)));
            all.push((format!("glow {pin}"), t.glow(pin)));
        }
        for (i, (pin, at)) in c.routes.branches.iter().enumerate() {
            all.push((format!("branch {i}"), t.glow_of_branch(pin, *at)));
        }
        for (pair, path) in c.diagram.wires.iter().zip(&c.routes.paths) {
            let lights = t.lights(pair, path);
            let glow = lights.last().map_or(0., |light| light.glow);
            all.push((format!("wire {pair:?}"), glow));
            // At a few places, so the way of the light counts too.
            for (k, s) in path.windows(2).enumerate() {
                let light = lights.iter().filter(|light| light.reaches(s[0].lerp(s[1], 0.5)));
                all.push((format!("place {pair:?} {k}"), light.map(|light| light.glow).fold(0., f32::max)));
            }
        }
        all
    }

    impl Light {
        fn reaches(&self, at: Pos2) -> bool {
            self.lines.iter().any(|[a, b]| Rect::from_two_pos(*a, *b).distance_to_pos(at) < 0.1)
        }

        fn length(&self) -> f32 {
            self.lines.iter().map(|[a, b]| a.distance(*b)).sum()
        }
    }

    fn rest(t: &mut Trace, time: f64) {
        let input = RawInput { time: Some(time), ..Default::default() };
        let _ = Context::default().run(input, |ctx| t.rest(ctx));
    }

    #[test]
    fn no_light_ever_jumps_however_the_pointer_moves() {
        let mut c = leds();
        let mut places: Vec<_> = c.diagram.parts.values().map(|part| Some(part.mid)).collect();
        places.extend(c.diagram.pins.values().map(|(at, _)| Some(*at)));
        places.extend(c.diagram.marks.values().map(|mark| Some(mark.area.center())));
        places.extend(
            c.routes.paths.iter().filter(|path| path.len() > 1).map(|path| Some(path[0].lerp(path[1], 0.5))),
        );
        places.extend([None; 12]);
        let mut seed = 7_u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        let (mut t, mut time) = (Trace::default(), 0.);
        let mut before = lights(&t, &c);
        for step in 0..600 {
            let pt = places[random(places.len())];
            match random(20) {
                0 | 5 => c.called = vec!["D3".into()],
                4 => c.called = vec!["D4".into(), "D3".into()],
                1 => c.called.clear(),
                2 => c.highlight = false,
                3 => t.changed(),
                _ => c.highlight = true,
            }
            let busy = random(10) == 0;
            for _ in 0..1 + random(60) {
                // Some frames are late.
                let dt = FRAME * if random(12) == 0 { 3. } else { 1. };
                time += dt;
                if busy {
                    rest(&mut t, time)
                } else {
                    frame(&mut t, &c, time, pt)
                }
                let after = lights(&t, &c);
                for ((name, was), (_, now)) in before.iter().zip(&after) {
                    // The front of the light is an edge that runs along a wire. It may only switch light on.
                    if name.starts_with("place") && now > was {
                        continue;
                    }
                    // The steepest part of the way up or down.
                    // A pin comes up with its wave and as the light arrives.
                    let pin = name.starts_with("glow") || name.starts_with("branch");
                    let seconds = if pin { ARRIVE / 1.3 } else { GLOW[0] };
                    let limit = 1.5 * dt as f32 / seconds + 0.02;
                    assert!((now - was).abs() <= limit, "step {step}, {name} from {was} to {now}");
                }
                before = after;
            }
        }
        t.waves.iter().for_each(|wave| assert!(wave.age > 0. || t.lit));
        c.highlight = true;
        c.called.clear();
        stay(&mut t, &c, &mut time, 1., None);
        assert!(t.waves.is_empty() && t.shade() == 0. && t.last.is_none(), "nothing is left and nothing repaints");
    }

    #[test]
    fn a_light_that_is_cut_short_goes_on_while_it_fades() {
        let c = leds();
        let (mut t, mut time) = (Trace::default(), 0.);
        stay(&mut t, &c, &mut time, ENTER + 0.1, Some(c.diagram.parts["r"].mid));
        let wave = |t: &Trace| (t.waves[0].radius(), t.waves[0].glow.eased());
        let (mut radius, glow) = wave(&t);
        assert!(radius > 0. && radius < t.waves[0].extent && glow < 1.);
        // Its way goes on at once, also before the next one lights up.
        while !t.waves.is_empty() && t.waves[0].age + 0.01 < REVEAL {
            stay(&mut t, &c, &mut time, FRAME, Some(c.diagram.parts["s"].mid));
            assert!(wave(&t).0 > radius);
            radius = wave(&t).0;
        }
        stay(&mut t, &c, &mut time, 1., Some(c.diagram.parts["s"].mid));
        assert_eq!((t.waves.len(), t.shade_of("r"), t.shade_of("s")), (1, 1., 0.));
    }

    #[test]
    fn what_two_targets_share_stays_lit_between_them() {
        let c = leds();
        let (mut t, mut time) = (Trace::default(), 0.);
        stay(&mut t, &c, &mut time, 1., Some(c.diagram.parts["r"].mid));
        for pt in [c.diagram.pins["uno.D2"].0, c.diagram.parts["a"].mid, c.diagram.parts["r"].mid] {
            for _ in 0..100 {
                stay(&mut t, &c, &mut time, FRAME, Some(pt));
                assert_eq!(
                    (t.shade(), t.shade_of("a"), t.shade_of("r"), t.shade_of_pin("uno.D2")),
                    (1., 0., 0., 0.)
                );
                assert_eq!((t.glow("a.A"), t.glow("uno.D2")), (1., 1.));
                let i = c.diagram.wires.iter().position(|pair| pair.contains(&"a.A".into())).unwrap();
                let lights = t.lights(&c.diagram.wires[i], &c.routes.paths[i]);
                let full = c.routes.paths[i].windows(2).map(|s| s[0].distance(s[1])).sum::<f32>();
                assert!(lights.iter().any(|light| light.glow == 1. && (light.length() - full).abs() < 0.1));
            }
        }
    }

    #[test]
    fn the_rest_goes_dark_without_a_flicker_between_parts() {
        let c = leds();
        let on = |id: &str| Some(c.diagram.parts[id].mid);
        let (mut t, mut time) = (Trace::default(), 0.);
        stay(&mut t, &c, &mut time, ENTER - 0.02, on("a"));
        assert!(t.waves.is_empty() && t.shade() == 0., "a pointer that only passes changes nothing");
        for _ in 0..144 {
            stay(&mut t, &c, &mut time, FRAME, on("a"));
            assert_eq!(t.shade_of("a"), 0., "what is lit never gets darker on the way");
        }
        assert_eq!((t.shade(), t.shade_of("b")), (1., 1.));

        // Over a gap and back.
        stay(&mut t, &c, &mut time, LEAVE - 0.03, None);
        stay(&mut t, &c, &mut time, 0.1, on("a"));
        assert_eq!((t.shade(), t.glow("a.A"), t.waves.len(), t.last), (1., 1., 1, None));

        // Over a gap to another part. The rest dips a little and turns around on arrival.
        stay(&mut t, &c, &mut time, 0.1, None);
        let mut shade = t.shade();
        assert!((0.6..1.).contains(&shade), "{shade}");
        for _ in 0..144 {
            stay(&mut t, &c, &mut time, FRAME, on("b"));
            assert!(t.shade() > shade || t.shade() == 1., "it does not wait for the next light");
            shade = t.shade();
        }
        assert_eq!((t.shade_of("a"), t.shade_of("b")), (1., 0.));

        // Back to a light that still fades: it turns around where it is.
        stay(&mut t, &c, &mut time, SWITCH + 0.05, on("a"));
        stay(&mut t, &c, &mut time, SWITCH + 0.02, on("b"));
        assert_eq!(t.waves.len(), 2);
        stay(&mut t, &c, &mut time, 1., on("b"));

        // Away from everything it ends, soon enough to feel like an answer to the pointer.
        stay(&mut t, &c, &mut time, 0.13, None);
        assert!((0.3..0.6).contains(&t.shade()) && t.shade_of("b") == 0.);
        stay(&mut t, &c, &mut time, 0.12, None);
        assert!(t.waves.is_empty() && t.shade() == 0. && t.last.is_none());
    }

    #[test]
    fn leaving_a_part_for_a_called_pin_never_darkens_every_part() {
        let mut c = leds();
        c.called = vec!["D3".into()];
        let (mut t, mut time) = (Trace::default(), 0.);
        stay(&mut t, &c, &mut time, 1., Some(c.diagram.parts["a"].mid));
        assert_eq!((t.shade(), t.shade_of("a")), (1., 0.));
        for _ in 0..144 {
            stay(&mut t, &c, &mut time, FRAME, None);
            assert_eq!(t.shade_of("a"), 0.);
        }
        assert_eq!((t.veil(), t.shade()), (1., 0.));
        assert!(t.calls("b") && !t.calls("a"));
    }

    #[test]
    fn a_wire_that_moves_keeps_the_same_share_of_its_light() {
        let mut c = leds();
        let (mut t, mut time) = (Trace::default(), 0.);
        stay(&mut t, &c, &mut time, ENTER + 0.1, Some(c.diagram.parts["r"].mid));
        let i = c.diagram.wires.iter().position(|pair| pair.contains(&"uno.D2".into())).unwrap();
        let share = |t: &Trace, c: &Canvas| {
            let path = &c.routes.paths[i];
            let light = t.lights(&c.diagram.wires[i], path).pop().unwrap();
            light.length() / path.windows(2).map(|s| s[0].distance(s[1])).sum::<f32>()
        };
        let before = share(&t, &c);
        assert!((0.05..0.95).contains(&before), "{before}");
        for pt in &mut c.routes.paths[i] {
            pt.x += 13.;
        }
        let end = *c.routes.paths[i].last().unwrap();
        c.routes.paths[i].push(end + vec2(0., 60.));
        assert!((share(&t, &c) - before).abs() < 0.01);
    }

    #[test]
    fn a_part_stays_marked_when_the_code_points_at_its_other_pin() {
        let mut c = circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","key":"Pushbutton"},
            "layout":{"uno":[0,0],"key":[300,0]},"wires":[["key.A","uno.D2"],["key.B","uno.D3"]]}));
        c.called = vec!["D2".into()];
        let (mut t, mut time) = (Trace::default(), 0.);
        stay(&mut t, &c, &mut time, 1., None);
        c.called = vec!["D3".into()];
        for _ in 0..144 {
            stay(&mut t, &c, &mut time, FRAME, None);
            assert_eq!(t.called("key"), 1.);
        }
        assert_eq!((t.glow("uno.D2"), t.glow("uno.D3")), (0., 1.));
    }

    #[test]
    fn light_goes_from_wire_to_wire_on_a_shared_line() {
        // All three wires go along the middle, and the first and last have no pin in common.
        let mut c = Canvas::default();
        for (id, x, y) in [("a", 20., -20.), ("b", 80., -20.), ("c", 20., 20.), ("d", 80., 20.)] {
            c.diagram.pins.insert(id.into(), (pos2(x, y), Vec2::ZERO));
        }
        let wires = [["a", "b"], ["b", "c"], ["c", "d"]];
        c.diagram.wires = wires.map(|pair| pair.map(String::from)).to_vec();
        let way = |pair: &[String; 2]| {
            let [a, b] = [&pair[0], &pair[1]].map(|pin| c.diagram.pins[pin].0);
            vec![a, pos2(a.x, 0.), pos2(b.x, 0.), b]
        };
        c.routes.paths = c.diagram.wires.iter().map(way).collect();
        c.routes.branches = [20., 80.].map(|x| ("a".to_owned(), pos2(x, 0.))).to_vec();
        c.info = json!({"nets": [["a", "b", "c", "d"]]});
        let wave = Trace::build(&c, Target::Wire(2), pos2(50., 1.));
        assert!(wave.pins.values().all(|pin| pin.distance == 50.) && wave.pins.len() == 4);
        assert!(wave.branches["a"].iter().all(|(_, distance, _)| *distance == 30.));
        // The light also gets on where a wire passes a junction, here in the middle of the first one.
        c.diagram.pins.insert("j".into(), (pos2(50., 0.), Vec2::ZERO));
        c.diagram.wires.push(["j".into(), "c".into()]);
        c.info = json!({"nets": [["a", "b", "c", "d", "j"]]});
        c.routes.paths.push(vec![pos2(50., 0.), pos2(20., 0.), pos2(20., 20.)]);
        let wave = Trace::build(&c, Target::Pin("j".into()), Pos2::ZERO);
        assert!(["a", "b", "c", "d"].iter().all(|pin| wave.pins[*pin].distance == 50.));
    }

    #[test]
    fn a_dot_that_the_light_does_not_reach_stays_dark() {
        let mut c = fixture();
        c.routes.branches.push(("a".into(), pos2(300., 300.)));
        c.highlight = true;
        let t = settled(&c, Some(c.diagram.pins["b"].0));
        assert_eq!((t.glow_of_branch("a", pos2(40., 0.)), t.glow_of_branch("a", pos2(300., 300.))), (1., 0.));
    }

    #[test]
    fn a_wire_comes_up_over_others_softly() {
        let mut c = leds();
        // How much of each line covers what is below it.
        let lines = |c: &Canvas| {
            let view = paint::View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
            let output = Context::default().run(RawInput::default(), |ctx| {
                c.render(&ctx.debug_painter(), view, None, None, None);
            });
            let alpha = |s: &epaint::ClippedShape| match &s.shape {
                Shape::LineSegment { stroke, .. } => Some(stroke.color.a()),
                Shape::Path(path) => match path.stroke.color {
                    epaint::ColorMode::Solid(color) => Some(color.a()),
                    epaint::ColorMode::UV(_) => None,
                },
                _ => None,
            };
            output.shapes.iter().filter_map(alpha).collect::<Vec<_>>()
        };
        c.routes.crosses = vec![true; c.diagram.wires.len()];
        let solid = |lines: &[u8]| lines.iter().filter(|alpha| **alpha > 60).count();
        let before = solid(&lines(&c));
        let (mut t, mut time) = (Trace::default(), 0.);
        // The first frame that shows any light.
        while !t.waves.first().is_some_and(|wave| wave.glow.eased() > 0.) {
            assert!(time < 1.);
            stay(&mut t, &c, &mut time, FRAME, Some(c.diagram.parts["r"].mid));
        }
        c.trace = t;
        let first = lines(&c);
        assert_eq!(solid(&first), before);
        assert!(first.len() > before);
    }

    #[test]
    fn dragging_and_changes_let_the_light_fade() {
        let mut c = leds();
        let mut time = 0.;
        let mut t = Trace::default();
        stay(&mut t, &c, &mut time, 1., Some(c.diagram.parts["r"].mid));
        // Another circuit, with the wires in another order and one of them moved.
        t.changed();
        c.diagram.wires.reverse();
        c.routes.paths.reverse();
        let i = c.diagram.wires.iter().position(|pair| pair.contains(&"uno.D2".into())).unwrap();
        c.routes.paths[i][0] += vec2(20., 0.);
        assert_eq!(t.lights(&c.diagram.wires[i], &c.routes.paths[i]).len(), 1);
        let mut shade = t.shade();
        for _ in 0..144 {
            time += FRAME;
            rest(&mut t, time);
            assert!(shade - t.shade() < 0.06 && t.shade() <= shade);
            shade = t.shade();
        }
        assert!(t.waves.is_empty() && shade == 0.);
    }

    #[test]
    fn a_darkened_led_matrix_stays_darker_than_normal() {
        let mut c = circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","m":"LED matrix","a":"LED"},
            "layout":{"uno":[0,0],"m":[600,-80],"a":[360,240]},
            "wires":[["uno.D2","a.A"],["a.K","uno.GND"]]}));
        let fills = |c: &Canvas| {
            let view = paint::View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
            let output = Context::default().run(RawInput::default(), |ctx| {
                c.render(&ctx.debug_painter(), view, None, None, None);
            });
            let area = c.diagram.parts["m"].bounds.expand(20.);
            assert!(!area.intersects(c.diagram.parts["uno"].bounds));
            output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT && area.contains_rect(rect.rect) => {
                        Some(rect.fill)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let before = fills(&c);
        assert!(before.len() >= 2);
        c.trace = settled(&c, Some(c.diagram.parts["a"].mid));
        let after = fills(&c);
        assert_eq!(before.len(), after.len());
        let luma = |c: Color32| c.r().max(c.g()).max(c.b());
        for (was, now) in before.into_iter().zip(after) {
            assert!(now.a() == 255 && luma(now) < luma(was), "was {was:?}, now {now:?}");
        }
    }

    #[test]
    fn ground_menu_and_pinless_board_highlight_cleanly() {
        let mut c = leds();
        c.select(Selection::from(["G".into()]));
        c.menu = Some(CanvasMenu::Edit(Pos2::ZERO));
        let t = settled(&c, None);
        assert_eq!((t.glow("a.K"), t.glow("uno.GND")), (1., 1.));

        let pinless = circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","a":"LED"},
            "layout":{"uno":[0,0],"a":[300,0]},"wires":[]}));
        let (parts, _) = lit(&pinless, pinless.diagram.parts["uno"].bounds.center());
        assert_eq!(parts, vec!["uno"]);
    }
}
