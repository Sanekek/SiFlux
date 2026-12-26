//! Layout, hit tests and routing all operate in the same unscaled coordinates.
use super::{control, origin, rotate, supply, symbol, value::property};
use crate::canvas::route::{Port, Routes};
use eframe::egui::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq)]
pub struct Part {
    pub kind: String,
    pub idle: symbol::IdleState,
    pub mid: Pos2,
    pub angle: u64,
    pub bounds: Rect,
    pub caption: String,
    pub label: Rect,
    pub name: Rect,
    pub value: Rect,
    pub pins: Vec<(String, Port)>,
}
impl Part {
    pub fn body(&self) -> Rect {
        self.bounds.union(self.label)
    }
    /// Where no wire may go.
    pub(super) fn obstacles(&self) -> impl Iterator<Item = Rect> {
        std::iter::once(self.bounds.expand(10.)).chain(self.label.is_positive().then(|| self.label.expand(6.)))
    }
    /// The names that are drawn beside its pins.
    pub(super) fn names(&self) -> impl Iterator<Item = Rect> {
        let inside =
            matches!(self.kind.as_str(), symbol::MATRIX | symbol::OLED | symbol::LCD | "Junction" | "Ground");
        self.pins.iter().filter(move |(pin, _)| !inside && !pin.starts_with("uno.")).map(|(pin, (at, out))| {
            let label = pin.split('.').next_back().unwrap_or_default();
            Rect::from_center_size(*at + name_shift(label, *out), vec2(8.4 * label.len() as f32, 14.))
        })
    }
    pub(super) fn new(g: &Value, info: &Value, id: &str, diagram: &Diagram) -> Self {
        let comp = &info["components"][id];
        let kind = comp["kind"].as_str().unwrap_or_default();
        let angle = g["rotations"][id].as_u64().unwrap_or_default();
        let labels = info["pins"][id].as_array().map_or(&[][..], Vec::as_slice);
        let kit = id == "uno" && labels.len() == 5;
        let half = if kit { 107. } else { symbol::offset(kind).y };
        let idle_base = symbol::State::idle(Some(&comp["value"]));
        let level = control::Level::of(comp);
        let saved = !info["graph"]["controls"][id].is_null();
        let idle = symbol::IdleState {
            lit: level.is_none() && control::start_position(comp) != 0,
            tint: idle_base.tint,
            setting: level.filter(|_| saved).map(|level| level.share(level.start.into())),
            grid: idle_base.grid,
        };

        let mid = (origin(g, id) + if kit { vec2(79., half) } else { symbol::offset(kind) }).to_pos2();
        let map = |x, y| mid + rotate(vec2(x, y), angle);
        let span = symbol::lead(kind);
        let mut pins = vec![];
        if id == "uno" && !kit {
            let (bounds, pins) = super::board::geometry(g, info, diagram, mid, angle);
            return Self {
                kind: kind.to_owned(),
                idle,
                mid,
                angle,
                bounds,
                caption: String::new(),
                label: Rect::NOTHING,
                name: Rect::NOTHING,
                value: Rect::NOTHING,
                pins,
            };
        }
        for (i, name) in labels.iter().enumerate() {
            let (at, direction) = if kit {
                (map(79., 51. - half + i as f32 * 34.), Vec2::X)
            } else {
                let (at, out) = symbol::terminal(kind, i, labels.len());
                (map(at.x, at.y), out)
            };
            pins.push((format!("{id}.{}", name.as_str().unwrap_or_default()), (at, rotate(direction, angle))));
        }
        let display = symbol::display_bounds(kind, Some(&comp["value"]));
        let bounds = if let Some(r) = display {
            Rect::from_two_pos(map(r.left(), r.top()), map(r.right(), r.bottom()))
        } else {
            match kind {
                _ if id == "uno" => Rect::from_two_pos(map(-79., -half), map(79., half)),
                "Junction" => Rect::from_center_size(mid, Vec2::splat(20.)),
                "Ground" => Rect::from_two_pos(map(-18., 0.), map(18., 21.)),
                _ if symbol::tall(kind) => Rect::from_two_pos(map(-span, -60.), map(span, 54.)),
                _ => {
                    let top = match kind {
                        "Buzzer" => 37.,
                        "LED" | "Photoresistor" | "Pushbutton" | "Limit switch" => 28.,
                        _ => 23.,
                    };
                    Rect::from_two_pos(map(-span, -top), map(span, if labels.len() == 3 { 32. } else { 18. }))
                }
            }
        };
        let mut part = Self {
            kind: kind.to_owned(),
            idle,
            mid,
            angle,
            bounds,
            caption: String::new(),
            label: Rect::NOTHING,
            name: Rect::NOTHING,
            value: Rect::NOTHING,
            pins,
        };
        if id == "uno" {
            return part;
        }
        // Labels show the reference designator and any value, never the
        // descriptive part name: SW1, GND1, R1 220 Ω. An LED itself shows its color.
        let caption = match kind {
            "Junction" | "LED" => String::new(),
            _ => property(kind).map(|q| q.display(comp)).unwrap_or_default(),
        };
        part.caption = if caption.is_empty() { id.into() } else { format!("{id}  {caption}") };
        // A 14 px monospace advance, in 1/64 px. Using a stable metric
        // keeps wire paths independent of display scale and zoom.
        const ADVANCE: f32 = 537. / 64.;
        let width = |text: &str| text.chars().count() as f32 * ADVANCE;
        // The terminals of a display are at one end of it.
        let center = if display.is_some() { bounds.center() } else { mid };
        if angle.is_multiple_of(180) == matches!(kind, "Ground" | symbol::OLED) {
            // Beside the part, the value is below the name, and both start or end at the part.
            const LINE: f32 = 17.;
            let left = angle == 270;
            // These are thinner than their bounds.
            let thin = if matches!(kind, "Resistor" | "Potentiometer" | "Fuse" | "Inductor") { 8. } else { 0. };
            let start = if left { bounds.left() + thin - 6. } else { bounds.right() - thin + 6. };
            let line = |text: &str, top: f32| {
                let min = pos2(if left { start - width(text) } else { start }, center.y + top);
                Rect::from_min_size(min, vec2(width(text), LINE))
            };
            part.name = line(id, if caption.is_empty() { -LINE / 2. } else { -LINE });
            part.label = part.name;
            if !caption.is_empty() {
                part.value = line(&caption, 0.);
                part.label = part.label.union(part.value);
            }
            part.label = part.label.expand2(vec2(2., 2.));
        } else {
            let width = width(&part.caption) + 4.;
            let top = if angle == 180 { bounds.bottom() + 4. } else { bounds.top() - 25. };
            part.label = Rect::from_min_size(pos2(center.x - width / 2., top), vec2(width, 21.));
            let left = part.label.min + vec2(2., 0.);
            part.name = Rect::from_min_size(left, vec2(id.len() as f32 * ADVANCE, 21.));
            if !caption.is_empty() {
                part.value = Rect::from_min_max(part.name.right_top(), part.label.max - vec2(2., 0.));
            }
        }
        part
    }
}
/// From a terminal to the middle of its name, for parts that show the names outside.
pub fn name_shift(label: &str, out: Vec2) -> Vec2 {
    if out.x == 0. {
        vec2(10. + 4. * label.len() as f32, 0.)
    } else {
        // Names of four letters and more would run into the body.
        vec2(out.x * (4.2 * label.len() as f32 - 12.6).max(0.), -14.)
    }
}

#[derive(Default, Clone)]
pub struct Diagram {
    pub parts: BTreeMap<String, Part>,
    pub pins: BTreeMap<String, Port>,
    pub wires: Vec<[String; 2]>,
    /// Whether the board uses the compact v2 layout.
    pub compact: bool,
    /// Board pin printed names that differ from their canonical label.
    pub pin_names: BTreeMap<String, String>,
    /// Parsed nets from `info["nets"]` and reverse index from pin to net index.
    pub nets: Vec<Vec<String>>,
    pub pin_net: BTreeMap<String, usize>,
    /// Pins on GND, 5 V or 3.3 V.
    pub(super) supplied: BTreeMap<String, &'static str>,
    /// The symbols on those pins.
    pub(super) marks: BTreeMap<String, supply::Mark>,
    /// Around each part with its symbols.
    pub(super) outlines: Vec<Rect>,
    /// Wires that the symbols replace.
    pub(super) hidden: BTreeSet<usize>,
}
// Only construct a diagram from desktop::describe or a position/rotation
// preview of that graph. Every wire then has two catalogued pins. Route
// indices are local to this wire order and are rebuilt on topology edits.
impl Diagram {
    pub fn new(g: &Value, info: &Value) -> Self {
        let mut diagram = Self { compact: info["graph"]["version"] == 2, ..Self::default() };
        if let Some(names) = info["pin_names"].as_object() {
            for (k, v) in names {
                if let Some(name) = v.as_str() {
                    diagram.pin_names.insert(k.clone(), name.to_owned());
                }
            }
        }
        for net in info["nets"].as_array().into_iter().flatten() {
            let pins: Vec<String> =
                net.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
            let idx = diagram.nets.len();
            for pin in &pins {
                diagram.pin_net.insert(pin.clone(), idx);
            }
            diagram.nets.push(pins);
        }
        // Place the board last so automatic placement can see actual terminal exits and labels.
        let ids = g["parts"].as_object().into_iter().flat_map(|m| m.keys());
        for id in ids.clone().filter(|id| *id != "uno").chain(ids.filter(|id| *id == "uno")) {
            let part = Part::new(g, info, id, &diagram);
            diagram.pins.extend(part.pins.iter().cloned());
            diagram.parts.insert(id.clone(), part);
        }
        for pair in g["wires"].as_array().into_iter().flatten() {
            if let (Some(a), Some(b)) = (pair[0].as_str(), pair[1].as_str()) {
                diagram.wires.push([a.into(), b.into()]);
            }
        }
        diagram.place_supplies(info);
        diagram
    }

    /// Rebuilds only the moved parts and supply symbols during a live drag preview, reusing untouched parts and topology.
    pub fn moved(&self, g: &Value, info: &Value, moved: &BTreeSet<String>) -> Self {
        let mut diagram = Self {
            compact: self.compact,
            pin_names: self.pin_names.clone(),
            nets: self.nets.clone(),
            pin_net: self.pin_net.clone(),
            wires: self.wires.clone(),
            supplied: self.supplied.clone(),
            ..Self::default()
        };
        let ids = g["parts"].as_object().into_iter().flat_map(|m| m.keys());
        for id in ids.clone().filter(|id| *id != "uno").chain(ids.filter(|id| *id == "uno")) {
            let part = if id != "uno"
                && !moved.contains(id)
                && let Some(prev) = self.parts.get(id)
            {
                prev.clone()
            } else {
                Part::new(g, info, id, &diagram)
            };
            diagram.pins.extend(part.pins.iter().cloned());
            diagram.parts.insert(id.clone(), part);
        }
        diagram.place_supplies_known(info);
        diagram
    }
    /// The pins on drawn wires. Those that the wires join have the same number.
    pub fn joined(&self) -> BTreeMap<&str, usize> {
        fn first(joined: &mut [usize], mut i: usize) -> usize {
            while joined[i] != i {
                joined[i] = joined[joined[i]];
                i = joined[i];
            }
            i
        }
        let mut ids = BTreeMap::new();
        let mut joined = vec![];
        for (_, pair) in self.wires.iter().enumerate().filter(|(i, _)| !self.hidden.contains(i)) {
            let [a, b] = [&pair[0], &pair[1]].map(|pin| {
                let id = *ids.entry(pin.as_str()).or_insert(joined.len());
                if id == joined.len() {
                    joined.push(id);
                }
                first(&mut joined, id)
            });
            joined[a.max(b)] = a.min(b);
        }
        ids.into_iter().map(|(pin, id)| (pin, first(&mut joined, id))).collect()
    }
    /// Everything that is drawn.
    pub fn area(&self, routes: &Routes) -> Rect {
        let parts = self.parts.values().map(Part::body).chain(self.marks.values().map(|mark| mark.area));
        let area = parts.fold(Rect::NOTHING, Rect::union);
        routes.paths.iter().flatten().fold(area, |r, &pt| r.union(Rect::from_pos(pt)))
    }
    pub fn hit(&self, p: Pos2) -> Option<String> {
        self.pins
            .iter()
            .filter(|(_, (at, _))| at.distance(p) <= 13.)
            .min_by(|(_, a), (_, b)| a.0.distance_sq(p).total_cmp(&b.0.distance_sq(p)))
            .map(|(name, _)| name.clone())
    }
    pub fn body(&self, p: Pos2) -> Option<String> {
        self.parts.iter().find(|(_, s)| s.body().contains(p)).map(|(id, _)| id.clone())
    }
}

#[test]
fn a_value_is_below_the_name_beside_a_part_and_after_it_above_one() {
    for angle in [0, 90, 180, 270] {
        let g = serde_json::json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","LED1":"LED"},
            "layout":{"uno":[0,0],"R1":[400,40],"LED1":[700,40]},"rotations":{"R1":angle,"LED1":angle},"wires":[]});
        let canvas = super::Canvas::load(&g).unwrap();
        let part = &canvas.diagram.parts["R1"];
        assert!(part.label.contains_rect(part.name) && part.label.contains_rect(part.value));
        assert!(!part.name.shrink(0.1).intersects(part.value));
        if angle % 180 == 0 {
            assert_eq!(part.name.top(), part.value.top());
        } else {
            assert_eq!(part.name.bottom(), part.value.top());
            assert_eq!(part.value.top(), part.mid.y);
            let edges = |r: Rect| if angle == 90 { r.left() } else { r.right() };
            assert_eq!(edges(part.name), edges(part.value));
            assert_eq!(angle == 90, part.name.left() > part.mid.x);
            assert!(part.names().all(|name| !name.intersects(part.label)));
            assert_eq!(canvas.diagram.parts["LED1"].name.center().y, part.mid.y, "one line is in the middle");
        }
    }
}

#[test]
fn rgb_reference() {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::Canvas::load(&graph).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}

    // Compact Uno in fixtures/multi.json, successive elbow coordinates along alternating axes.
    // Symbols replace the wires without a path.
    let expected: &[Option<&[f32]>] = &[
        Some(&[48., 108., 174., 420.]),
        Some(&[48., 108., 174., 100.]),
        None,
        None,
        Some(&[157., 120.]),
        Some(&[]),
        None,
        Some(&[48., 234.5, 191., 160.]),
        None,
        Some(&[610., 248., 448., 220.]),
        None,
        None,
        Some(&[440.5, 120.]),
        Some(&[]),
        Some(&[552., 108., 420.5, 100.]),
        Some(&[208., 140.]),
        None,
    ];
    assert_eq!(canvas.routes.paths.len(), expected.len());
    for (i, steps) in expected.iter().enumerate() {
        let [a, b] = &canvas.diagram.wires[i];
        let Some(steps) = steps else {
            assert!(canvas.routes.paths[i].is_empty(), "{a} to {b}");
            continue;
        };
        let mut at = canvas.diagram.pins[a].0;
        let mut points = vec![at];
        for (k, &v) in steps.iter().enumerate() {
            at[k % 2] = v;
            points.push(at);
        }
        points.push(canvas.diagram.pins[b].0);
        assert_eq!(canvas.routes.paths[i], points, "{a} to {b}");
    }
    assert_eq!(canvas.routes.branches, [("a.A".to_owned(), pos2(174., 108.))]);
}

#[test]
fn rgb_crossings_are_straight_and_clear_of_bends() {
    use crate::canvas::route::PITCH;
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::Canvas::load(&graph).unwrap();
    let d = &canvas.diagram;
    let routes = &mut canvas.routes;
    while routes.advance(d) {}

    let mut crossings = BTreeSet::new();
    for (i, pair) in d.wires.iter().enumerate() {
        for j in 0..i {
            if pair.iter().any(|pin| d.wires[j].contains(pin)) {
                continue;
            }
            let mut count = 0;
            for a in routes.paths[i].windows(2) {
                for b in routes.paths[j].windows(2) {
                    let first = Rect::from_two_pos(a[0], a[1]);
                    let second = Rect::from_two_pos(b[0], b[1]);
                    if first.intersects(second) {
                        assert_ne!(first.width() == 0., second.width() == 0.);
                        let at = first.intersect(second).min;
                        for point in a.iter().chain(b) {
                            assert!(point.distance(at) >= PITCH, "{pair:?} and {:?} at {at:?}", d.wires[j]);
                        }
                        assert!(routes.branches.iter().all(|(_, p)| p.distance(at) >= PITCH));
                        crossings.insert((at.x.to_bits(), at.y.to_bits()));
                        count += 1;
                    }
                }
            }
            assert!(count <= 1, "{pair:?} and {:?} cross twice", d.wires[j]);
        }
    }
    assert_eq!(crossings.len(), 4);
}

#[test]
fn moving_the_whole_design_and_adding_a_clear_part_preserve_routes() {
    let mut graph = crate::project::Project::new("RGB").graph.unwrap();
    let mut canvas = super::Canvas::load(&graph).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}
    let before = canvas.routes.paths.clone();
    canvas.execute(&mut graph, super::Command::SelectAll);
    let start = canvas.diagram.parts["r1"].mid;
    canvas.free = true;
    canvas.gesture = Some(super::Gesture::Move { start, anchor: start, turns: 0 });
    let shift = vec2(-13., 21.);
    canvas.drag(&mut graph, start + shift, false);
    canvas.drag(&mut graph, start + shift, true);
    let mut next = graph.clone();
    canvas.add(&mut next, "Capacitor", None, vec2(1400., 890.), 0);
    canvas.apply(&mut graph, &next, true).unwrap();
    assert!(!canvas.routes.advance(&canvas.diagram), "nothing is laid again");
    for (i, path) in before.iter().enumerate() {
        let translated: Vec<_> = path.iter().map(|&p| p + shift).collect();
        assert_eq!(canvas.routes.paths[i], translated);
    }
}

#[test]
fn board_pin_targets_are_distinct_and_inside_the_rotated_board() {
    let mut g = crate::project::Project::new("Circuit").graph.unwrap();
    for (id, count) in [
        ("uno", 20),
        ("nano168", 20),
        ("mega2560", 70),
        ("micro", 24),
        ("esp32", 35),
        ("esp32s2", 43),
        ("esp32s3", 45),
        ("esp32c3", 22),
        ("esp32c6", 31),
        ("xiao-s3", 11),
        ("nano-esp32", 22),
        ("nodemcu", 11),
        ("esp8266", 11),
    ] {
        g.as_object_mut().unwrap().remove("board_slots");
        g["parts"]["uno"] = serde_json::json!(embedded_lab::desktop::wiring_kind(id));
        // Explicitly expose every GPIO, including digital aliases, for this dense layout test.
        let prefix = embedded_lab::desktop::family(id).unwrap().pin_prefix();
        let mut map = super::board::Slots::new();
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(&g).unwrap()).unwrap();
        for (i, label) in info["pins"]["uno"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with(prefix))
            .enumerate()
        {
            map.insert(label.into(), (1 + i / 2) as i8 * if i % 2 == 0 { 1 } else { -1 });
        }
        g["board_slots"] = serde_json::json!(map);
        for angle in [0, 90, 180, 270] {
            g["rotations"] = serde_json::json!({"uno":angle});
            let canvas = super::Canvas::load(&g).unwrap();
            let diagram = &canvas.diagram;
            let prefix = format!("uno.{prefix}");
            let names: Vec<_> = diagram.pins.keys().filter(|name| name.starts_with(&prefix)).cloned().collect();
            assert_eq!(names.len(), count);
            for name in names {
                let pt = diagram.pins[&name].0;
                assert!(diagram.parts["uno"].bounds.contains(pt));
                assert_eq!(diagram.hit(pt), Some(name));
            }
        }
    }
}

#[test]
fn drag_preview_keeps_unaffected_wires_and_tracks_crossings() {
    let g = serde_json::json!({"version":2,
        "parts":{"uno":"Uno Rev3","r1":"Resistor","a":"LED","r2":"Resistor","b":"LED"},
        "layout":{"uno":[0,0],"r1":[300,-120],"a":[460,-120],"r2":[300,120],"b":[460,120]},
        "wires":[["uno.D2","r1.1"],["r1.2","a.A"],["a.K","uno.GND"],["uno.D3","r2.1"],["r2.2","b.A"],["b.K","uno.GND"]]});
    let mut canvas = super::Canvas::load(&g).unwrap();
    while canvas.routes.advance(&canvas.diagram) {}
    assert_eq!(canvas.routes.crosses.len(), canvas.diagram.wires.len());
    assert!(canvas.routes.crosses.iter().all(|&c| !c), "parallel non-crossing wires need no crossing halo");

    let untouched = canvas.diagram.wires.iter().position(|w| w.contains(&"r2.2".into())).unwrap();
    let before = canvas.routes.paths[untouched].clone();
    let mut moved_g = g.clone();
    moved_g["layout"]["r1"] = serde_json::json!([340, -120]);
    let next_d = canvas.diagram.moved(&moved_g, &canvas.info, &BTreeSet::from(["r1".into()]));
    let mut preview = canvas.routes.next(&canvas.diagram, &next_d, true);
    assert_eq!(preview.paths[untouched], before, "unaffected wire stays routed immediately");
    while preview.advance(&next_d) {}
    assert_eq!(preview.paths[untouched], before);
    let moved_wire = next_d.wires.iter().position(|w| w.contains(&"r1.1".into())).unwrap();
    let [a, b] = &next_d.wires[moved_wire];
    assert_eq!(
        (preview.paths[moved_wire].first().copied(), preview.paths[moved_wire].last().copied()),
        (Some(next_d.pins[a].0), Some(next_d.pins[b].0))
    );
    assert!(preview.is_preview());

    // Dropping a dragged part keeps what the preview showed.
    let mut g_drop = g.clone();
    let start = canvas.diagram.parts["r1"].mid;
    canvas.gesture = Some(super::Gesture::Move { start, anchor: start, turns: 0 });
    canvas.select(super::Selection::from(["r1".into()]));
    canvas.drag(&mut g_drop, start + vec2(40., 0.), false);
    let super::apart::Preview { diagram: d, routes: preview, .. } = canvas.preview.as_mut().unwrap();
    assert!(preview.is_preview());
    while preview.advance(d) {}
    let shown = preview.paths.clone();
    canvas.drag(&mut g_drop, start + vec2(40., 0.), true);
    assert!(canvas.preview.is_none());
    assert!(!canvas.routes.is_preview());
    assert_eq!(canvas.routes.paths, shown, "never blank");
    while canvas.routes.advance(&canvas.diagram) {}
    assert_eq!(canvas.routes.paths, shown);
}
