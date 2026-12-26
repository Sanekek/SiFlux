//! A one-shot connection reveal. Distances follow routed wires, including shared
//! trunks. Crossings and matching wire colors never imply connectivity.
use super::*;
use std::{cmp::Reverse, collections::BinaryHeap, time::Duration};

/// How long another target has to stay under the pointer. Until then the last one stays lit.
const DWELL: f32 = 0.15;
const FADE: f32 = 0.075;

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

#[derive(Default)]
pub(super) struct Trace {
    target: Option<Target>,
    /// What is lit. It differs from the target until that has been there long enough.
    shown: Option<Target>,
    since: f64,
    fade: Option<[f32; 2]>,
    pub strength: f32,
    /// How dark all the rest is, from 0 to 1.
    pub shade: f32,
    shaded: f32,
    pub radius: f32,
    extent: f32,
    pub pins: BTreeMap<String, f32>,
    /// The parts that stay bright in the highlight mode.
    pub parts: BTreeSet<String>,
    pub branches: Vec<f32>,
    pub wires: Vec<Vec<Span>>,
}

pub(super) struct Span {
    pub a: Pos2,
    pub b: Pos2,
    pub start: f32,
    pub end: f32,
}

impl Trace {
    /// Whether the code points at something that this part is wired to.
    pub fn calls(&self, part: &str) -> bool {
        let Some(Target::Called(pins)) = self.shown.as_ref().filter(|_| self.shown == self.target) else {
            return false;
        };
        part != "uno" && pins.iter().any(|pin| pin.split_once('.').is_some_and(|(id, _)| id == part))
    }

    /// How dark this part is.
    pub fn shade_of(&self, part: &str) -> f32 {
        if self.parts.contains(part) { 0. } else { self.shade }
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
        if next != self.target {
            self.fade = Some([self.strength, self.shade]);
            self.since = now;
            if next.is_some() && next == self.shown {
                // The pointer only passed over something else.
                (self.fade, self.since) = (None, f64::NEG_INFINITY);
            }
            self.target = next;
        }
        if let Some([strength, shade]) = self.fade {
            let age = (now - self.since) as f32;
            let alone = |target: &Option<Target>| target.as_ref().is_some_and(Target::alone);
            // Small gaps between parts must not let the light flicker.
            let hold = if alone(&self.shown) { DWELL } else { 0. };
            // Clear the darkness before switching to a target that does not keep it.
            let delay = match (alone(&self.shown), alone(&self.target)) {
                (_, true) => DWELL,
                (true, false) => hold + FADE,
                (false, false) => 0.,
            };
            // From one part to the next it stays dark, however late this frame is.
            let kept = alone(&self.shown) && alone(&self.target);
            let left = if kept { 1. } else { (1. - (age - hold) / FADE).clamp(0., 1.) };
            (self.strength, self.shade) = (strength * left, shade * left);
            if left == 0. {
                self.shown = None;
            }
            if age < hold {
                ctx.request_repaint_after(Duration::from_secs_f32(hold - age));
            } else if !kept && left > 0. && (strength > 0. || shade > 0.) {
                crate::theme::request_animation_frame(ctx);
            } else if self.target.is_some() && age < delay {
                ctx.request_repaint_after(Duration::from_secs_f32(delay - age));
            }
            let Some(target) = &self.target else { return };
            if age < delay {
                return;
            }
            let shaded = self.shade;
            *self = Self::build(canvas, target, pointer.unwrap_or_default(), self.since + f64::from(delay));
            self.shaded = shaded;
        }
        if let Some(target) = &self.target
            && self.extent > 0.
        {
            let t = ((now - self.since) as f32 / 0.225).clamp(0., 1.);
            self.strength = (t * 4.).min(1.);
            self.shade =
                if target.alone() { self.strength.max(self.shaded) } else { self.shaded * (1. - self.strength) };
            self.radius = self.extent * t;
            if t < 1. {
                crate::theme::request_animation_frame(ctx);
            }
        }
    }

    fn build(c: &Canvas, target: &Target, pt: Pos2, since: f64) -> Self {
        let d = &c.diagram;
        let r = &c.routes;
        let mut trace =
            Self { target: Some(target.clone()), shown: Some(target.clone()), since, ..Default::default() };
        let alone = target.alone();
        let reach = reach(c, target);
        let lit = |pin: &String| !alone || reach.contains(pin);
        let seeds: Vec<&String> = match target {
            Target::Called(pins) => pins.iter().collect(),
            Target::Chosen(pin) | Target::Pin(pin) => vec![pin],
            Target::Parts(ids) => ids
                .iter()
                .filter_map(|id| d.parts.get(id))
                .flat_map(|part| part.pins.iter().map(|(pin, _)| pin))
                .collect(),
            Target::Wire(_) => vec![],
        };
        let source = if let Target::Wire(i) = *target {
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
        for (i, (pair, path)) in d.wires.iter().zip(&r.paths).enumerate() {
            if alone && !pair.iter().all(lit) {
                spans.push(vec![]);
                continue;
            }
            let mut a = ids[&pair[0]];
            let mut wire = vec![];
            for (k, s) in path.windows(2).enumerate() {
                let rect = Rect::from_two_pos(s[0], s[1]);
                let mut stops: Vec<_> = r
                    .branches
                    .iter()
                    .enumerate()
                    .filter_map(|(j, (pin, at))| {
                        (pair.contains(pin) && rect.contains(*at)).then_some((*at, branch + j))
                    })
                    .collect();
                if let Some((j, at)) = source
                    && (i == j || pair.iter().any(|p| d.wires[j].contains(p)))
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
                    if pair.iter().all(lit) {
                        graph[a].push((b, len));
                        graph[b].push((a, len));
                    }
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
        trace.pins = ids
            .into_iter()
            .filter(|(_, i)| distances[*i].is_finite() && (alone || !graph[*i].is_empty()))
            .map(|(p, i)| (p.clone(), distances[i]))
            .collect();
        trace.branches = distances[branch..origin].to_vec();
        for wire in spans {
            let mut active = vec![];
            for (a, b, i, j) in wire {
                let (start, end) = (distances[i], distances[j]);
                if start.is_finite() {
                    trace.extent = trace.extent.max((start + end + a.distance(b)) * 0.5);
                    active.push(Span { a, b, start, end });
                }
            }
            trace.wires.push(active);
        }
        if alone {
            trace.parts =
                trace.pins.keys().filter_map(|pin| pin.split_once('.')).map(|(id, _)| id.to_owned()).collect();
            if let Target::Parts(ids) = target {
                trace.parts.extend(ids.iter().cloned());
            }
        }
        // Symbols and pinless parts light up without a wire between them.
        if !trace.pins.is_empty() || !trace.parts.is_empty() {
            trace.extent = trace.pins.values().fold(trace.extent.max(1.), |a, b| a.max(*b));
        }
        trace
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
        let at = |pt| Trace::build(&c, &hit(&c, pt, 1.).unwrap(), pt, 0.);
        let t = Trace::build(&c, &Target::Pin("b".into()), Pos2::ZERO, 0.);
        assert_eq!(t.branches, [60.]);
        assert_eq!(t.pins["c"], 120.);
        assert!(t.wires[2].is_empty());
        let t = at(pos2(20., 1.));
        assert_eq!(t.pins["a"], 20.);
        assert_eq!(t.pins["c"], 80.);
        assert_eq!(t.pins["b"], 80.);
        let t = at(pos2(70., 0.));
        assert_eq!(t.pins.len(), 2);
        assert_eq!(t.pins["d"], 50.);
        assert_eq!(t.pins["e"], 50.);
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

    /// The highlight at this time.
    fn at(trace: &mut Trace, c: &Canvas, time: f64, pt: Option<Pos2>) {
        let input = RawInput { time: Some(time), ..Default::default() };
        let _ = Context::default().run(input, |ctx| trace.update(ctx, c, pt, 1.));
    }

    /// What stays lit at this place: the parts, and the pins.
    fn lit(c: &Canvas, pt: Pos2) -> (Vec<String>, Vec<String>) {
        let mut trace = Trace::default();
        at(&mut trace, c, 0., Some(pt));
        at(&mut trace, c, 1., Some(pt));
        assert_eq!((trace.strength, trace.shade), (1., 1.));
        assert!(trace.pins.values().all(|distance| *distance <= trace.radius));
        (trace.parts.into_iter().collect(), trace.pins.into_keys().collect())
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
        let mut trace = Trace::default();
        for (step, pt) in places.into_iter().enumerate() {
            at(&mut trace, &c, step as f64, Some(pt));
            at(&mut trace, &c, step as f64 + 0.5, Some(pt));
            assert!(trace.target.is_none() && trace.strength == 0. && trace.shade == 0.);
        }
        c.select(Selection::from(["r".into()]));
        for menu in [CanvasMenu::Edit(Pos2::ZERO), CanvasMenu::Pin("uno.D2".into())] {
            c.menu = Some(menu);
            at(&mut trace, &c, 10., None);
            assert!(trace.target.is_none());
        }
        // What the code points at still lights up, and nothing goes dark for it.
        c.menu = None;
        c.called = vec!["D2".into()];
        at(&mut trace, &c, 11., None);
        at(&mut trace, &c, 12., None);
        assert_eq!((trace.strength, trace.shade), (1., 0.));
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
        let mut trace = Trace::default();
        at(&mut trace, &c, 0., Some(c.diagram.parts["r"].mid));
        at(&mut trace, &c, 1., Some(c.diagram.parts["r"].mid));
        c.trace = trace;
        let after = light(&c);
        for area in [part(&c, "r"), part(&c, "a"), wire(&c, "uno.D2"), stub(&c, "uno.D2")] {
            assert!(before(area, false) > 120 && after(area, false) >= before(area, false), "{area}");
        }
        for area in [part(&c, "s"), part(&c, "lone"), stub(&c, "uno.D3"), symbol(&c, "b.K")] {
            assert!(before(area, false) > 120 && after(area, false) < 60, "{area}");
        }
        let other = wire(&c, "uno.D3");
        assert!(before(other, true) > 120 && after(other, true) < 60);
    }

    #[test]
    fn a_menu_lights_up_every_selected_part() {
        let mut c = rgb();
        c.select(Selection::from(["pull".into(), "a".into()]));
        c.menu = Some(CanvasMenu::Edit(Pos2::ZERO));
        let mut trace = Trace::default();
        at(&mut trace, &c, 0., None);
        at(&mut trace, &c, 1., None);
        for pin in ["pull.1", "pull.2", "a.A", "a.B"] {
            assert_eq!(trace.pins[pin], 0., "{pin}");
        }
        assert!(trace.pins.contains_key("uno.D2") && !trace.pins.contains_key("uno.D3"));
    }

    #[test]
    fn the_rest_goes_dark_without_a_flicker_between_parts() {
        let c = leds();
        let on = |id: &str| Some(c.diagram.parts[id].mid);
        let mut t = Trace::default();
        at(&mut t, &c, 0., on("a"));
        at(&mut t, &c, 0.1, on("a"));
        assert_eq!((t.strength, t.shade), (0., 0.), "a pointer that only passes changes nothing");
        at(&mut t, &c, 0.2625, on("a"));
        assert!((0.49..0.51).contains(&(t.radius / t.extent)));
        at(&mut t, &c, 1., on("a"));
        assert_eq!((t.strength, t.shade, t.shade_of("b"), t.shade_of("a")), (1., 1., 1., 0.));

        // Over a gap and back.
        at(&mut t, &c, 2., None);
        at(&mut t, &c, 2.1, None);
        assert_eq!((t.strength, t.shade), (1., 1.));
        at(&mut t, &c, 2.12, on("a"));
        assert_eq!((t.strength, t.radius), (1., t.extent));

        // Over a gap to another part.
        at(&mut t, &c, 3., None);
        for step in 0..40 {
            at(&mut t, &c, 3.1 + f64::from(step) / 100., on("b"));
            assert_eq!(t.shade, 1., "step {step}");
        }
        assert_eq!((t.shade_of("a"), t.shade_of("b")), (1., 0.));

        // A late frame makes no difference.
        at(&mut t, &c, 4., on("a"));
        at(&mut t, &c, 4.2, on("a"));
        assert_eq!((t.shade, t.shade_of("a")), (1., 0.));
        at(&mut t, &c, 4.5, on("a"));

        // Away from everything it ends.
        at(&mut t, &c, 5., None);
        at(&mut t, &c, 5.1875, None);
        assert!((0.4..0.6).contains(&t.shade) && t.strength == t.shade);
        at(&mut t, &c, 5.3, None);
        assert_eq!((t.strength, t.shade), (0., 0.));
    }

    #[test]
    fn leaving_a_part_for_a_called_pin_never_darkens_every_part() {
        let mut c = leds();
        c.called = vec!["D3".into()];
        let mut t = Trace::default();
        at(&mut t, &c, 0., Some(c.diagram.parts["a"].mid));
        at(&mut t, &c, 1., Some(c.diagram.parts["a"].mid));
        assert_eq!((t.shade, t.shade_of("a")), (1., 0.));

        // Darkness clears while the previous part is still bright, then the called pin lights up.
        for step in 0..=50 {
            at(&mut t, &c, 2. + f64::from(step) / 100., None);
            assert!(
                t.shade == 0. || t.shade_of("a") == 0.,
                "step {step}: shade={} a={}",
                t.shade,
                t.shade_of("a")
            );
        }
        assert_eq!((t.strength, t.shade), (1., 0.));
        assert!(t.calls("b") && !t.calls("a"));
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
        let mut trace = Trace::default();
        at(&mut trace, &c, 0., Some(c.diagram.parts["a"].mid));
        at(&mut trace, &c, 1., Some(c.diagram.parts["a"].mid));
        c.trace = trace;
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
        let mut t = Trace::default();
        at(&mut t, &c, 0., None);
        at(&mut t, &c, 1., None);
        assert!(t.pins.contains_key("a.K") && t.pins.contains_key("uno.GND"));

        let pinless = circuit(&json!({"version":2,"parts":{"uno":"Uno Rev3","a":"LED"},
            "layout":{"uno":[0,0],"a":[300,0]},"wires":[]}));
        let (parts, _) = lit(&pinless, pinless.diagram.parts["uno"].bounds.center());
        assert_eq!(parts, vec!["uno"]);
    }
}
