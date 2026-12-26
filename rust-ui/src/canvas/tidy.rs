//! Corrects where an assistant put new parts: off other parts, and with their pins to what they are wired to.
use super::{
    geometry::{Diagram, Part},
    origin, rotate, symbol,
};
use crate::canvas::route::{PITCH, Port};
use eframe::egui::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Parts move in these steps, so they stay on the grid.
const STEP: f32 = 20.;
/// How many steps a part may go to each side.
const REACH: i32 = 60;
/// How many moves one circuit gets, so that a senseless one does not take long.
const MOVES: usize = 100;
/// Parts stay within the range that a project allows.
const FAR: f32 = 4000.;
/// A part only turns if that saves more wire than this.
const WORTH: f32 = 80.;

/// The layout origins and rotations of the `new` parts that should stand differently. `info` describes the
/// circuit. The other parts and all wires stay as they are.
pub fn tidy(info: &Value, new: &BTreeSet<&str>) -> BTreeMap<String, ([i32; 2], u64)> {
    let mut plan = Plan { info, diagram: Diagram::new(&info["graph"], info), new };
    let before = plan.diagram.parts.clone();
    // A turned part can change what is best for the next one.
    for _ in 0..3 {
        if new.iter().filter(|id| plan.turn(id)).count() == 0 {
            break;
        }
    }
    // Every move leaves fewer parts on others.
    for _ in 0..MOVES {
        if !plan.spread() {
            break;
        }
    }
    let changed = before.iter().filter_map(|(id, old)| {
        let now = &plan.diagram.parts[id];
        let corner = origin(&info["graph"], id) + (now.mid - old.mid);
        (now.mid != old.mid || now.angle != old.angle)
            .then(|| (id.clone(), ([corner.x.round() as i32, corner.y.round() as i32], now.angle)))
    });
    changed.collect()
}

/// One end of a wire, on a part that moves or on the board.
struct End {
    port: Port,
    moves: bool,
    board: bool,
}

struct Plan<'a> {
    info: &'a Value,
    diagram: Diagram,
    new: &'a BTreeSet<&'a str>,
}

/// Where no other part may be.
fn areas(id: &str, part: &Part) -> [Rect; 2] {
    let room = if id == "uno" { rotate(vec2(STEP, -1.), part.angle).abs() } else { Vec2::ZERO };
    [part.bounds.shrink(1.).expand2(room), part.label.shrink(1.)]
}

fn covers(a: (&str, &Part), b: (&str, &Part)) -> bool {
    let (a, b) = (areas(a.0, a.1), areas(b.0, b.1));
    a.iter().any(|r| b.iter().any(|other| r.is_positive() && other.is_positive() && r.intersects(*other)))
}

/// What a wire between these ends costs: its length and its bends.
fn cost((a, out_a): Port, (b, out_b): Port) -> f32 {
    let (from, to) = (a + out_a * PITCH, b + out_b * PITCH);
    let way = to - from;
    let bend = |out: Vec2, way: Vec2| match out.dot(way) {
        ahead if ahead < 0. => 80.,
        ahead if ahead < way.length() / 2. => 20.,
        _ => 0.,
    };
    let straight = way.x.abs().min(way.y.abs()) < 1.;
    way.x.abs() + way.y.abs() + bend(out_a, way) + bend(out_b, -way) + if straight { 0. } else { 40. }
}

fn owner(pin: &str) -> &str {
    pin.split_once('.').map_or(pin, |(id, _)| id)
}

impl Plan<'_> {
    /// The wires that are drawn. Supplies have a symbol instead.
    fn wires(&self) -> impl Iterator<Item = [&str; 2]> {
        let drawn = self.diagram.wires.iter().filter(|[a, _]| !self.diagram.supplied.contains_key(a));
        drawn.map(|pair| pair.each_ref().map(String::as_str))
    }

    /// The ends of the wires of these parts.
    fn ends(&self, parts: &BTreeMap<&str, &Part>) -> Vec<[End; 2]> {
        let end = |pin: &str| {
            let part = parts.get(owner(pin));
            let own = part.and_then(|part| part.pins.iter().find(|(name, _)| name == pin)).map(|(_, port)| *port);
            let port = own.or_else(|| self.diagram.pins.get(pin).copied())?;
            Some(End { port, moves: part.is_some(), board: owner(pin) == "uno" })
        };
        let wires = self.wires().filter(|pair| pair.iter().any(|pin| parts.contains_key(owner(pin))));
        wires.filter_map(|[a, b]| Some([end(a)?, end(b)?])).collect()
    }

    /// What these wires cost if their parts go this way.
    fn length(&self, ends: &[[End; 2]], shift: Vec2) -> f32 {
        let costs = ends.iter().map(|pair| {
            let [a, b] = pair.each_ref().map(|end| {
                let (at, out) = end.port;
                (if end.moves { at + shift } else { at }, out)
            });
            let face =
                |end: &End, port: Port, other: Port| if end.board { self.board(port, other.0) } else { port };
            cost(face(&pair[0], a, b), face(&pair[1], b, a))
        });
        costs.sum()
    }

    /// The board moves its pins to the side of the parts that they go to.
    fn board(&self, port: Port, to: Pos2) -> Port {
        let Some(board) = self.diagram.parts.get("uno").filter(|board| board.angle.is_multiple_of(180)) else {
            return port;
        };
        let edge = if to.x < board.bounds.left() {
            board.bounds.left()
        } else if to.x > board.bounds.right() {
            board.bounds.right()
        } else {
            return port;
        };
        (pos2(edge, port.0.y), vec2((to.x - board.mid.x).signum(), 0.))
    }

    fn put(&mut self, id: &str, part: Part) {
        self.diagram.pins.extend(part.pins.iter().cloned());
        self.diagram.parts.insert(id.to_owned(), part);
    }

    /// Turns a part if its wires get much better.
    fn turn(&mut self, id: &str) -> bool {
        let now = &self.diagram.parts[id];
        let value = Some(&self.info["components"][id]["value"]);
        if matches!(now.kind.as_str(), "Junction" | "Ground") || symbol::display_bounds(&now.kind, value).is_some()
        {
            return false;
        }
        // The third pin of a small part is below it, so it can face all sides. The others only read well as
        // they are, or the other way round.
        let turns: &[u64] = if now.pins.len() == 3 && !symbol::tall(&now.kind) { &[180, 90, 270] } else { &[180] };
        let covered = |part: &Part| {
            self.diagram.parts.iter().filter(|(other, at)| *other != id && covers((id, part), (other, at))).count()
        };
        let most = covered(now);
        let length = |part: &Part| self.length(&self.ends(&BTreeMap::from([(id, part)])), Vec2::ZERO);
        let limit = length(now) - WORTH;
        let better = turns
            .iter()
            .map(|by| {
                let angle = (now.angle + by) % 360;
                let place = json!({"layout":{id:self.info["graph"]["layout"][id]},"rotations":{id:angle}});
                Part::new(&place, self.info, id, &self.diagram)
            })
            .filter(|part| covered(part) <= most)
            .map(|part| (length(&part), part))
            .filter(|(length, _)| *length < limit)
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        let Some((_, part)) = better else { return false };
        self.put(id, part);
        true
    }

    /// A new part and those that wires join to it without the board between.
    fn group(&self, id: &str) -> BTreeSet<String> {
        let mut group = BTreeSet::from([id.to_owned()]);
        loop {
            let near = self.wires().filter_map(|pair| {
                let [a, b] = pair.map(owner);
                let next = if group.contains(a) { b } else { a };
                (group.contains(a) != group.contains(b) && self.new.contains(next)).then(|| next.to_owned())
            });
            let near: Vec<_> = near.collect();
            if near.is_empty() {
                return group;
            }
            group.extend(near);
        }
    }

    /// Moves one new part off another one, alone or with its group. Returns whether there was one.
    fn spread(&mut self) -> bool {
        let parts: Vec<_> = self.diagram.parts.iter().collect();
        let pairs = parts.iter().enumerate().flat_map(|(i, a)| parts[..i].iter().map(move |b| (*a, *b)));
        let on = pairs.filter(|((a, at), (b, other))| {
            [a, b].iter().any(|id| self.new.contains(id.as_str())) && covers((a, at), (b, other))
        });
        let mut best: Option<(f32, Vec2, BTreeSet<String>)> = None;
        for ((a, _), (b, _)) in on {
            for (id, other) in [(a, b), (b, a)] {
                if !self.new.contains(id.as_str()) {
                    continue;
                }
                let group = self.group(id);
                let alone = BTreeSet::from([id.clone()]);
                for ids in [Some(alone), (group.len() > 1 && !group.contains(other)).then_some(group)] {
                    let Some(ids) = ids else { continue };
                    let most = best.as_ref().map_or(f32::INFINITY, |(cost, ..)| *cost);
                    if let Some((cost, shift)) = self.free(&ids, most) {
                        best = Some((cost, shift, ids));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        let Some((_, shift, ids)) = best else { return false };
        for id in ids {
            let moved = shifted(&self.diagram.parts[&id], shift);
            self.put(&id, moved);
        }
        true
    }

    /// The best way to a free place for these parts if it costs less than `most`: near, and with short wires.
    fn free(&self, ids: &BTreeSet<String>, most: f32) -> Option<(f32, Vec2)> {
        let (own, others): (Vec<_>, Vec<_>) = self.diagram.parts.iter().partition(|(id, _)| ids.contains(*id));
        // A part needs room for the start of its wires.
        let room = |id: &str, part: &Part| {
            let wired = part.pins.iter().filter(|(pin, _)| self.diagram.pin_net.contains_key(pin));
            let room = areas(id, part).into_iter().filter(|r| r.is_positive()).fold(Rect::NOTHING, Rect::union);
            wired.fold(room, |room, (_, (at, out))| room.union(Rect::from_pos(*at + *out * 26.)))
        };
        let taken: Vec<_> = others.iter().map(|(id, part)| room(id, part)).collect();
        let rooms: Vec<_> = own.iter().map(|(id, part)| room(id, part).expand(8.)).collect();
        let ends = self.ends(&own.iter().map(|(id, part)| (id.as_str(), *part)).collect());
        let stay = self.length(&ends, Vec2::ZERO);
        let mut best: Option<(f32, Vec2)> = None;
        // From near to far. The wires cannot save more than they cost now, so the search can end early.
        for way in 0..=2 * REACH {
            let far = way as f32 * STEP;
            if far - stay >= best.map_or(most, |(cost, _)| cost) {
                break;
            }
            for x in -way.min(REACH)..=way.min(REACH) {
                let y = way - x.abs();
                for y in if y == 0 { vec![0] } else { vec![y, -y] } {
                    let shift = vec2(x as f32, y as f32) * STEP;
                    if y.abs() > REACH
                        || own.iter().any(|(_, part)| (part.mid.to_vec2() + shift).abs().max_elem() > FAR)
                        || rooms
                            .iter()
                            .any(|room| taken.iter().any(|other| other.intersects(room.translate(shift))))
                    {
                        continue;
                    }
                    let cost = far + self.length(&ends, shift) - stay;
                    if cost < best.map_or(most, |(cost, _)| cost) {
                        best = Some((cost, shift));
                    }
                }
            }
        }
        best
    }
}

fn shifted(part: &Part, by: Vec2) -> Part {
    let mut part = part.clone();
    part.mid += by;
    for area in [&mut part.bounds, &mut part.label, &mut part.name, &mut part.value] {
        if area.is_finite() {
            *area = area.translate(by);
        }
    }
    for (_, (at, _)) in &mut part.pins {
        *at += by;
    }
    part
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(parts: Value, layout: Value, wires: Value) -> Value {
        let mut graph = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[61,37]},"wires":wires});
        for (key, values) in [("parts", parts), ("layout", layout)] {
            for (id, value) in values.as_object().unwrap() {
                graph[key][id] = value.clone();
            }
        }
        graph
    }

    /// The new places, after a check that no part is on another one there.
    fn tidied(graph: &Value, new: &[&str]) -> BTreeMap<String, ([i32; 2], u64)> {
        let describe =
            |graph: &Value| embedded_lab::desktop::describe(&serde_json::to_vec(graph).unwrap()).unwrap();
        let places = tidy(&describe(graph), &new.iter().copied().collect());
        let mut graph = graph.clone();
        for (id, (at, angle)) in &places {
            assert!(new.contains(&id.as_str()), "{id} was there before");
            (graph["layout"][id], graph["rotations"][id]) = (json!(at), json!(angle));
        }
        let info = describe(&graph);
        let parts: Vec<_> = Diagram::new(&info["graph"], &info).parts.into_iter().collect();
        for (i, (a, at)) in parts.iter().enumerate() {
            for (b, other) in &parts[..i] {
                assert!(!covers((a, at), (b, other)), "{a} is on {b}: {places:?}");
            }
        }
        places
    }

    #[test]
    fn a_clear_circuit_stays_as_it_is() {
        let graph = graph(
            json!({"SW1":"Pushbutton","R1":"Resistor","LED1":"LED"}),
            json!({"SW1":[-165,71],"R1":[361,21],"LED1":[531,21]}),
            json!([
                ["SW1.B", "uno.D2"],
                ["SW1.A", "uno.GND"],
                ["uno.D8", "R1.1"],
                ["R1.2", "LED1.A"],
                ["LED1.K", "uno.GND"]
            ]),
        );
        assert!(tidied(&graph, &["SW1", "R1", "LED1"]).is_empty());
    }

    #[test]
    fn parts_in_a_row_leave_a_covered_place_together() {
        let graph = graph(
            json!({"RLY1":"Relay","R1":"Resistor","LED1":"LED"}),
            json!({"RLY1":[361,21],"R1":[361,81],"LED1":[531,81]}),
            json!([["uno.D8", "R1.1"], ["R1.2", "LED1.A"], ["LED1.K", "uno.GND"], ["uno.D7", "RLY1.IN"]]),
        );
        let places = tidied(&graph, &["R1", "LED1"]);
        let shift = |id: &str, from: [i32; 2]| [0, 1].map(|i| places[id].0[i] - from[i]);
        assert_eq!(shift("R1", [361, 81]), shift("LED1", [531, 81]), "{places:?}");
        assert!(shift("R1", [361, 81]).iter().all(|way| way % 20 == 0));
    }

    #[test]
    fn many_parts_on_one_place_and_on_the_board_come_apart() {
        let ids: Vec<_> = (1..=12).map(|i| format!("R{i}")).collect();
        let parts = ids.iter().map(|id| (id.clone(), json!("Resistor"))).collect();
        let layout = ids.iter().map(|id| (id.clone(), json!([100, 60]))).collect();
        let graph = graph(Value::Object(parts), Value::Object(layout), json!([]));
        assert_eq!(tidied(&graph, &ids.iter().map(String::as_str).collect::<Vec<_>>()).len(), 12);
    }

    #[test]
    fn parts_turn_to_their_wires_but_displays_stay_upright() {
        let graph = graph(
            json!({"LED1":"LED","RV1":"Potentiometer","OLED1":"OLED display","SW1":"Pushbutton"}),
            json!({"LED1":[461,21],"RV1":[-239,21],"OLED1":[461,341],"SW1":[-239,221]}),
            json!([
                ["uno.D8", "LED1.K"],
                ["LED1.A", "uno.5V"],
                ["uno.A0", "RV1.W"],
                ["RV1.1", "uno.5V"],
                ["RV1.2", "uno.GND"],
                ["OLED1.SDA", "uno.A4"],
                ["OLED1.SCL", "uno.A5"],
                ["OLED1.VCC", "uno.5V"],
                ["OLED1.GND", "uno.GND"],
                ["SW1.A", "uno.D2"],
                ["SW1.B", "uno.GND"]
            ]),
        );
        let places = tidied(&graph, &["LED1", "RV1", "OLED1", "SW1"]);
        assert_eq!((places["LED1"].1, places["SW1"].1), (180, 180));
        assert!(!places.contains_key("OLED1"), "{places:?}");
        // The parts that were there keep their places.
        assert!(tidied(&graph, &[]).is_empty());
    }
}
