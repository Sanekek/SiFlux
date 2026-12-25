//! A one-shot connection reveal. Distances follow routed wires, including shared
//! trunks. Crossings and matching wire colors never imply connectivity.
use super::*;
use std::{cmp::Reverse, collections::BinaryHeap, time::Duration};

#[derive(PartialEq, Clone)]
enum Target {
    Pins(Vec<String>),
    /// Named in the code. The parts light up too.
    Called(Vec<String>),
    Wire(usize),
    /// The symbol on this pin.
    Supply(String),
}

fn hit(d: &Diagram, r: &Routes, pt: Pos2, z: f32) -> Option<Target> {
    if d.hit(pt).is_some() || d.body(pt).is_some() {
        return None;
    }
    if let Some(pin) = d.mark_at(pt) {
        return Some(Target::Supply(pin.to_owned()));
    }
    // Reverse paint order breaks ties at a crossing.
    r.paths
        .iter()
        .enumerate()
        .rev()
        .flat_map(|(i, path)| {
            path.windows(2).map(move |s| (i, Rect::from_two_pos(s[0], s[1]).distance_to_pos(pt)))
        })
        .filter(|(_, dist)| *dist <= (5. / z).clamp(3., 8.))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| Target::Wire(i))
}

pub(super) fn wire_at(c: &Canvas, pt: Pos2, z: f32) -> Option<&str> {
    match hit(&c.diagram, &c.routes, pt, z)? {
        Target::Wire(i) => Some(&c.diagram.wires[i][0]),
        _ => c.diagram.mark_at(pt),
    }
}

#[derive(Default)]
pub(super) struct Trace {
    target: Option<Target>,
    since: f64,
    fade: Option<f32>,
    pub strength: f32,
    pub radius: f32,
    extent: f32,
    pub pins: BTreeMap<String, f32>,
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
        let Some(Target::Called(pins)) = &self.target else { return false };
        part != "uno" && pins.iter().any(|pin| pin.split_once('.').is_some_and(|(id, _)| id == part))
    }
    pub fn update(&mut self, ctx: &Context, canvas: &Canvas, pointer: Option<Pos2>, z: f32) {
        let now = ctx.input(|i| i.time);
        let next = match &canvas.menu {
            Some(CanvasMenu::Pin(pin)) => Some(Target::Pins(vec![pin.clone()])),
            Some(CanvasMenu::Edit(_)) if !canvas.selected.is_empty() => Some(Target::Pins(
                canvas
                    .selected
                    .iter()
                    .flat_map(|id| &canvas.diagram.parts[id].pins)
                    .map(|(pin, _)| pin.clone())
                    .collect(),
            )),
            Some(CanvasMenu::Edit(_)) => None,
            None => pointer
                .and_then(|pt| hit(&canvas.diagram, &canvas.routes, pt, z))
                .or_else(|| canvas.inspection_seed().map(|p| Target::Pins(vec![p.to_owned()])))
                .or_else(|| {
                    let pins = canvas.called_signal();
                    (!pins.is_empty()).then(|| Target::Called(pins.into_iter().collect()))
                }),
        };
        let delay = if matches!(next, Some(Target::Wire(_) | Target::Supply(_))) { 0.15 } else { 0. };
        if next != self.target {
            self.target = next;
            self.since = now;
            self.fade = Some(self.strength);
        }
        let age = (now - self.since) as f32;
        if let Some(strength) = self.fade {
            self.strength = strength * (1. - age / 0.075).max(0.);
            if self.strength > 0. {
                ctx.request_repaint();
            }
            let Some(target) = &self.target else { return };
            if age < delay {
                ctx.request_repaint_after(Duration::from_secs_f32(delay - age));
                return;
            }
            *self = Self::build(canvas, target, pointer.unwrap_or_default(), self.since);
        }
        if self.target.is_some() && self.extent > 0. {
            let t = ((age - delay) / 0.225).clamp(0., 1.);
            self.strength = (t * 4.).min(1.);
            self.radius = self.extent * t;
            if t < 1. {
                ctx.request_repaint();
            }
        }
    }

    fn build(c: &Canvas, target: &Target, pt: Pos2, since: f64) -> Self {
        let d = &c.diagram;
        let r = &c.routes;
        let mut trace = Self { target: Some(target.clone()), since, ..Default::default() };
        let seeds = match target {
            Target::Pins(pins) | Target::Called(pins) => pins.as_slice(),
            Target::Supply(pin) => std::slice::from_ref(pin),
            Target::Wire(_) => &[],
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
            pin == "uno.GND"
                || pin.split_once('.').is_some_and(|(id, _)| c.info["components"][id]["kind"] == "Ground")
        };
        let ids: BTreeMap<_, _> = d.pins.keys().enumerate().map(|(i, p)| (p, i)).collect();
        let branch = ids.len();
        let origin = branch + r.branches.len();
        let mut graph = vec![vec![]; origin + 1];
        let mut spans = vec![];
        for (i, (pair, path)) in d.wires.iter().zip(&r.paths).enumerate() {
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
            let joined: Vec<_> = ids.iter().filter(|(pin, _)| joined(pin)).map(|(_, &i)| i).collect();
            for w in joined.windows(2) {
                graph[w[0]].push((w[1], 0.));
                graph[w[1]].push((w[0], 0.));
            }
        }
        let mut distances = vec![f32::INFINITY; graph.len()];
        let mut queue = BinaryHeap::new();
        for i in seeds.iter().filter_map(|p| ids.get(p).copied()).chain(source.map(|_| origin)) {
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
            .filter(|(_, i)| distances[*i].is_finite() && !graph[*i].is_empty())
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
        // Symbols light up without a wire between them.
        if !trace.pins.is_empty() {
            trace.extent = trace.extent.max(1.);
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
        c
    }

    #[test]
    fn follows_branches_without_shortcuts_through_crossings() {
        let c = fixture();
        let at = |pt| Trace::build(&c, &hit(&c.diagram, &c.routes, pt, 1.).unwrap(), pt, 0.);
        let t = Trace::build(&c, &Target::Pins(vec!["b".into()]), Pos2::ZERO, 0.);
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

    #[test]
    fn selection_reveals_shared_and_distinct_nets_from_every_selected_pin() {
        let graph = crate::project::Project::new("RGB").graph.unwrap();
        let mut c = Canvas::load(&graph).unwrap();
        while c.routes.advance(&c.diagram) {}
        c.select(Selection::from(["pull".into(), "a".into()]));
        c.menu = Some(CanvasMenu::Edit(Pos2::ZERO));
        let mut trace = Trace::default();
        trace.update(&Context::default(), &c, None, 1.);
        for pin in ["pull.1", "pull.2", "a.A", "a.B"] {
            assert_eq!(trace.pins[pin], 0., "{pin}");
        }
        for pin in ["uno.5V", "uno.D2", "uno.GND"] {
            assert!(trace.pins.contains_key(pin), "{pin}");
        }
        assert!(!trace.pins.contains_key("uno.D3"));
    }

    #[test]
    fn component_reveals_all_connected_pins_then_fades() {
        let graph = crate::project::Project::new("RGB").graph.unwrap();
        let mut c = Canvas::load(&graph).unwrap();
        while c.routes.advance(&c.diagram) {}
        let ctx = Context::default();
        let mut t = Trace::default();
        let pt = c.diagram.parts["pull"].mid;
        assert!(hit(&c.diagram, &c.routes, pt, 1.).is_none());
        assert!(hit(&c.diagram, &c.routes, c.diagram.pins["pull.1"].0, 1.).is_none());
        c.select(Selection::from(["pull".into()]));
        let mut frame = |time, open: bool| {
            c.menu = open.then_some(CanvasMenu::Edit(Pos2::ZERO));
            let _ =
                ctx.run(RawInput { time: Some(time), ..Default::default() }, |ctx| t.update(ctx, &c, None, 1.));
            (t.strength, t.radius, t.extent)
        };
        assert_eq!(frame(0., true).0, 0.);
        let (_, radius, extent) = frame(0.1125, true);
        assert!((0.49..0.51).contains(&(radius / extent)));
        assert_eq!(frame(0.225, true), (1., extent, extent));
        assert_eq!(frame(2., true), (1., extent, extent));
        assert_eq!(frame(2.1, false).0, 1.);
        assert!((0.4..0.6).contains(&frame(2.1375, false).0));
        assert_eq!(frame(2.175, false).0, 0.);
        assert_eq!(t.pins["pull.1"], 0.);
        assert_eq!(t.pins["pull.2"], 0.);
        assert!(t.pins.contains_key("uno.D2"));
        assert!(!t.pins.contains_key("uno.D3"));
    }
}
