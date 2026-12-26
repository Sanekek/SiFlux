//! How readable the routed wires are, on many different circuits.
use super::super::{
    Canvas,
    geometry::{Diagram, Part},
};
use super::{PITCH, Routes};
use eframe::egui::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

/// A repeatable sequence of numbers.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
}

/// How the parts of a circuit stand.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Placing {
    /// Each function is a tidy group, and the groups are in rows beside the board.
    Tidy,
    /// The groups are tidy, but stand all around the board and are turned as it comes.
    Around,
    /// Every part stands anywhere.
    Loose,
}

#[derive(Default)]
struct Plan {
    parts: Vec<(String, &'static str)>,
    wires: Vec<[String; 2]>,
    /// Parts of one function with their places in it.
    groups: Vec<Vec<(usize, Vec2, u64)>>,
    digital: usize,
    analog: usize,
}

impl Plan {
    fn pin(&mut self) -> String {
        // D0 and D1 belong to the serial port, and D13 to the LED on the board.
        self.digital += 1;
        format!("uno.D{}", 1 + self.digital)
    }

    fn adc(&mut self) -> String {
        self.analog += 1;
        format!("uno.A{}", self.analog - 1)
    }

    fn full(&self, digital: usize, analog: usize) -> bool {
        self.digital + digital > 11 || self.analog + analog > 4
    }

    fn part(&mut self, kind: &'static str, at: (f32, f32), angle: u64) -> String {
        let id = format!("{}{}", kind.chars().next().unwrap(), self.parts.len() + 1);
        self.groups.last_mut().unwrap().push((self.parts.len(), at.into(), angle));
        self.parts.push((id.clone(), kind));
        id
    }

    fn wire(&mut self, a: impl Into<String>, b: impl Into<String>) {
        self.wires.push([a.into(), b.into()]);
    }

    /// One function of a usual project.
    fn add(&mut self, kind: usize) -> bool {
        let need =
            [(1, 0), (1, 0), (1, 0), (0, 1), (0, 1), (3, 0), (1, 0), (2, 0), (1, 0), (1, 0), (1, 0), (0, 1)];
        let (digital, analog) = need[kind % need.len()];
        if self.full(digital, analog) {
            return false;
        }
        self.groups.push(vec![]);
        match kind % need.len() {
            0 => {
                let (r, d, pin) =
                    (self.part("Resistor", (0., 0.), 0), self.part("LED", (140., 0.), 0), self.pin());
                self.wire(pin, format!("{r}.1"));
                self.wire(format!("{r}.2"), format!("{d}.A"));
                self.wire(format!("{d}.K"), "uno.GND");
            }
            1 => {
                let (b, pin) = (self.part("Pushbutton", (0., 0.), 0), self.pin());
                self.wire(pin, format!("{b}.A"));
                self.wire(format!("{b}.B"), "uno.GND");
            }
            2 => {
                let (b, r) = (self.part("Pushbutton", (0., 0.), 0), self.part("Resistor", (120., 60.), 90));
                let pin = self.pin();
                self.wire("uno.5V", format!("{b}.A"));
                self.wire(format!("{b}.B"), format!("{r}.1"));
                self.wire(format!("{r}.2"), "uno.GND");
                self.wire(pin, format!("{b}.B"));
            }
            3 => {
                let (p, pin) = (self.part("Potentiometer", (0., 0.), 0), self.adc());
                self.wire("uno.5V", format!("{p}.1"));
                self.wire(pin, format!("{p}.W"));
                self.wire(format!("{p}.2"), "uno.GND");
            }
            4 => {
                let (l, r) = (self.part("Photoresistor", (0., 0.), 90), self.part("Resistor", (0., 150.), 90));
                let (c, pin) = (self.part("Capacitor", (130., 150.), 90), self.adc());
                self.wire("uno.5V", format!("{l}.1"));
                self.wire(format!("{l}.2"), format!("{r}.1"));
                self.wire(format!("{r}.2"), "uno.GND");
                self.wire(format!("{l}.2"), format!("{c}.1"));
                self.wire(format!("{c}.2"), "uno.GND");
                self.wire(pin, format!("{l}.2"));
            }
            5 => {
                let led = self.part("RGB LED", (170., 50.), 0);
                for (i, color) in ["R", "G", "B"].into_iter().enumerate() {
                    let (r, pin) = (self.part("Resistor", (0., 50. * i as f32), 0), self.pin());
                    self.wire(pin, format!("{r}.1"));
                    self.wire(format!("{r}.2"), format!("{led}.{color}"));
                }
                self.wire(format!("{led}.K"), "uno.GND");
            }
            6 => {
                let (s, pin) = (self.part("Servo", (0., 0.), 0), self.pin());
                self.supply(&s);
                self.wire(format!("{s}.SIG"), pin);
            }
            7 => {
                let (s, trig, echo) = (self.part("Distance sensor", (0., 0.), 0), self.pin(), self.pin());
                self.supply(&s);
                self.wire(format!("{s}.TRIG"), trig);
                self.wire(format!("{s}.ECHO"), echo);
            }
            8 => {
                let (r, pin) = (self.part("Relay", (0., 0.), 0), self.pin());
                let (m, b) = (self.part("DC motor", (190., -10.), 90), self.part("Battery", (190., 130.), 90));
                let d = self.part("Diode", (340., -10.), 270);
                self.supply(&r);
                self.wire(format!("{r}.IN"), pin);
                self.wire(format!("{r}.NO"), format!("{m}.+"));
                self.wire(format!("{m}.+"), format!("{d}.K"));
                self.wire(format!("{m}.-"), format!("{d}.A"));
                self.wire(format!("{m}.-"), format!("{b}.-"));
                self.wire(format!("{b}.+"), format!("{r}.COM"));
            }
            9 => {
                let (b, pin) = (self.part("Buzzer", (0., 0.), 0), self.pin());
                self.wire(pin, format!("{b}.+"));
                self.wire(format!("{b}.-"), "uno.GND");
            }
            10 => {
                let (s, pin) = (self.part("Motion sensor", (0., 0.), 0), self.pin());
                self.supply(&s);
                self.wire(format!("{s}.OUT"), pin);
            }
            _ => {
                let (t, r) = (self.part("Resistor", (0., 0.), 90), self.part("Thermistor", (0., 150.), 90));
                let pin = self.adc();
                self.wire("uno.5V", format!("{t}.1"));
                self.wire(format!("{t}.2"), format!("{r}.1"));
                self.wire(pin, format!("{r}.1"));
                self.wire(format!("{r}.2"), "uno.GND");
            }
        }
        true
    }

    fn supply(&mut self, id: &str) {
        self.wire(format!("{id}.VCC"), "uno.5V");
        self.wire(format!("{id}.GND"), "uno.GND");
    }

    /// Displays on one I2C bus.
    fn bus(&mut self, displays: &[&'static str]) {
        self.groups.push(vec![]);
        for (i, kind) in displays.iter().enumerate() {
            let id = self.part(kind, (0., 330. * i as f32), 0);
            self.supply(&id);
            self.wire(format!("{id}.SDA"), "uno.A4");
            self.wire(format!("{id}.SCL"), "uno.A5");
        }
    }

    /// Buttons in a square whose rows and columns share pins.
    fn keypad(&mut self, side: usize) {
        self.groups.push(vec![]);
        let rows: Vec<_> = (0..side).map(|_| self.pin()).collect();
        let columns: Vec<_> = (0..side).map(|_| self.pin()).collect();
        for (r, row) in rows.iter().enumerate() {
            for (c, column) in columns.iter().enumerate() {
                let b = self.part("Pushbutton", (c as f32 * 150., r as f32 * 110.), 0);
                self.wire(row.clone(), format!("{b}.A"));
                self.wire(column.clone(), format!("{b}.B"));
            }
        }
    }

    fn graph(&self, placing: Placing, random: &mut Random) -> Value {
        // The room that each part needs around its middle, with its caption.
        let offset = |kind: &str| Vec2::from(embedded_lab::desktop::part_offset(kind).map(|v| v as f32));
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"rotations":{},"wires":self.wires});
        let mut angles = vec![0; self.parts.len()];
        for group in &self.groups {
            for &(i, _, angle) in group {
                angles[i] = if placing == Placing::Loose { 90 * random.below(4) as u64 } else { angle };
            }
        }
        let put = |g: &mut Value, i: usize, mid: Vec2| {
            let (id, kind) = &self.parts[i];
            let at = ((mid - offset(kind)) / 10.).round() * 10.;
            g["parts"][id] = json!(kind);
            g["layout"][id] = json!([at.x as i32, at.y as i32]);
            if angles[i] != 0 {
                g["rotations"][id] = json!(angles[i]);
            }
        };
        for i in 0..self.parts.len() {
            put(&mut g, i, vec2(-3500. + 500. * (i % 14) as f32, 1000. + 500. * (i / 14) as f32));
        }
        let c = Canvas::load(&g).unwrap();
        let area = |id: &str| {
            let part = &c.diagram.parts[id];
            let marks = part.pins.iter().filter_map(|(pin, _)| c.diagram.marks.get(pin)).map(|mark| mark.area);
            marks.fold(part.body(), Rect::union).translate(-part.mid.to_vec2())
        };
        let board = {
            let part = &c.diagram.parts["uno"];
            part.bounds.expand(40.)
        };
        let mut taken = vec![board];
        let groups: Vec<Vec<_>> = if placing == Placing::Loose {
            self.groups.iter().flatten().map(|&(i, _, _)| vec![(i, Vec2::ZERO)]).collect()
        } else {
            self.groups.iter().map(|group| group.iter().map(|&(i, at, _)| (i, at)).collect()).collect()
        };
        let wide = 260. * (groups.len() as f32).sqrt();
        let (mut x, mut y, mut bottom) = (board.right() + 80., board.top() - 100., 0_f32);
        for group in groups {
            let room =
                group.iter().fold(Rect::NOTHING, |r, &(i, at)| r.union(area(&self.parts[i].0).translate(at)));
            let shift = if placing == Placing::Tidy {
                if x + room.width() > board.right() + 80. + 2.4 * wide {
                    (x, y) = (board.right() + 80., bottom + 50.);
                }
                let shift = vec2(x, y) - room.min.to_vec2();
                x += room.width() + 60.;
                bottom = bottom.max(y + room.height());
                shift
            } else {
                let mut spread = if placing == Placing::Loose { wide * 0.7 } else { wide };
                loop {
                    let mut any = |n: f32| (random.below(2 * n as usize) as f32 - n) / 10.;
                    let shift = board.center().to_vec2() + vec2(any(spread * 1.5), any(spread)).round() * 10.;
                    let r = room.translate(shift).expand(18.);
                    if taken.iter().all(|other| !other.intersects(r)) {
                        break shift;
                    }
                    spread *= 1.02;
                }
            };
            taken.push(room.translate(shift));
            for (i, at) in group {
                put(&mut g, i, at + shift);
            }
        }
        g
    }
}

/// Usual circuits from a few parts to a hundred, each with its name. Another seed makes other ones.
pub fn circuits(other: u64) -> Vec<(String, Value)> {
    let mut all = vec![];
    for (name, text) in [
        ("multi", include_str!("../../../../fixtures/multi.json")),
        ("analog", include_str!("../../../../fixtures/analog.json")),
        ("two-buttons", include_str!("../../../../fixtures/gpio-two-buttons.json")),
        ("lcd", include_str!("../../../../fixtures/lcd.json")),
        ("oled", include_str!("../../../../fixtures/oled.json")),
        ("matrix", include_str!("../../../../fixtures/matrix.json")),
    ] {
        let g: Value = serde_json::from_str(text).unwrap();
        all.push((name.to_owned(), g.get("graph").cloned().unwrap_or(g)));
    }
    let mut add = |name: &str, plan: &dyn Fn(&mut Plan, &mut Random), seed: u64| {
        for placing in [Placing::Tidy, Placing::Around, Placing::Loose] {
            let (mut made, mut random) = (Plan::default(), Random(seed + other));
            plan(&mut made, &mut random);
            all.push((format!("{name}-{placing:?}").to_lowercase(), made.graph(placing, &mut random)));
        }
    };
    let some = |kinds: &'static [usize]| {
        move |plan: &mut Plan, _: &mut Random| kinds.iter().for_each(|&kind| assert!(plan.add(kind)))
    };
    add("leds", &some(&[0; 6]), 1);
    add("buttons", &some(&[2, 2, 2, 1, 0, 0]), 2);
    add("sensors", &some(&[4, 3, 11, 7, 10]), 3);
    add("robot", &some(&[8, 6, 7, 5]), 4);
    add("keypad", &|plan, _| plan.keypad(4), 5);
    add(
        "bus",
        &|plan, _| {
            plan.bus(&["OLED display", "LCD display"]);
            [2, 4, 9].into_iter().for_each(|kind| _ = plan.add(kind));
        },
        6,
    );
    for (seed, count) in [(7, 5), (8, 8), (9, 11), (10, 30)] {
        add(
            &format!("mixed{seed}"),
            &move |plan: &mut Plan, random: &mut Random| {
                let mut made = 0;
                for _ in 0..200 {
                    made += usize::from(plan.add(random.below(12)));
                    if made == count {
                        break;
                    }
                    // More than a board has pins for: the next ones share them, as on a shield with many LEDs.
                    if count > 11 && plan.full(3, 1) {
                        (plan.digital, plan.analog) = (0, 0);
                    }
                }
            },
            seed,
        );
    }
    all
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Score {
    /// Places where different nets cross.
    pub crossings: usize,
    /// Places where different nets touch, overlap or turn on each other, so they look connected.
    pub touches: usize,
    /// Wires on a part or its caption.
    pub covered: usize,
    pub bends: usize,
    pub dots: usize,
    pub length: f32,
    /// Length beside another net with less than a lane between.
    pub tight: f32,
    /// Wires that are longer than half more than they need to be.
    pub detours: usize,
    /// Pairs of parts that are on each other or on a caption. That is up to whoever places them, so it is not in
    /// the total.
    pub stacked: usize,
}

impl Score {
    /// In pixels of wire: what the reader pays.
    pub fn total(&self) -> f32 {
        self.length
            + 90. * self.crossings as f32
            + 25. * self.bends as f32
            + 1000. * (self.touches + self.covered) as f32
            + self.tight
            + 100. * self.detours as f32
    }
}

/// The lines of each net without repeats: axis, lane and the stretches on it.
fn lines(d: &Diagram, routes: &Routes) -> Vec<Vec<(usize, f32, f32, f32)>> {
    let mut nets = BTreeMap::<usize, BTreeMap<(usize, u32), Vec<(f32, f32)>>>::new();
    for (pair, path) in d.wires.iter().zip(&routes.paths) {
        let net = nets.entry(d.pin_net[&pair[0]]).or_default();
        for s in path.windows(2) {
            let axis = usize::from(s[0].x == s[1].x);
            assert_eq!(s[0][1 - axis], s[1][1 - axis], "{pair:?} is straight");
            let run = (s[0][axis].min(s[1][axis]), s[0][axis].max(s[1][axis]));
            net.entry((axis, (s[0][1 - axis] + 0.).to_bits())).or_default().push(run);
        }
    }
    nets.into_values()
        .map(|net| {
            let mut all = vec![];
            for ((axis, lane), mut runs) in net {
                runs.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut last: Option<(f32, f32)> = None;
                for run in runs {
                    match &mut last {
                        Some(last) if run.0 <= last.1 => last.1 = last.1.max(run.1),
                        _ => {
                            all.extend(last.map(|(a, b)| (axis, f32::from_bits(lane), a, b)));
                            last = Some(run);
                        }
                    }
                }
                all.extend(last.map(|(a, b)| (axis, f32::from_bits(lane), a, b)));
            }
            all
        })
        .collect()
}

pub fn score(d: &Diagram, routes: &Routes) -> Score {
    let mut s = Score::default();
    let nets = lines(d, routes);
    for (i, net) in nets.iter().enumerate() {
        s.length += net.iter().map(|(_, _, a, b)| b - a).sum::<f32>();
        for other in &nets[..i] {
            for &(axis, lane, from, to) in net {
                for &(axis2, lane2, from2, to2) in other {
                    if axis != axis2 {
                        // How far the crossing is from the nearest end.
                        let room = (lane2 - from).min(to - lane2).min(lane - from2).min(to2 - lane);
                        if room > -3. {
                            *(if room < 3. { &mut s.touches } else { &mut s.crossings }) += 1;
                        }
                    } else {
                        let along = to.min(to2) - from.max(from2);
                        let gap = (lane - lane2).abs();
                        if along > -3. && gap < 3. {
                            s.touches += 1;
                        } else if along > 0. && gap < PITCH - 1. {
                            s.tight += along;
                        }
                    }
                }
            }
        }
    }
    let mut bends = BTreeSet::new();
    for (pair, path) in d.wires.iter().zip(&routes.paths) {
        bends.extend(
            path.iter().skip(1).rev().skip(1).map(|at| (d.pin_net[&pair[0]], at.x.to_bits(), at.y.to_bits())),
        );
        let length: f32 = path.windows(2).map(|s| s[0].distance(s[1])).sum();
        let gap = (d.pins[&pair[0]].0 - d.pins[&pair[1]].0).abs();
        s.detours += usize::from(length > 1.5 * (gap.x + gap.y) + 80.);
        for part in d.parts.values().filter(|part| part.pins.len() > 1) {
            let own = part.pins.iter().any(|(pin, _)| pair.contains(pin));
            for s2 in path.windows(2) {
                let run = Rect::from_two_pos(s2[0], s2[1]);
                // A wire leaves its own part from the edge of it.
                let body = part.bounds.shrink(if own { 3. } else { 0. });
                s.covered +=
                    usize::from(run.intersects(body) || part.label.is_positive() && run.intersects(part.label));
            }
        }
    }
    let parts: Vec<_> = d.parts.values().collect();
    let on = |a: &Part, b: &Part| {
        let of = |part: &Part| [part.bounds, part.label].map(|r| r.shrink(1.));
        of(a).iter().any(|r| of(b).iter().any(|other| r.is_positive() && r.intersects(*other)))
    };
    s.stacked = (0..parts.len()).map(|i| parts[..i].iter().filter(|part| on(parts[i], part)).count()).sum();
    s.bends = bends.len();
    s.dots = routes.branches.len();
    s
}

/// The circuit as the app draws it.
fn picture(canvas: &Canvas, z: f32, scale: f32) -> (usize, usize, Vec<u8>) {
    let area = canvas.diagram.area(&canvas.routes).expand(30.);
    let bounds = Rect::from_min_size(Pos2::ZERO, area.size() * z);
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    ctx.set_pixels_per_point(scale);
    let mut out = None;
    let mut fonts = TexturesDelta::default();
    for _ in 0..2 {
        let input = RawInput { screen_rect: Some(bounds), ..Default::default() };
        let full = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE.fill(super::super::PAPER)).show(ctx, |ui| {
                let view = super::super::paint::View { bounds, z, zero: (-area.min.to_vec2() * z).to_pos2() };
                canvas.render(ui.painter(), view, None, None, None);
            });
        });
        fonts.append(full.textures_delta.clone());
        out = Some(full);
    }
    let full = out.unwrap();
    let mut atlas = ColorImage::default();
    for (_, delta) in fonts.set {
        let ImageData::Color(part) = delta.image;
        match delta.pos {
            None => atlas = (*part).clone(),
            Some([x, y]) => {
                for row in 0..part.size[1] {
                    for col in 0..part.size[0] {
                        let at = (y + row) * atlas.size[0] + x + col;
                        atlas.pixels[at] = part.pixels[row * part.size[0] + col];
                    }
                }
            }
        }
    }
    let (w, h) = ((bounds.width() * scale) as usize, (bounds.height() * scale) as usize);
    let mut pixels = vec![[0_f32; 3]; w * h];
    let [aw, ah] = atlas.size;
    for prim in ctx.tessellate(full.shapes, scale) {
        let epaint::Primitive::Mesh(mesh) = prim.primitive else { continue };
        for tri in mesh.indices.chunks(3) {
            let v = [0, 1, 2].map(|k| mesh.vertices[tri[k] as usize]);
            let p = v.map(|v| v.pos.to_vec2() * scale);
            let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
            let whole = cross(p[1] - p[0], p[2] - p[0]);
            if whole == 0. {
                continue;
            }
            let lo = p[0].min(p[1]).min(p[2]).max(Vec2::ZERO);
            let hi = p[0].max(p[1]).max(p[2]);
            for y in lo.y as usize..(hi.y.ceil().max(0.) as usize).min(h) {
                for x in lo.x as usize..(hi.x.ceil().max(0.) as usize).min(w) {
                    let at = vec2(x as f32 + 0.5, y as f32 + 0.5);
                    let k = [
                        cross(p[2] - p[1], at - p[1]),
                        cross(p[0] - p[2], at - p[2]),
                        cross(p[1] - p[0], at - p[0]),
                    ]
                    .map(|k| k / whole);
                    // An edge between two triangles belongs to one of them.
                    let inside = (0..3).all(|i| {
                        let e = (p[(i + 2) % 3] - p[(i + 1) % 3]) * whole.signum();
                        k[i] > 0. || k[i] == 0. && (e.y < 0. || e.y == 0. && e.x > 0.)
                    });
                    if !inside {
                        continue;
                    }
                    let mix = |f: &dyn Fn(usize) -> f32| (0..3).map(|i| k[i] * f(i)).sum::<f32>();
                    let (u, t) = (mix(&|i| v[i].uv.x) * aw as f32 - 0.5, mix(&|i| v[i].uv.y) * ah as f32 - 0.5);
                    let texel = |x: f32, y: f32, c: usize| {
                        let at =
                            (y.clamp(0., ah as f32 - 1.) as usize) * aw + x.clamp(0., aw as f32 - 1.) as usize;
                        f32::from(atlas.pixels[at].to_array()[c]) / 255.
                    };
                    let (fu, ft) = (u - u.floor(), t - t.floor());
                    let sample = |c: usize| {
                        let row = |y: f32| texel(u.floor(), y, c) * (1. - fu) + texel(u.floor() + 1., y, c) * fu;
                        mix(&|i| f32::from(v[i].color.to_array()[c]) / 255.)
                            * (row(t.floor()) * (1. - ft) + row(t.floor() + 1.) * ft)
                    };
                    let alpha = sample(3);
                    for (c, out) in pixels[y * w + x].iter_mut().enumerate() {
                        *out = sample(c) + *out * (1. - alpha);
                    }
                }
            }
        }
    }
    (w, h, pixels.iter().flatten().map(|v| (v.clamp(0., 1.) * 255. + 0.5) as u8).collect())
}

/// Loads circuits on a few threads and gives them to `f`.
fn each<T: Send>(all: &[(String, Value)], f: impl Fn(&str, Canvas) -> T + Sync) -> BTreeMap<String, T> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some((name, g)) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = f(name, Canvas::load(g).unwrap());
                    results.lock().unwrap().insert(name.clone(), result);
                }
            });
        }
    });
    results.into_inner().unwrap()
}

/// Moves a part to the side: the diagram, the ways while it is dragged and those after the drop.
fn dragged(c: &Canvas, id: &str, by: Vec2) -> (Diagram, Routes, Routes) {
    let mut g = c.info["graph"].clone();
    for i in 0..2 {
        g["layout"][id][i] = json!(g["layout"][id][i].as_f64().unwrap() as f32 + by[i]);
    }
    let d = c.diagram.moved(&g, &c.info, &BTreeSet::from([id.to_owned()]));
    let mut draft = c.routes.next(&c.diagram, &d, true);
    while draft.advance(&d) {}
    let mut routes = draft.next(&d, &d, false);
    while routes.advance(&d) {}
    (d, draft, routes)
}

#[test]
fn wires_of_usual_circuits_are_easy_to_follow() {
    let mut all = circuits(0);
    all.retain(|(name, _)| !name.starts_with("mixed10"));
    let scores = each(&all, |_, mut c| {
        c.settle_routes();
        for (i, pair) in c.diagram.wires.iter().enumerate().filter(|(i, _)| !c.diagram.hidden.contains(i)) {
            let path = &c.routes.paths[i];
            assert_eq!([path[0], path[path.len() - 1]], [0, 1].map(|end| c.diagram.pins[&pair[end]].0));
        }
        score(&c.diagram, &c.routes)
    });
    let sum = |f: &dyn Fn(&Score) -> usize| scores.values().map(f).sum::<usize>();
    let [bad, crossings, bends] = [sum(&|s| s.touches + s.covered), sum(&|s| s.crossings), sum(&|s| s.bends)];
    assert_eq!(bad, 0, "wires that touch or cover something: {scores:?}");
    assert!(crossings <= 300 && bends <= 1150, "{crossings} crossings and {bends} bends");
}

#[test]
fn moving_a_part_leaves_the_other_wires_alone() {
    let mut all = circuits(0);
    all.retain(|(name, _)| ["multi", "buttons", "sensors", "robot", "mixed7"].iter().any(|n| name.contains(n)));
    let counts = each(&all, |name, mut c| {
        c.settle_routes();
        let parts: Vec<_> = c.diagram.parts.keys().filter(|id| *id != "uno").cloned().collect();
        let (mut others, mut changed) = (0, 0);
        for id in parts.iter().step_by(3) {
            let (d, draft, routes) = dragged(&c, id, vec2(10., 0.));
            let nets = d.joined();
            let own = |pin: &str| pin.starts_with(&format!("{id}."));
            let moved: BTreeSet<_> = nets.iter().filter(|(pin, _)| own(pin)).map(|(_, net)| net).collect();
            for (i, pair) in d.wires.iter().enumerate().filter(|(i, _)| !d.hidden.contains(i)) {
                let ends = [0, 1].map(|end| d.pins[&pair[end]].0);
                for path in [&draft.paths[i], &routes.paths[i]] {
                    assert_eq!([path[0], path[path.len() - 1]], ends, "{name} {id}");
                }
                if !moved.contains(&nets[pair[0].as_str()]) {
                    others += 1;
                    changed += usize::from(routes.paths[i] != c.routes.paths[i]);
                }
            }
        }
        (others, changed)
    });
    let (others, changed) = counts.values().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert!(others > 300 && changed * 50 < others, "{changed} of {others} other wires moved: {counts:?}");
}

/// Prints the score of every circuit, and how long its wires take in all and for a frame of a drag.
/// `SIFLUX_ONLY` picks circuits by parts of their names and `SIFLUX_SEED` makes other ones. `SIFLUX_ROUTES`
/// names a folder: more circuits come from its `in`, and if it has an `out`, a picture of each goes there.
#[test]
#[ignore = "benchmark: scores the wiring of many circuits"]
fn routing_report() {
    let folder = std::env::var_os("SIFLUX_ROUTES").map(std::path::PathBuf::from);
    let mut all = circuits(std::env::var("SIFLUX_SEED").map_or(0, |seed| seed.parse().unwrap()));
    if let Some(folder) = &folder {
        let mut files: Vec<_> = std::fs::read_dir(folder.join("in")).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        for file in files {
            let g: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            all.push((file.file_stem().unwrap().to_str().unwrap().into(), g.get("graph").cloned().unwrap_or(g)));
        }
    }
    if let Ok(only) = std::env::var("SIFLUX_ONLY") {
        all.retain(|(name, _)| only.split(',').any(|part| name.contains(part)));
    }
    let results = each(&all, |name, mut c| {
        let start = Instant::now();
        c.settle_routes();
        let all = start.elapsed().as_secs_f64() * 1000.;
        let mut frame = 0_f64;
        for id in c.diagram.parts.keys() {
            let start = Instant::now();
            let mut g = c.info["graph"].clone();
            g["layout"][id][0] = json!(g["layout"][id][0].as_f64().unwrap() + 10.);
            let d = c.diagram.moved(&g, &c.info, &BTreeSet::from([id.clone()]));
            c.routes.next(&c.diagram, &d, true).advance(&d);
            frame = frame.max(start.elapsed().as_secs_f64() * 1000.);
        }
        if let Some(out) = folder.as_ref().map(|folder| folder.join("out")).filter(|out| out.exists()) {
            let (w, h, pixels) = picture(&c, 1., 1.);
            let mut file = format!("P6 {w} {h} 255\n").into_bytes();
            file.extend(pixels);
            std::fs::write(out.join(format!("{name}.ppm")), file).unwrap();
        }
        (c.diagram.parts.len(), score(&c.diagram, &c.routes), all, frame)
    });
    println!("circuit parts total crossings touches covered bends dots length tight detours stacked ms frame");
    for (name, (parts, s, all, frame)) in results {
        println!(
            "{name} {parts} {:.0} {} {} {} {} {} {:.0} {:.0} {} {} {all:.1} {frame:.1}",
            s.total(),
            s.crossings,
            s.touches,
            s.covered,
            s.bends,
            s.dots,
            s.length,
            s.tight,
            s.detours,
            s.stacked
        );
    }
}
