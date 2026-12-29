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
mod tests;
