//! Ground and supply symbols. Each pin on GND, 5 V or 3.3 V gets one instead of a wire, if it has room.
//!
//! Only the drawing is automatic. The circuit still lists which pins are connected, so edits here keep
//! the pins on a supply that only reached it through a wire nobody could see.
use super::{geometry::Diagram, paint::View, route::PITCH, *};
use std::collections::HashMap;

pub(super) const RAILS: [&str; 3] = ["5V", "3V3", "GND"];
/// Free space between a symbol and a wire that passes it.
pub(super) const CLEAR: f32 = 6.;
const TEXT: f32 = 12.;
/// No symbol goes further from its pin.
const REACH: f32 = 64.;

/// The supplies that each pin is connected to. More than one is a short.
pub(super) fn rails(info: &Value) -> BTreeMap<String, Vec<&'static str>> {
    let mut found = BTreeMap::new();
    for net in info["nets"].as_array().into_iter().flatten() {
        let net: Vec<_> = net.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let rails: Vec<_> = RAILS.into_iter().filter(|rail| net.iter().any(|pin| is_rail(pin, rail))).collect();
        if !rails.is_empty() {
            found.extend(net.into_iter().map(|pin| (pin.to_owned(), rails.clone())));
        }
    }
    found
}

/// Whether this is the pin of the board that gives the supply.
fn is_rail(pin: &str, rail: &str) -> bool {
    pin.strip_prefix("uno.") == Some(rail)
}

fn is_ground(parts: &Value, pin: &str) -> bool {
    pin.split_once('.').is_some_and(|(id, _)| parts[id] == "Ground")
}

#[derive(Clone, PartialEq)]
pub(super) struct Mark {
    pub rail: &'static str,
    /// From the pin to the first bar.
    lead: Vec<Pos2>,
    /// Where the symbol points.
    dir: Vec2,
    /// The middle of the name. GND needs none.
    name: Option<Pos2>,
    /// What it covers: the lead without its start, which touches the part, then the bars and the name.
    pub covers: Vec<Rect>,
    pub area: Rect,
}

impl Mark {
    fn new(rail: &'static str, at: Pos2, out: Vec2, dir: Vec2, reach: f32) -> Self {
        let mut lead = vec![at];
        if dir == out || out == Vec2::ZERO {
            lead.push(at + dir * reach);
        } else {
            lead.extend([at + out * reach, at + out * reach + dir * 8.]);
        }
        let tip = lead[lead.len() - 1];
        let start = at + (lead[1] - at).normalized() * 4.;
        let across = vec2(dir.y, dir.x).abs();
        let mut head = Self::bars(rail).iter().fold(Rect::NOTHING, |r, (depth, half)| {
            r.union(Rect::from_center_size(tip + dir * *depth, across * 2. * *half))
        });
        let name = (rail != "GND").then(|| {
            let size = vec2(rail.len() as f32 * TEXT * 0.6, TEXT);
            let at = tip + dir * (4. + (size * dir).length() / 2.);
            head = head.union(Rect::from_center_size(at, size));
            at
        });
        let covers = vec![Rect::from_two_pos(start, lead[1]), Rect::from_two_pos(lead[1], tip), head];
        let area = covers.iter().fold(Rect::NOTHING, |r, part| r.union(*part));
        Self { rail, lead, dir, name, covers, area }
    }

    /// How far each bar is from the first one, and half its length.
    fn bars(rail: &str) -> &'static [(f32, f32)] {
        if rail == "GND" { &[(0., 10.), (4.5, 6.5), (9., 3.)] } else { &[(0., 8.)] }
    }

    /// Ways to draw it at a pin, the best one first: ground hangs down and a supply stands up. They leave some
    /// room to the pin and its name, or a little less if there is no more.
    fn choices(rail: &'static str, at: Pos2, out: Vec2) -> Vec<Self> {
        let down = if rail == "GND" { Vec2::Y } else { -Vec2::Y };
        let (side, tight) = if rail == "GND" { (18., 12.) } else { (25., 16.) };
        let ways = if out == Vec2::ZERO {
            vec![(down, 10.), (Vec2::X, 12.), (-Vec2::X, 12.), (-down, 10.), (down, 24.), (-down, 24.)]
        } else if out.x == 0. {
            vec![(out, 12.), (out, 9.), (out, 22.), (Vec2::X, 12.), (-Vec2::X, 12.)]
        } else {
            vec![
                (down, side),
                (down, tight),
                (down, tight + 14.),
                (out, 15.),
                (out, 9.),
                (out, 22.),
                (down, tight + 28.),
                (-down, tight),
            ]
        };
        ways.into_iter().map(|(dir, reach)| Self::new(rail, at, out, dir, reach)).collect()
    }

    pub fn draw(&self, p: &Painter, view: View, stroke: Stroke) {
        p.add(Shape::line(self.lead.iter().map(|&at| view.point(at)).collect(), stroke));
        let tip = self.lead[self.lead.len() - 1];
        let across = vec2(self.dir.y, self.dir.x).abs();
        for (depth, half) in Self::bars(self.rail) {
            let at = tip + self.dir * *depth;
            p.line_segment([view.point(at - across * *half), view.point(at + across * *half)], stroke);
        }
    }

    pub fn draw_name(&self, p: &Painter, view: View, color: Color32) {
        if let Some(at) = self.name {
            text(p, view.point(at), Align2::CENTER_CENTER, self.rail, super::zoom_font(TEXT * view.z), color);
        }
    }
}

impl Diagram {
    /// Gives each pin on a supply its symbol, then hides the wires that these replace.
    pub(super) fn place_supplies(&mut self, info: &Value) {
        // A net with two supplies is a short, and its wires should show.
        let single = |(pin, rails): (_, Vec<_>)| (rails.len() == 1).then(|| (pin, rails[0]));
        self.supplied = rails(info).into_iter().filter_map(single).collect();
        self.place_supplies_known(info);
    }

    /// Places supply symbols using `self.supplied` (already populated from topology).
    pub(super) fn place_supplies_known(&mut self, info: &Value) {
        if self.supplied.is_empty() {
            return;
        }
        const CELL: f32 = 2. * REACH;
        let cell_range = |r: Rect| {
            (
                (r.min.x / CELL).floor() as i32..=(r.max.x / CELL).floor() as i32,
                (r.min.y / CELL).floor() as i32..=(r.max.y / CELL).floor() as i32,
            )
        };
        let insert = |grid: &mut HashMap<(i32, i32), Vec<usize>>, r: Rect, idx: usize| {
            let (xs, ys) = cell_range(r);
            for cx in xs {
                for cy in ys.clone() {
                    grid.entry((cx, cy)).or_default().push(idx);
                }
            }
        };

        let kind = |id: &str| {
            self.parts
                .get(id)
                .map(|part| part.kind.as_str())
                .filter(|k| !k.is_empty())
                .unwrap_or_else(|| info["components"][id]["kind"].as_str().unwrap_or_default())
        };
        let wired: BTreeSet<&str> = self.wires.iter().flatten().map(String::as_str).collect();
        // Bodies, captions and symbols, the names of pins, and the pins with the start of their wires.
        let (mut taken, mut names, mut lanes) = (vec![], vec![], vec![]);
        let mut taken_grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        let mut names_grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        let mut lanes_grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (id, part) in &self.parts {
            let part_kind = kind(id);
            // A pin is on the edge of its own part.
            if part_kind != "Junction" {
                let r = part.bounds.shrink(1.);
                insert(&mut taken_grid, r, taken.len());
                taken.push(r);
            }
            if part.label.is_positive() {
                let r = part.label.expand(2.);
                insert(&mut taken_grid, r, taken.len());
                taken.push(r);
            }
            for r in part.names() {
                insert(&mut names_grid, r, names.len());
                names.push(r);
            }
            for (pin, (at, out)) in &part.pins {
                let steps = match (wired.contains(pin.as_str()), self.supplied.contains_key(pin)) {
                    (false, _) => 0_f32,
                    (_, true) => 1.,
                    _ => 3.,
                };
                let step = *out * PITCH;
                let r = Rect::from_two_pos(*at, *at + step * steps).expand(CLEAR + 0.5);
                insert(&mut lanes_grid, r, lanes.len());
                lanes.push((pin.as_str(), *at, step, steps, r));
            }
        }
        // Junctions have the most ways out, so they come last.
        let of = |pin: &str, name: &str| pin.split_once('.').is_some_and(|(id, _)| kind(id) == name);
        let mut order: Vec<_> =
            self.supplied.iter().map(|(pin, rail)| (of(pin, "Junction"), pin.clone(), *rail)).collect();
        order.sort_unstable();
        let mut taken_near = vec![];
        let mut names_near = vec![];
        let mut lanes_near = vec![];
        for (_, pin, rail) in order {
            let Some(&(at, out)) = self.pins.get(&pin).filter(|_| !of(&pin, "Ground")) else { continue };
            let near = Rect::from_center_size(at, Vec2::splat(2. * REACH));
            let (xs, ys) = cell_range(near);
            taken_near.clear();
            names_near.clear();
            lanes_near.clear();
            for cx in xs {
                for cy in ys.clone() {
                    if let Some(bucket) = taken_grid.get(&(cx, cy)) {
                        for &i in bucket {
                            let r = taken[i];
                            if near.intersects(r) {
                                taken_near.push(r);
                            }
                        }
                    }
                    if let Some(bucket) = names_grid.get(&(cx, cy)) {
                        for &i in bucket {
                            let r = names[i];
                            if near.intersects(r) {
                                names_near.push(r);
                            }
                        }
                    }
                    if let Some(bucket) = lanes_grid.get(&(cx, cy)) {
                        for &i in bucket {
                            let lane = lanes[i];
                            if lane.0 != pin && near.intersects(lane.4) {
                                lanes_near.push(lane);
                            }
                        }
                    }
                }
            }
            let free = |mark: &Mark, most: f32| {
                let clear = |r: &Rect| !mark.covers.iter().any(|part| r.intersects(*part));
                let head = mark.covers[mark.covers.len() - 1];
                taken_near.iter().all(clear)
                    && names_near.iter().all(|r| !r.intersects(head))
                    && lanes_near.iter().all(|&(_, at, step, steps, _)| {
                        clear(&Rect::from_two_pos(at, at + step * steps.min(most)).expand(CLEAR + 0.5))
                    })
            };
            // 5V above 3V3 on the board leaves it the room.
            let below = self.supplied.get("uno.3V3").and_then(|_| self.pins.get("uno.3V3"));
            let close = pin == "uno.5V" && below.is_some_and(|(other, _)| (*other - at).length() < GRID + 1.);
            let choices = &Mark::choices(rail, at, out)[usize::from(close)..];
            // Wires like room to turn behind the symbols of their neighbors, but can do with less.
            if let Some(mark) = [3., 1.].iter().find_map(|&most| choices.iter().find(|mark| free(mark, most))) {
                for part in &mark.covers {
                    let r = part.expand(3.);
                    insert(&mut taken_grid, r, taken.len());
                    taken.push(r);
                }
                self.marks.insert(pin, mark.clone());
            }
        }
        for part in self.parts.values() {
            let marks = part.pins.iter().filter_map(|(pin, _)| self.marks.get(pin));
            if let Some(area) = marks.map(|mark| mark.area.expand(CLEAR)).reduce(Rect::union) {
                self.outlines.push(area.union(part.bounds.expand(10.)));
            }
        }
        // A pin without room keeps the shortest wire that leads to a symbol. The board has the name of its
        // own supply pins on it.
        let named = |pin: &str| RAILS.iter().any(|rail| is_rail(pin, rail)) || of(pin, "Ground");
        let mut done: BTreeSet<&str> = self
            .supplied
            .keys()
            .map(String::as_str)
            .filter(|pin| self.marks.contains_key(*pin) || named(pin))
            .collect();
        let mut hidden: BTreeMap<usize, u32> = BTreeMap::new();
        for (i, [a, b]) in self.wires.iter().enumerate().filter(|(_, [a, _])| self.supplied.contains_key(a)) {
            let gap = (self.pins[a].0 - self.pins[b].0).abs();
            hidden.insert(i, (gap.x + gap.y).to_bits());
        }
        loop {
            let open = |i: &usize| self.wires[*i].iter().filter(|pin| !done.contains(pin.as_str())).count();
            let next = hidden.iter().filter(|(i, _)| open(i) == 1).min_by_key(|(_, gap)| **gap).map(|(&i, _)| i);
            if let Some(i) = next {
                hidden.remove(&i);
                done.extend(self.wires[i].iter().map(String::as_str));
            } else if let Some(&i) = hidden.keys().find(|i| open(i) == 2) {
                // No pin of this net has room.
                done.insert(&self.wires[i][0]);
            } else {
                break;
            }
        }
        self.hidden = hidden.into_keys().collect();
    }

    pub(super) fn mark_at(&self, pt: Pos2) -> Option<&str> {
        self.marks.iter().find(|(_, mark)| mark.area.expand(3.).contains(pt)).map(|(pin, _)| pin.as_str())
    }
}

/// Wires each of these pins to its supply unless it gets there already. The user's own ground symbols may
/// stay without a wire.
fn attach<'a>(g: &mut Value, pins: impl Iterator<Item = (&'a str, &'static str)>) {
    // Each pin points at another one of its net, and the last one at itself.
    let (mut ids, mut next) = (BTreeMap::<String, usize>::new(), vec![]);
    let mut join = |a: &str, b: &str| {
        let [a, b] = [a, b].map(|pin| {
            let mut at = ids.get(pin).copied().unwrap_or_else(|| {
                ids.insert(pin.to_owned(), next.len());
                next.push(next.len());
                next.len() - 1
            });
            while next[at] != at {
                next[at] = next[next[at]];
                at = next[at];
            }
            at
        });
        next[a] = b;
        a == b
    };
    for pair in g["wires"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b)) = (pair[0].as_str(), pair[1].as_str()) {
            join(a, b);
            // The engine joins every wired ground symbol.
            for pin in [a, b].into_iter().filter(|pin| is_ground(&g["parts"], pin)) {
                join(pin, "uno.GND");
            }
        }
    }
    for (pin, rail) in pins {
        let rail = format!("uno.{rail}");
        if pin != rail
            && !is_ground(&g["parts"], pin)
            && !join(pin, &rail)
            && let Some(wires) = g["wires"].as_array_mut()
        {
            wires.push(json!([pin, rail]));
        }
    }
}

impl Canvas {
    /// Puts pins back on the supply they had before `next` lost parts or wires, except the `cut` ones.
    pub(super) fn keep_supplies(&self, next: &mut Value, cut: impl Fn(&str) -> bool) {
        let parts = next["parts"].clone();
        let left = |pin: &str| pin.split_once('.').is_some_and(|(id, _)| parts.get(id).is_some());
        let pins = self.diagram.supplied.iter().map(|(pin, rail)| (pin.as_str(), *rail));
        attach(next, pins.filter(|(pin, _)| !cut(pin) && left(pin)));
    }

    /// Puts pasted pins on the supplies that they had where they were copied.
    pub(super) fn paste_supplies(&self, g: &mut Value, pins: &[(String, &'static str)]) {
        let has =
            |rail: &str| self.info["pins"]["uno"].as_array().is_some_and(|all| all.iter().any(|pin| pin == rail));
        attach(g, pins.iter().filter(|(_, rail)| has(rail)).map(|(pin, rail)| (pin.as_str(), *rail)));
    }

    /// Removes the wires of a pin. On a supply only this pin leaves, and for the pin of the board all others do.
    pub(super) fn disconnect(&mut self, g: &mut Value, pin: &str) {
        let supply = self.diagram.supplied.get(pin).copied();
        let all = supply.filter(|rail| is_rail(pin, rail));
        self.edit(g, |canvas, next| {
            if let Some(wires) = next["wires"].as_array_mut() {
                wires.retain(|pair| match all {
                    Some(rail) => pair[0].as_str().and_then(|end| canvas.diagram.supplied.get(end)) != Some(&rail),
                    None => pair[0] != pin && pair[1] != pin,
                });
            }
            if all.is_none() {
                canvas.keep_supplies(next, |other| other == pin);
            }
        });
    }

    /// Wires two pins, or removes the connection if they have one.
    pub(super) fn connect(&mut self, g: &mut Value, a: &str, b: &str) {
        let supplied = &self.diagram.supplied;
        if a != b
            && let Some(&rail) = supplied.get(a)
            && supplied.get(b) == Some(&rail)
        {
            let source = |pin: &str| is_rail(pin, rail) || is_ground(&g["parts"], pin);
            match (source(a), source(b)) {
                (false, true) => return self.disconnect(g, a),
                (true, false) => return self.disconnect(g, b),
                (false, false) => {
                    self.error = format!(
                        "{} and {} are both on {rail} already. To disconnect one, click it and then {rail} on the board.",
                        called(&self.info, a),
                        called(&self.info, b)
                    );
                    return;
                }
                (true, true) => (),
            }
        }
        self.edit(g, |_, next| wire(next, a, b));
    }
}

#[cfg(test)]
mod tests;
