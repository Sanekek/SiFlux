use super::*;
use embedded_lab::desktop::{Signal, display::Picture};

#[derive(Clone, Copy)]
pub(super) struct View {
    pub bounds: Rect,
    pub z: f32,
    pub zero: Pos2,
}
#[derive(Clone)]
struct GridTile {
    key: (u32, u32),
    texture: TextureHandle,
    period: f32,
}

/// Builds and caches a tiny repeating dot-grid texture for `(grid, scale)`.
/// Choosing a cell multiple whose physical pixel size minimizes relative rounding error, then using
/// `period = size / scale`, guarantees a strict 1:1 texel-to-physical-pixel ratio (never dropping
/// or doubling 1 px dots) while keeping grid alignment tight across the viewport using one quad.
fn grid_tile(ctx: &Context, grid: f32, scale: f32) -> (TextureId, f32) {
    let key = (grid.to_bits(), scale.to_bits());
    let id = Id::new("canvas-grid-tiles");
    let cached = ctx.data_mut(|d| {
        let tiles = d.get_temp_mut_or_default::<Vec<GridTile>>(id);
        let pos = tiles.iter().position(|tile| tile.key == key)?;
        let tile = tiles.remove(pos);
        let res = (tile.texture.id(), tile.period);
        tiles.push(tile);
        Some(res)
    });
    if let Some(hit) = cached {
        return hit;
    }
    let step = grid * scale;
    let max_cells = (512. / step).floor().clamp(1., 64.) as usize;
    let mut best = (1usize, f32::INFINITY);
    for cells in 1..=max_cells {
        let exact = cells as f32 * step;
        let rel = (exact - exact.round()).abs() / exact;
        if rel < best.1 {
            best = (cells, rel);
            if rel < 0.0005 {
                break;
            }
        }
    }
    let cells = best.0;
    let size = (cells as f32 * step).round().max(1.) as usize;
    let mut pixels = vec![Color32::TRANSPARENT; size * size];
    let dot = rgb(0x43464b);
    for cy in 0..cells {
        let py = ((cy as f32 * size as f32) / cells as f32).floor() as usize;
        let row = py.min(size - 1) * size;
        for cx in 0..cells {
            let px = ((cx as f32 * size as f32) / cells as f32).floor() as usize;
            pixels[row + px.min(size - 1)] = dot;
        }
    }
    let image = ColorImage::new([size, size], pixels);
    let options = TextureOptions {
        magnification: TextureFilter::Nearest,
        minification: TextureFilter::Nearest,
        wrap_mode: TextureWrapMode::Repeat,
        mipmap_mode: None,
    };
    let texture = ctx.load_texture(format!("canvas-grid-{}-{}", key.0, key.1), image, options);
    let period = size as f32 / scale;
    let tid = texture.id();
    ctx.data_mut(|d| {
        let tiles = d.get_temp_mut_or_default::<Vec<GridTile>>(id);
        if tiles.len() >= 4 {
            tiles.remove(0);
        }
        tiles.push(GridTile { key, texture, period });
    });
    (tid, period)
}

impl View {
    pub fn point(self, p: Pos2) -> Pos2 {
        self.zero + p.to_vec2() * self.z
    }
    pub fn local(self, p: Pos2) -> Pos2 {
        ((p - self.zero) / self.z).to_pos2()
    }
    pub fn rect(self, r: Rect) -> Rect {
        Rect::from_min_max(self.point(r.min), self.point(r.max))
    }
    /// Comes back for more of the wires. It says so if some are `missing`, not if they only get better.
    pub(super) fn routing(self, p: &Painter, note: Option<&str>) {
        if let Some(note) = note {
            text(p, self.bounds.right_top() + vec2(-10., 8.), Align2::RIGHT_TOP, note, 12., MUTED);
        }
        crate::theme::request_animation_frame(p.ctx());
    }
    pub(super) fn grid(self, p: &Painter) {
        let bounds = self.bounds;
        let center = self.zero;
        let z = self.z;
        p.rect_filled(bounds, 0., PAPER);
        let grid = GRID * z * (3. / (GRID * z)).ceil();
        let scale = p.ctx().pixels_per_point();
        if grid * scale <= 512. && bounds.is_finite() {
            let (texture, period) = grid_tile(p.ctx(), grid, scale);
            let origin = pos2((center.x * scale).floor() / scale, (center.y * scale).floor() / scale);
            let shift =
                vec2(((bounds.left() - origin.x) / period).floor(), ((bounds.top() - origin.y) / period).floor());
            let uv = Rect::from_min_max(
                pos2((bounds.left() - origin.x) / period - shift.x, (bounds.top() - origin.y) / period - shift.y),
                pos2(
                    (bounds.right() - origin.x) / period - shift.x,
                    (bounds.bottom() - origin.y) / period - shift.y,
                ),
            );
            p.image(texture, bounds, uv, Color32::WHITE);
            return;
        }
        // Fallback for extreme zoom or unbounded test rectangles.
        let mut dots = Mesh::default();
        let mut x = bounds.left() + (center.x - bounds.left()).rem_euclid(grid);
        while x < bounds.right() {
            let mut y = bounds.top() + (center.y - bounds.top()).rem_euclid(grid);
            while y < bounds.bottom() {
                let pixel = pos2((x * scale).floor() / scale, (y * scale).floor() / scale);
                dots.add_colored_rect(Rect::from_min_size(pixel, Vec2::splat(1. / scale)), rgb(0x43464b));
                y += grid;
            }
            x += grid;
        }
        p.add(dots);
    }
}
// The same priority resolves a preview and the net formed by joining its pins.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Net {
    Ground,
    Power,
    /// 3.3 V
    LowPower,
    Signal(usize),
}

impl Net {
    fn color(self) -> Color32 {
        match self {
            Self::Ground => rgb(0x70767d),
            Self::Power => rgb(0xff5050),
            Self::LowPower => rgb(0xc94444),
            Self::Signal(i) => {
                // Darker than parts and their texts, so those stand out.
                const PALETTE: [u32; 16] = [
                    0x5d88a6, 0xa7875a, 0x875c92, 0x4a7257, 0xa15e7c, 0x4c7478, 0x7e6348, 0x82906c, 0x6064a2,
                    0x8f904e, 0xa480a3, 0x5d915e, 0x60988b, 0x9e8a7a, 0x636687, 0x956464,
                ];
                if let Some(&color) = PALETTE.get(i) {
                    return rgb(color);
                }
                // Spread larger plans across the hue wheel, leaving red for power.
                let hue = (36 + 2 * (i * 53 % 137)) as f32 / 360.;
                let (saturation, value) = if i.is_multiple_of(2) { (0.57, 0.3) } else { (0.5, 0.25) };
                ecolor::Hsva::new(hue, saturation, value, 1.).into()
            }
        }
    }
}

/// The pins of each supply and each signal. A signal goes on behind a resistor or fuse, but never from one
/// board pin to another: what lies between two of them is a signal of its own.
fn signals(info: &Value) -> Vec<Vec<&str>> {
    let nets: Vec<Vec<&str>> = info["nets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|net| net.as_array().into_iter().flatten().filter_map(Value::as_str).collect())
        .collect();
    let supply: Vec<_> = nets.iter().map(|net| net.iter().any(|pin| WireColors::rail(pin).is_some())).collect();
    let at: BTreeMap<&str, usize> = nets
        .iter()
        .enumerate()
        .filter(|(i, _)| !supply[*i])
        .flat_map(|(i, net)| net.iter().map(move |&p| (p, i)))
        .collect();
    let mut links = vec![vec![]; nets.len()];
    for (id, part) in info["components"].as_object().into_iter().flatten() {
        if matches!(part["kind"].as_str(), Some("Resistor" | "Fuse"))
            && let (Some(&a), Some(&b)) = (at.get(&*format!("{id}.1")), at.get(&*format!("{id}.2")))
        {
            links[a].push(b);
            links[b].push(a);
        }
    }
    let board = |i: usize| !supply[i] && nets[i].iter().any(|pin| pin.starts_with("uno."));
    let mut owner: Vec<_> = (0..nets.len()).map(|i| (supply[i] || board(i)).then_some(i)).collect();
    let mut front: Vec<_> = (0..nets.len()).filter(|&i| board(i)).collect();
    loop {
        // All signals grow by one part at a time, so where two meet does not depend on their order.
        while !front.is_empty() {
            let mut reached = BTreeMap::<usize, BTreeSet<usize>>::new();
            for &from in &front {
                for &to in links[from].iter().filter(|&&to| owner[to].is_none()) {
                    reached.entry(to).or_default().extend(owner[from]);
                }
            }
            for (&net, from) in &reached {
                owner[net] = if from.len() == 1 { from.first().copied() } else { Some(net) };
            }
            front = reached.into_keys().collect();
        }
        // Then the ones that no board pin reaches.
        let Some(next) = owner.iter().position(Option::is_none) else { break };
        owner[next] = Some(next);
        front.push(next);
    }
    let mut groups = BTreeMap::<_, Vec<&str>>::new();
    for (net, owner) in nets.iter().zip(owner) {
        groups.entry(owner).or_default().extend(net);
    }
    groups.into_values().collect()
}

#[derive(Default)]
pub(super) struct WireColors {
    pins: BTreeMap<String, Net>,
    next: usize,
}

impl WireColors {
    pub(super) fn is_ground(&self, pin: &str) -> bool {
        self.pins.get(pin) == Some(&Net::Ground)
    }

    /// The color of the wires on a pin.
    pub(super) fn of(&self, pin: &str) -> Option<Color32> {
        self.pins.get(pin).copied().map(Net::color)
    }

    fn rail(pin: &str) -> Option<Net> {
        match pin {
            "uno.GND" => Some(Net::Ground),
            "uno.5V" => Some(Net::Power),
            "uno.3V3" => Some(Net::LowPower),
            _ => None,
        }
    }

    fn preview(&self, start: &str, end: Option<&str>) -> Color32 {
        std::iter::once(start)
            .chain(end)
            .filter_map(|pin| self.pins.get(pin).copied().or_else(|| Self::rail(pin)))
            .min()
            .unwrap_or(Net::Signal(self.next))
            .color()
    }

    pub(super) fn updated(&self, info: &Value) -> Self {
        let mut colors = Self::default();
        let mut used = BTreeSet::new();
        let mut fresh = Vec::new();
        // Reserve surviving signals first so a new wire cannot recolor unrelated nets.
        let mut signals = signals(info);
        // When a signal splits, the board pin that had its color keeps it.
        signals
            .sort_by_key(|pins| !pins.iter().any(|pin| pin.starts_with("uno.") && self.pins.contains_key(*pin)));
        for signal in signals {
            let pins = signal.into_iter();
            let previous = pins
                .clone()
                .filter_map(|pin| {
                    Self::rail(pin).or_else(|| self.pins.get(pin).copied().filter(|n| matches!(n, Net::Signal(_))))
                })
                .min();
            if let Some(n) = previous
                && (!matches!(n, Net::Signal(_)) || used.insert(n))
            {
                colors.pins.extend(pins.map(|p| (p.to_owned(), n)));
            } else {
                fresh.push(pins);
            }
        }
        let mut fresh = fresh.into_iter();
        for i in 0.. {
            if used.contains(&Net::Signal(i)) {
                continue;
            }
            let Some(pins) = fresh.next() else {
                colors.next = i;
                break;
            };
            colors.pins.extend(pins.map(|p| (p.to_owned(), Net::Signal(i))));
        }
        colors
    }
}

const HIGHLIGHT_HUE_SHIFT: f32 = 16.;
/// What the highlight mode takes from the light of all that is not connected.
const DARK: f32 = 0.86;
/// How much a part without a wire shows.
const LOOSE: f32 = 0.45;

/// A painter for things that are in the dark by this share.
pub(super) fn darker(p: &Painter, shade: f32) -> Painter {
    let mut p = p.clone();
    p.multiply_opacity(1. - DARK * shade);
    p
}

/// Draws the lit lines of one wire.
fn lit_lines(p: &Painter, lines: &[[Pos2; 2]], stroke: Stroke) {
    for line in lines {
        p.line_segment(*line, stroke);
    }
    // They meet with butt caps; fill the outer notch at turns.
    let ends = || {
        lines
            .iter()
            .filter(|[a, b]| a != b)
            .flat_map(|&[a, b]| [(a, (b - a).normalized()), (b, (a - b).normalized())])
    };
    for (i, (at, dir)) in ends().enumerate() {
        for (other, other_dir) in ends().take(i) {
            if at.distance(other) < 0.01 && dir.dot(other_dir) > -0.999 {
                p.rect_filled(Rect::from_center_size(at, Vec2::splat(stroke.width)), 0., stroke.color);
            }
        }
    }
}

fn shift_hue(color: Color32, degrees: f32) -> Color32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let (r, g, b) = (r as f32 / 255., g as f32 / 255., b as f32 / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.;
    if (max - min).abs() < f32::EPSILON {
        return color;
    }
    let d = max - min;
    let s = d / if l > 0.5 { 2. - max - min } else { max + min };
    let mut h = if max == r {
        (g - b) / d + if g < b { 6. } else { 0. }
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    h = (h / 6. + degrees / 360.).rem_euclid(1.);
    let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
    let p = 2. * l - q;
    let channel = |t: f32| {
        let t = t.rem_euclid(1.);
        if t < 1. / 6. {
            p + (q - p) * 6. * t
        } else if t < 0.5 {
            q
        } else if t < 2. / 3. {
            p + (q - p) * (2. / 3. - t) * 6.
        } else {
            p
        }
    };
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    Color32::from_rgba_unmultiplied(byte(channel(h + 1. / 3.)), byte(channel(h)), byte(channel(h - 1. / 3.)), a)
}

/// How a part looks: during a run, or as it starts one.
pub(super) fn symbol_state(info: &Value, id: &str, live: Option<Live>) -> symbol::State {
    let comp = &info["components"][id];
    let idle = symbol::State::idle(Some(&comp["value"]));
    let level = Level::of(comp);
    let Some(Live { sample, contacts, loads }) = live else {
        // A level at its usual start needs no mark.
        let saved = !info["graph"]["controls"][id].is_null();
        return symbol::State {
            lit: level.is_none() && control::start_position(comp) != 0,
            setting: level.filter(|_| saved).map(|level| level.share(level.start.into())),
            ..idle
        };
    };
    let panel = &info["interactive"];
    let position = contacts.adc.get(id).copied();
    let shines =
        |id: &str| loads.contains(id) || panel["outputs"][id].as_u64().is_some_and(|pin| driven_high(sample, pin));
    let input = &panel["inputs"][id];
    let lit = level.is_none() && position == Some(1000)
        || shines(id)
        || input["pin"].as_u64().is_some_and(|pin| contacts.closed(pin) != (input["reversed"] == true));
    let colors = if comp["kind"] == "RGB LED" {
        ["R", "G", "B"].map(|color| shines(&format!("{id}.{color}")))
    } else {
        [false; 3]
    };
    let setting = level.zip(position).map(|(level, position)| level.share(level.level(position)));
    let reading = contacts.readings.get(id);
    let lit = lit || reading.is_some_and(|reading| matches!(reading.signal, Signal::Good(_)));
    let degrees = reading.map_or(90., |reading| reading.degrees);
    let (mut modules, mut screen) = (vec![], None);
    match contacts.pictures.get(id) {
        Some(Picture::Matrix(picture)) => modules = picture.modules.clone(),
        Some(Picture::Oled(picture)) => {
            screen = Some(symbol::Screen::oled(Id::new(("screen", id)), picture));
        }
        Some(Picture::Lcd(picture)) => {
            screen = Some(symbol::Screen::lcd(Id::new(("screen", id)), picture));
        }
        None => (),
    }
    symbol::State { lit, setting, colors, degrees, modules, screen, ..idle }
}

/// Whether the symbol itself shows which pin is which, or both pins do the same.
fn explains_itself(kind: &str) -> bool {
    matches!(
        kind,
        "Resistor"
            | "Capacitor"
            | "Inductor"
            | "Photoresistor"
            | "Thermistor"
            | "Fuse"
            | "Pushbutton"
            | "Switch"
            | "Limit switch"
            | "Reed switch"
            | "Tilt switch"
            | "LED"
            | "Diode"
            | "Schottky diode"
            | "Zener diode"
    )
}

/// The place of a part that is selected or pointed at. Its name stays outside.
fn frame(part: &geometry::Part) -> Rect {
    Rect::from_min_max(part.bounds.min - vec2(7., 4.), part.bounds.max + vec2(7., 6.))
}

/// The light copy of a part at the pointer that lands `far` from there, or nowhere.
fn held_copy(p: &Painter, view: View, id: &str, part: &geometry::Part, far: Option<f32>) {
    // Close by, the part itself is enough.
    let opacity = far.map_or(0.95, |far| ((far - 30.) / 30.).clamp(0., 0.8));
    if opacity == 0. {
        return;
    }
    let mut p = p.clone();
    p.multiply_opacity(opacity);
    let (z, kind) = (view.z, part.kind.as_str());
    let (ink, edge) = if far.is_some() { (SELECTED_INK, SELECTED) } else { (review::REMOVED, review::REMOVED) };
    p.rect_stroke(
        view.rect(frame(part)),
        0.,
        Stroke::new(z.max(1.), edge.gamma_multiply(0.55)),
        StrokeKind::Middle,
    );
    if id == "uno" || symbol::display_bounds(kind, None).is_some() {
        // These would cover what is below them.
        let body =
            if id == "uno" { part.bounds.shrink2(rotate(vec2(18., 0.), part.angle).abs()) } else { part.bounds };
        p.rect_stroke(view.rect(body), 0., Stroke::new(1.6 * z, ink), StrokeKind::Middle);
    } else if kind != "Junction" {
        let state = symbol::State { ink, tint: ink, ..part.idle.to_state() };
        symbol::draw(&p, view.point(part.mid), kind, z, part.angle, state);
    }
    for (_, (at, _)) in &part.pins {
        p.circle_filled(view.point(*at), 3.6 * z, ink);
    }
}

impl Canvas {
    pub(super) fn render(
        &self,
        p: &Painter,
        view: View,
        pointer: Option<Pos2>,
        live: Option<Live>,
        overlay: Option<&review::Overlay>,
    ) -> Option<String> {
        let z = view.z;

        let (diagram, routes) = if let Some(shown) = &self.preview {
            (&shown.diagram, &shown.routes)
        } else {
            (&self.diagram, &self.routes)
        };
        let local_view = if view.bounds.is_finite() {
            Rect::from_min_max(view.local(view.bounds.min), view.local(view.bounds.max))
        } else {
            Rect::EVERYTHING
        };
        let hovered = pointer.and_then(|pt| diagram.hit(pt));
        let ghosts = overlay.is_some_and(|layer| layer.removed);
        let trace = &self.trace;
        let dimmed = (0.45 * trace.veil()).max(DARK * trace.shade());
        let dim = |color: Color32| color.lerp_to_gamma(PAPER, dimmed);
        let bright = |color: Color32| color.lerp_to_gamma(Color32::WHITE, 0.32);
        // From the dark to full light.
        let lit = |color: Color32, glow: f32| dim(color).lerp_to_gamma(bright(color), glow);
        // Below everything, so what is selected stays clear.
        let selecting = pointer.and_then(|pt| match self.gesture {
            Some(Gesture::Box { start, .. }) => Some(view.rect(Rect::from_two_pos(start, pt))),
            _ => None,
        });
        if let Some(area) = selecting {
            p.rect_filled(area, 0., SELECTED_FILL.gamma_multiply(0.25));
        }
        // Paint ordinary wires before highlights. The old layer only shows removals.
        for highlight in [false, true] {
            if ghosts && !highlight {
                continue;
            }
            for (index, (pair, path)) in diagram.wires.iter().zip(&routes.paths).enumerate() {
                let changed = overlay.is_some_and(|layer| layer.wires.contains(&index));
                let pending = self.pending.as_ref().is_some_and(|pin| pair.contains(pin));
                let marked = pending || changed;
                // A wire that lights up is below and above the others, so it can come up softly.
                if path.len() < 2 || marked && !highlight {
                    continue;
                }
                let lights = if highlight { trace.lights(pair, path) } else { vec![] };
                if highlight && !marked && lights.is_empty() {
                    continue;
                }
                if let Some(&wire_box) = routes.bounds.get(index)
                    && wire_box.is_finite()
                    && !local_view.intersects(wire_box.expand(12.))
                {
                    continue;
                }
                let points: Vec<_> = path.iter().map(|&pt| view.point(pt)).collect();
                let mut color = self.colors.pins[&pair[0]].color();
                let crosses = overlay.is_some() || routes.crosses.get(index).copied().unwrap_or(true);
                let gap = crate::canvas::route::CROSSING_GAP * z;
                if !highlight || marked {
                    if crosses {
                        p.add(Shape::line(points.clone(), Stroke::new(gap, PAPER)));
                    }
                    if ghosts {
                        p.add(Shape::line(points.clone(), Stroke::new(4.8 * z, review::REMOVED)));
                        p.add(Shape::line(points.clone(), Stroke::new(2. * z, PAPER)));
                        color = color.gamma_multiply(0.2);
                    } else if changed {
                        p.add(Shape::line(points.clone(), Stroke::new(4.8 * z, review::ADDED)));
                    } else if pending {
                        p.add(Shape::line(points.clone(), Stroke::new(4. * z, color.gamma_multiply(0.35))));
                    }
                    p.add(Shape::line(points, Stroke::new(2. * z, dim(color))));
                }
                for light in lights {
                    // It first comes up over the wires that it crosses, then the gaps beside it open.
                    let up = (light.glow * 4.).min(1.);
                    let open = ((light.glow - 0.25) * 2.).clamp(0., 1.);
                    let lines: Vec<_> = light.lines.iter().map(|line| line.map(|at| view.point(at))).collect();
                    if crosses && open > 0. {
                        lit_lines(p, &lines, Stroke::new(gap, PAPER.gamma_multiply(open)));
                    }
                    let color = lit(color, light.glow).gamma_multiply(up);
                    lit_lines(p, &lines, Stroke::new((2. + 1.2 * light.glow) * z, color));
                }
            }
        }
        let readable = z * p.ctx().pixels_per_point() >= 0.58;
        for (pin, mark) in &diagram.marks {
            if !local_view.intersects(mark.area.expand(24.)) {
                continue;
            }
            let changed = overlay.is_some_and(|layer| layer.supplies.contains(pin));
            if ghosts && !changed {
                continue;
            }
            let mut color = self.colors.pins[pin].color();
            if ghosts {
                mark.draw(p, view, Stroke::new(4.8 * z, review::REMOVED));
                mark.draw(p, view, Stroke::new(2. * z, PAPER));
                color = color.gamma_multiply(0.2);
            } else if changed {
                mark.draw(p, view, Stroke::new(4.8 * z, review::ADDED));
            } else if self.pending.as_ref() == Some(pin) {
                mark.draw(p, view, Stroke::new(4. * z, color.gamma_multiply(0.35)));
            }
            let glow = trace.glow(pin);
            let color = lit(color, glow);
            mark.draw(p, view, Stroke::new((2. + 1.2 * glow) * z, color));
            if readable {
                mark.draw_name(p, view, color);
            }
        }
        if !ghosts {
            let branch_view = local_view.expand(12.);
            for (pin, at) in &routes.branches {
                if !branch_view.contains(*at) {
                    continue;
                }
                let color = shift_hue(self.colors.pins[pin].color(), HIGHLIGHT_HUE_SHIFT);
                p.circle_filled(view.point(*at), 3.8 * z, lit(color, trace.glow_of_branch(pin, *at)));
            }
            if let Some(id) = self.pending.as_deref()
                && let Some(start) = diagram.pins.get(id)
                && let Some(end) = pointer
            {
                let to = hovered.as_ref().map_or(end, |id| diagram.pins[id].0);
                p.extend(Shape::dashed_line(
                    &[view.point(start.0), view.point(to)],
                    Stroke::new(1.5 * z, self.colors.preview(id, hovered.as_deref())),
                    6. * z,
                    3. * z,
                ));
            }
        }
        let mut parts = p.clone();
        if ghosts {
            parts.set_opacity(0.30);
        }
        let p = &parts;
        let pending_net = self.pending.as_deref().and_then(|pin| self.colors.pins.get(pin).copied());
        // One color can stand for more than one net.
        let joined: BTreeSet<_> = self
            .pending
            .iter()
            .flat_map(|pin| {
                self.info["nets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_array)
                    .find(|net| net.iter().any(|end| end == pin))
            })
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let pending_tint = self.pending.as_deref().map(|pin| {
            let base = pending_net.map(Net::color).unwrap_or_else(|| self.colors.preview(pin, None));
            shift_hue(base, HIGHLIGHT_HUE_SHIFT).lerp_to_gamma(Color32::WHITE, 0.32)
        });
        let bright_parts = p;
        let dim_text =
            |color: Color32, shade: f32| if shade > 0. { color.gamma_multiply(1. - DARK * shade) } else { color };
        let part_pad = if live.is_some() { 60_f32.max(20. / z) } else { 60. };
        // The part that is being placed stands where it lands.
        let aim = self.placement.as_ref().and_then(|new| Some((new.aim?, new.part.as_ref()?)));
        let placed = aim.and_then(|((_, landing), (id, _, part))| Some((id, tidy::shifted(part, landing?))));
        let chosen = |id: &String| live.is_none() && aim.is_none() && self.selected.contains(id);
        let copies = || {
            if let Some(shown) = &self.preview {
                let far = shown.landing.map(|landing| (landing - shown.motion.0).length());
                shown.held.iter().for_each(|(id, part)| held_copy(p, view, id, part, far));
            }
            if let Some(((at, landing), (id, _, part))) = aim
                && landing != Some(at)
            {
                let far = landing.map(|landing| (landing - at).length());
                held_copy(p, view, id, &tidy::shifted(part, at), far);
            }
        };
        // Selected parts are above all others, and copies between them.
        let (above, below): (Vec<_>, Vec<_>) = diagram.parts.iter().partition(|(id, _)| chosen(id));
        let above = above.into_iter().chain(placed.as_ref().map(|(id, part)| (*id, part)));
        let above = above.map(|(id, part)| Some((id, part, true)));
        let below = below.into_iter().map(|(id, part)| Some((id, part, false)));
        for item in below.chain([None]).chain(above) {
            let Some((id, part, selected)) = item else {
                copies();
                continue;
            };
            // On its way to another place.
            let gliding = (selected && self.glide.off != Vec2::ZERO).then(|| tidy::shifted(part, self.glide.off));
            let part = gliding.as_ref().unwrap_or(part);
            if !local_view.intersects(part.body().expand(part_pad)) {
                continue;
            }
            let pointed = self.pointed.as_ref() == Some(id);
            // How blue its lines and texts are.
            let blue = if selected {
                1.
            } else if pointed {
                0.5
            } else {
                0.
            };
            // Parts without any wire stay in the background until someone turns to them.
            let loose = id != "uno"
                && overlay.is_none()
                && !part
                    .pins
                    .iter()
                    .any(|(pin, _)| self.colors.pins.contains_key(pin) || self.pending.as_ref() == Some(pin));
            let faint = loose.then(|| {
                let mut p = bright_parts.clone();
                p.multiply_opacity(LOOSE + (1. - LOOSE) * blue);
                p
            });
            let bright_parts = faint.as_ref().unwrap_or(bright_parts);
            let part_shade = trace.shade_of(id);
            let part_painter = darker(bright_parts, part_shade);
            let p = &part_painter;
            if let Some(layer) = overlay {
                if let Some(&accent) = layer.parts.get(id) {
                    let pad = if ghosts { vec2(14., 11.) } else { vec2(10., 7.) };
                    let r = view.rect(part.body().expand2(pad));
                    if ghosts {
                        p.rect_filled(r, 4. * z, Color32::from_rgba_unmultiplied(175, 25, 42, 140));
                        p.extend(Shape::dashed_line(
                            &[r.min, r.right_top(), r.max, r.left_bottom(), r.min],
                            Stroke::new(2. * z, accent),
                            8. * z,
                            4. * z,
                        ));
                    } else {
                        p.rect(
                            r,
                            4. * z,
                            accent.gamma_multiply(0.06),
                            Stroke::new(2. * z, accent.gamma_multiply(0.4)),
                            StrokeKind::Middle,
                        );
                    }
                } else if ghosts {
                    continue;
                }
            }
            let kind = if part.kind.is_empty() {
                self.info["components"][id]["kind"].as_str().unwrap_or_default()
            } else {
                part.kind.as_str()
            };
            let mid = view.point(part.mid);
            let called = trace.called(id);
            if overlay.is_none() && kind != "Junction" && called > 0. {
                let r = view.rect(part.body().expand2(vec2(8., 6.)));
                let edge = Stroke::new(1.6 * z, TEAL.gamma_multiply(0.7 * called));
                p.rect(r, 4. * z, TEAL.gamma_multiply(0.1 * called), edge, StrokeKind::Middle);
            }
            let line = |color: Color32| color.lerp_to_gamma(SELECTED_SYMBOL, blue);
            let name_ink = NAME.lerp_to_gamma(SELECTED_INK, blue);
            let pin_ink = PIN.lerp_to_gamma(SELECTED_INK.lerp_to_gamma(PAPER, 0.22), blue);
            let detail_ink = DETAIL.lerp_to_gamma(SELECTED_INK.lerp_to_gamma(PAPER, 0.25), blue);
            if selected {
                let edge = Stroke::new((1.5 * z).max(1.5), SELECTED);
                let fill = SELECTED_FILL.gamma_multiply(0.4);
                p.rect(view.rect(frame(part)), 0., fill, edge, StrokeKind::Middle);
            } else if pointed {
                let edge = Stroke::new(z.max(1.), SELECTED.gamma_multiply(0.55));
                p.rect_stroke(view.rect(frame(part)), 0., edge, StrokeKind::Middle);
            }
            let mut state = if live.is_some() {
                symbol_state(&self.info, id, live)
            } else if !part.kind.is_empty() {
                part.idle.to_state()
            } else {
                symbol_state(&self.info, id, None)
            };
            let calculated = live.is_none() && overlay.is_none();
            if calculated
                && self.circuit.open
                && let Some(shown) = self.circuit.state(id, &self.info["components"][id])
            {
                state = symbol::State { tint: state.tint, grid: state.grid, ..shown };
            }
            state.ink = line(state.ink);
            let uno = id == "uno";
            let compact = uno && (diagram.compact || self.info["graph"]["version"] == 2);
            if compact {
                board::draw(p, view, part, kind, blue);
            } else if kind != "Junction" {
                symbol::draw(p, mid, if uno { "kit" } else { kind }, z, part.angle, state);
            }
            if calculated && self.circuit.open {
                for (area, name) in std::iter::once((part.body().expand2(vec2(9., 7.)), id))
                    .filter(|_| !uno && kind != "Junction")
                    .chain(part.pins.iter().filter(|_| uno).map(|(pin, (at, out))| {
                        // A board pin lies between its label and the start of its wire.
                        let label = pin.strip_prefix("uno.").unwrap_or(pin);
                        let name = diagram.pin_names.get(label).map(String::as_str).unwrap_or(label);
                        let small = if name == label { 0. } else { 0.5 + 0.7 * label.len() as f32 };
                        let reach = 56. + 4.2 * (name.len() as f32 + small);
                        let (label, end) = (*at - *out * reach.max(74.), *at + *out * 8.);
                        (
                            Rect::from_two_pos(label, end).expand2(vec2(1. - out.x.abs(), 1. - out.y.abs()) * 10.),
                            pin,
                        )
                    }))
                {
                    if let Some((color, focus)) = self.circuit.frame(name) {
                        let p = &if uno { darker(bright_parts, trace.shade_of_pin(name)) } else { p.clone() };
                        let edge = Stroke::new(if focus { 2. } else { 1.4 } * z, color);
                        p.rect(view.rect(area), 4. * z, color.gamma_multiply(0.07), edge, StrokeKind::Middle);
                    }
                }
            }
            if !uno && (readable || live.is_some() && z >= 0.43) {
                let font = FontId::monospace((14. * z).max(if live.is_some() { 10. } else { 0. }));
                let value = part.caption.strip_prefix(id.as_str()).filter(|_| readable).unwrap_or_default();
                let write = |middle: Pos2, words: &[(&str, Color32)]| {
                    let mut line = text::LayoutJob::default();
                    for (text, ink) in words {
                        let format = TextFormat::simple(font.clone(), dim_text(*ink, part_shade));
                        line.append(text, 0., format);
                    }
                    let galley = bright_parts.layout_job(line);
                    bright_parts.galley(view.point(middle) - galley.size() / 2., galley, name_ink);
                };
                if part.value.top() > part.name.top() {
                    write(part.name.center(), &[(id, name_ink)]);
                    if !value.is_empty() {
                        write(part.value.center(), &[(value.trim_start(), detail_ink)]);
                    }
                } else {
                    write(part.label.center(), &[(id, name_ink), (value, detail_ink)]);
                }
            }
            // Up close, all pins have their names.
            let named = if explains_itself(kind) { ((z - 1.4) * 5.).clamp(0., 1.) } else { 1. };
            for (name, (at, out)) in &part.pins {
                // The pins of the board show which of them are meant.
                let pin_shade = if uno { part_shade.max(trace.shade_of_pin(name)) } else { part_shade };
                let pin_painter = uno.then(|| darker(bright_parts, pin_shade));
                let p = pin_painter.as_ref().unwrap_or(&part_painter);
                let pt = view.point(*at);
                let chosen = self.pending.as_ref() == Some(name);
                let connected = !chosen && joined.contains(name.as_str());
                let added = compact && self.pin_accent.as_ref().is_some_and(|(pin, _)| pin == name);
                let color = if kind == "Junction"
                    && !ghosts
                    && let Some(net) = self.colors.pins.get(name)
                {
                    net.color()
                } else {
                    line(rgb(0xd3d6da))
                };
                if uno {
                    p.line_segment([pt, pt - *out * 18. * z], Stroke::new(2. * z, line(rgb(0xdadddf))));
                }
                if chosen || !ghosts && self.colors.pins.contains_key(name) {
                    p.circle_filled(pt, 3.6 * z, color);
                } else {
                    p.circle(pt, 2.9 * z, PAPER, Stroke::new(1.4 * z, color));
                }
                let glow = trace.glow(name);
                if glow > 0.
                    && let Some(net) = self.colors.pins.get(name)
                {
                    let tint = bright(shift_hue(net.color(), HIGHLIGHT_HUE_SHIFT));
                    p.circle_filled(pt, 6.3 * z, tint.gamma_multiply(0.28 * glow));
                    p.circle_filled(pt, (3.6 + glow) * z, color.lerp_to_gamma(tint, glow));
                }
                if (chosen || connected)
                    && let Some(tint) = pending_tint
                {
                    p.circle_filled(pt, 6.3 * z, tint.gamma_multiply(0.28));
                    p.circle_filled(pt, 4.6 * z, tint);
                }
                if added {
                    p.circle_stroke(pt, (10. * z).max(5.), Stroke::new(1.8_f32, TEAL));
                }
                if chosen || hovered.as_ref() == Some(name) {
                    let ring = if chosen { pending_tint.unwrap_or(color) } else { color };
                    p.circle_stroke(pt, 6.7 * z, Stroke::new(1.3 * z, ring));
                }
                if (readable || (live.is_some() || compact) && uno && z >= 0.43)
                    && !matches!(kind, "Ground" | "Junction")
                    && named > 0.
                {
                    let label = name.split('.').next_back().unwrap_or_default();
                    let shift = if uno {
                        -*out * if compact { 51. } else { 39. }
                    } else if matches!(kind, symbol::MATRIX | symbol::LCD) {
                        -*out * 40.
                    } else if kind == symbol::OLED {
                        -*out * 34.
                    } else {
                        geometry::name_shift(label, *out)
                    };
                    let small = uno || matches!(kind, symbol::MATRIX | symbol::OLED | symbol::LCD);
                    let size = if small { 12. } else { 14. };
                    let ink = dim_text(
                        if added {
                            TEAL
                        } else if uno {
                            if supply::RAILS.contains(&label) { name_ink } else { pin_ink }
                        } else {
                            detail_ink
                        },
                        pin_shade,
                    );
                    // Long GPIO names need to follow a quarter-turned board.
                    if let Some(label) = name.strip_prefix("uno.")
                        && compact
                    {
                        let angle = if part.angle % 180 == 0 { 0. } else { -std::f32::consts::FRAC_PI_2 };
                        let size = (12. * z).max(9.).min(24. * z);
                        let name = diagram.pin_names.get(label).map(String::as_str).unwrap_or(label);
                        let mut words = text::LayoutJob::default();
                        words.append(name, 0., TextFormat::simple(FontId::monospace(size), ink));
                        if name != label {
                            // Sketches and examples use either name. Both must fit inside the board.
                            let small = FontId::monospace(size * if name.len() > 2 { 0.7 } else { 0.8 });
                            let format = TextFormat {
                                valign: Align::Center,
                                ..TextFormat::simple(small, ink.gamma_multiply(0.6))
                            };
                            words.append(label, 3. * z, format);
                        }
                        let galley = bright_parts.layout_job(words);
                        let start = pt + shift * z - emath::Rot2::from_angle(angle) * galley.size() * 0.5;
                        bright_parts.add(epaint::TextShape::new(start, galley, ink).with_angle(angle));
                        continue;
                    }
                    let size = (size * z).max(if live.is_some() && uno { 9. } else { 0. });
                    let ink = ink.gamma_multiply(named);
                    if matches!(kind, symbol::MATRIX | symbol::LCD) && out.x == 0. {
                        // Side by side, these names have no room.
                        symbol::turned_text(
                            bright_parts,
                            pt + shift * z,
                            label,
                            size,
                            ink,
                            -std::f32::consts::FRAC_PI_2,
                        );
                    } else {
                        text(bright_parts, pt + shift * z, Align2::CENTER_CENTER, label, size, ink);
                    }
                }
            }
        }
        // Around all parts that move together, also those that are out of sight.
        if live.is_none()
            && aim.is_none()
            && self.selected.len() > 1
            && !matches!(self.gesture, Some(Gesture::Box { .. }))
        {
            let parts = self.selected.iter().filter_map(|id| diagram.parts.get(id));
            let area = parts.map(|part| frame(part).union(part.body())).fold(Rect::NOTHING, Rect::union);
            let edge = Stroke::new(z.max(1.), SELECTED.gamma_multiply(0.35));
            p.rect_stroke(view.rect(area.translate(self.glide.off).expand(8.)), 0., edge, StrokeKind::Middle);
        }
        if self.placement.is_none() && pointer.is_some() {
            if let Some(area) = selecting {
                p.rect_stroke(area, 0., Stroke::new(1_f32, SELECTING), StrokeKind::Middle);
            } else if hovered.is_some() && self.gesture.is_none() {
                p.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
        }
        hovered
    }
}

#[test]
fn dashed_wire_uses_the_start_and_snapped_pin_colors() {
    let mut canvas = Canvas::default();
    canvas.diagram.pins.insert("uno.5V".into(), (pos2(10., 10.), Vec2::X));
    canvas.diagram.pins.insert("uno.GND".into(), (pos2(90., 10.), Vec2::X));
    canvas.diagram.pins.insert("uno.D2".into(), (pos2(10., 90.), Vec2::X));
    let ctx = Context::default();
    let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
    for (start, pointer, expected) in [
        ("uno.5V", pos2(50., 50.), rgb(0xff5050)),
        ("uno.D2", pos2(50., 50.), rgb(0x5d88a6)),
        ("uno.D2", pos2(90., 10.), rgb(0x70767d)),
        ("uno.D2", pos2(10., 10.), rgb(0xff5050)),
    ] {
        canvas.pending = Some(start.into());
        let output = ctx.run(RawInput::default(), |ctx| {
            canvas.render(&ctx.debug_painter(), view, Some(pointer), None, None);
        });
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(s.shape, Shape::LineSegment { stroke, .. } if stroke.color == expected))
        );
    }
}

#[test]
fn highlighted_nodes_and_pins_shift_hue_from_the_wire() {
    assert_eq!(shift_hue(rgb(0x89b2d5), HIGHLIGHT_HUE_SHIFT), rgb(0x899ed5));
    assert_eq!(shift_hue(rgb(0x939ca6), HIGHLIGHT_HUE_SHIFT), rgb(0x9397a6));
    assert_eq!(shift_hue(rgb(0xff5050), HIGHLIGHT_HUE_SHIFT), rgb(0xff7f50));
    assert_eq!(shift_hue(rgb(0x89b2d5), 0.), rgb(0x89b2d5));
}

#[test]
fn signal_colors_follow_branches_and_survive_unrelated_edits() {
    let graph = crate::project::Project::new("RGB").graph.unwrap();
    let canvas = Canvas::load(&graph).unwrap();
    let colors = &canvas.colors;
    let color = |pin| colors.preview(pin, None);
    assert_eq!(color("uno.D2"), color("pull.2"));
    assert_ne!(color("uno.D2"), color("uno.D3"));
    assert_eq!(color("a.B"), rgb(0x70767d));
    assert_eq!(color("pull.1"), rgb(0xff5050));

    let first = WireColors::default().updated(&json!({"nets":[["z.1", "uno.D3"]]}));
    let next = first.updated(&json!({"nets":[["a.1", "uno.D2"], ["z.1", "uno.D3"]]}));
    assert_eq!(first.preview("uno.D3", None), next.preview("uno.D3", None));
    assert_eq!(first.preview("a.1", None), next.preview("uno.D2", None));
    let joined = next.updated(&json!({"nets":[["a.1", "uno.D2", "z.1", "uno.D3"]]}));
    assert_eq!(next.preview("uno.D2", Some("z.1")), joined.preview("a.1", None));
    let split = joined.updated(&json!({"nets":[["a.1", "uno.D2"], ["z.1", "uno.D3"]]}));
    assert_ne!(split.preview("a.1", None), split.preview("z.1", None));
}

#[test]
fn a_signal_keeps_its_color_through_resistors_but_not_to_another_board_pin() {
    let colors = |nets: Value, kinds: &[(&str, &str)]| {
        let components: serde_json::Map<_, _> =
            kinds.iter().map(|(id, kind)| ((*id).to_owned(), json!({"kind":kind}))).collect();
        WireColors::default().updated(&json!({"nets":nets,"components":components}))
    };
    let c = colors(
        json!([
            ["led.A", "r.2"],
            ["f.1", "r.1"],
            ["f.2", "uno.D2"],
            ["led.K", "uno.GND"],
            ["c.1", "uno.D3"],
            ["c.2", "x.A"]
        ]),
        &[("r", "Resistor"), ("f", "Fuse"), ("c", "Capacitor")],
    );
    assert_eq!(c.of("led.A"), c.of("uno.D2"));
    assert_eq!(c.of("r.1"), c.of("uno.D2"));
    assert_ne!(c.of("c.1"), c.of("c.2"));

    // A pull-up keeps red on one side and the signal on the other.
    let c = colors(json!([["r.1", "uno.5V"], ["r.2", "uno.D2"]]), &[("r", "Resistor")]);
    assert_eq!(c.of("r.1"), Some(Net::Power.color()));
    assert_ne!(c.of("r.2"), c.of("r.1"));

    // Between two signals is a third one, whatever the names are.
    for middle in ["a.1", "z.1"] {
        let nets = json!([[middle, "r.2", "s.2"], ["r.1", "uno.D2"], ["s.1", "uno.D3"]]);
        let c = colors(nets, &[("r", "Resistor"), ("s", "Resistor")]);
        let [a, b, between] = ["uno.D2", "uno.D3", middle].map(|pin| c.of(pin).unwrap());
        assert!(a != b && a != between && b != between);
    }
    let c = colors(json!([["r.1", "uno.D2"], ["r.2", "uno.D3"]]), &[("r", "Resistor")]);
    assert_ne!(c.of("uno.D2"), c.of("uno.D3"));

    // A second board pin on the far side takes no color from the first.
    let before = colors(json!([["led.A", "r.2"], ["r.1", "uno.D2"]]), &[("r", "Resistor")]);
    let after = before.updated(&json!({"nets":[["led.A", "r.2", "uno.D3"], ["r.1", "uno.D2"]],
        "components":{"r":{"kind":"Resistor"}}}));
    assert_eq!(before.of("uno.D2"), after.of("uno.D2"));
    assert_ne!(after.of("uno.D2"), after.of("uno.D3"));

    // No board pin at all.
    let c = colors(json!([["r.1", "x.A"], ["r.2", "y.A"]]), &[("r", "Resistor")]);
    assert_eq!(c.of("x.A"), c.of("y.A"));
}

#[test]
fn signal_palette_stays_muted_and_distinct_through_the_wire_limit() {
    let mut seen = BTreeSet::from([Net::Power, Net::LowPower, Net::Ground].map(|net| net.color().to_array()));
    for i in 0..256 {
        let color = Net::Signal(i).color();
        let [r, g, b, _] = color.to_array();
        let low = r.min(g).min(b);
        let high = r.max(g).max(b);
        assert!(low >= 70 && high - low <= 80, "signal {i} is too dark or saturated");
        assert!(high <= 170, "signal {i} is as bright as a part");
        // Ground is a gray with a difference of 13.
        assert!(high - low >= 35, "signal {i} looks like ground");
        assert!(seen.insert(color.to_array()), "duplicate at {i}");
    }
    // As many signals as a small board has pins are easy to tell apart.
    for (i, k) in (0..16).flat_map(|i| (0..i).map(move |k| (i, k))) {
        let [a, b] = [i, k].map(|i| Net::Signal(i).color().to_array());
        let apart: i32 = a.iter().zip(b).map(|(a, b)| (i32::from(*a) - i32::from(b)).pow(2)).sum();
        assert!(apart >= 22 * 22, "signals {i} and {k} look alike");
    }
}

#[test]
fn dot_grid_uses_one_cached_textured_quad_across_zooms() {
    let ctx = Context::default();
    let bounds = Rect::from_min_size(Pos2::ZERO, vec2(1600., 900.));
    let mut textures = vec![];
    for (z, zero) in
        [(1.0, pos2(400., 300.)), (1.0, pos2(437.5, 281.2)), (0.87, pos2(400., 300.)), (0.3, pos2(400., 300.))]
    {
        let view = View { bounds, z, zero };
        let out = ctx.run(RawInput { screen_rect: Some(bounds), ..Default::default() }, |ctx| {
            view.grid(&ctx.debug_painter());
        });
        let mesh = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Mesh(m) => Some((m.texture_id, m.vertices.len(), m.indices.len())),
            _ => None,
        });
        let (tex, mesh_verts, mesh_indices) = mesh.expect("textured grid quad");
        assert_eq!((mesh_verts, mesh_indices), (4, 6), "z={z} should emit one quad");
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let verts: usize = prims
            .iter()
            .map(|p| match &p.primitive {
                epaint::Primitive::Mesh(m) => m.vertices.len(),
                _ => 0,
            })
            .sum();
        assert!(verts <= 16, "z={z} emitted {verts} vertices");
        textures.push(tex);
    }
    assert_eq!(textures[0], textures[1], "panning reuses the same grid tile texture");
    assert_ne!(textures[0], textures[2], "different zoom builds its own tile");

    // Fractional zoom/DPI combinations map texels 1:1 to physical pixels with negligible spacing drift.
    for (z, scale) in [(1.076_f32, 1.25_f32), (1. / 1.12, 1.5), (0.524, 1.0), (0.151, 1.0), (0.322, 1.5)] {
        let grid = GRID * z * (3. / (GRID * z)).ceil();
        let (_, period) = grid_tile(&ctx, grid, scale);
        let px = period * scale;
        assert!((px - px.round()).abs() < 1e-3, "z={z} scale={scale}: non-integer tile {px}");
        let cells = (period / grid).round();
        let drift = (period - cells * grid).abs() / period;
        assert!(drift < 0.0025, "z={z} scale={scale}: drift={drift}");
    }
}

#[test]
fn selected_parts_have_a_frame_each_and_one_around_them() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","R2":"Resistor","R3":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40],"R2":[400,2000],"R3":[600,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    // R2 is out of sight.
    let view = View { bounds: Rect::from_min_size(Pos2::ZERO, vec2(900., 600.)), z: 1., zero: Pos2::ZERO };
    let frames = |c: &Canvas| -> Vec<_> {
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let shapes = output.shapes.into_iter().filter_map(|s| match s.shape {
            Shape::Rect(r) if r.stroke.color == SELECTED || r.stroke.color == SELECTED.gamma_multiply(0.35) => {
                Some(r)
            }
            _ => None,
        });
        shapes.map(|r| (r.rect, r.fill.a() > 0)).collect()
    };
    assert_eq!(frames(&c), []);
    c.select(Selection::from(["R1".into()]));
    assert_eq!(frames(&c), [(frame(&c.diagram.parts["R1"]), true)]);
    c.select(Selection::from(["R1".into(), "R2".into()]));
    let [one, (all, false)] = frames(&c)[..] else { panic!("{:?}", frames(&c)) };
    assert_eq!(one, (frame(&c.diagram.parts["R1"]), true));
    assert!(["R1", "R2"].iter().all(|id| all.contains_rect(c.diagram.parts[*id].body())));
    // The area that selects them is enough while it is drawn.
    c.gesture = Some(Gesture::Box { start: Pos2::ZERO, base: Selection::new() });
    assert_eq!(frames(&c), [one]);
}

#[test]
fn only_a_part_that_a_click_would_select_is_outlined() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    let mut g = c.info["graph"].clone();
    let ctx = Context::default();
    let mut at = |c: &mut Canvas, pt: Pos2, locked: bool| {
        for _ in 0..2 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 800.))),
                events: vec![Event::PointerMoved(pt)],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .show(ctx, |ui| c.draw(ui, &mut g, Default::default(), locked, &mut Default::default()));
            });
        }
        c.pointed.clone()
    };
    at(&mut c, Pos2::ZERO, false);
    let [left, right] = ["R1.1", "R1.2"].map(|pin| c.test_pins[pin]);
    let middle = left + (right - left) / 2.;
    assert_eq!(at(&mut c, middle, false).as_deref(), Some("R1"));
    assert_eq!(at(&mut c, middle, true), None);
    assert_eq!(at(&mut c, left, false), None, "it starts a wire");
    assert_eq!(at(&mut c, middle + vec2(0., 150.), false), None);
    c.pending = Some("uno.D2".into());
    assert_eq!(at(&mut c, middle, false), None);
}

#[test]
fn pin_names_that_the_symbol_explains_show_only_up_close() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","d":"LED","r":"Resistor","b":"Battery","m":"LED matrix"},
        "layout":{"uno":[0,0],"d":[400,40],"r":[400,200],"b":[400,360],"m":[700,40]},"wires":[]});
    let c = Canvas::load(&g).unwrap();
    let shown = |z: f32| {
        let view = View { bounds: Rect::EVERYTHING, z, zero: Pos2::ZERO };
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let texts: BTreeSet<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        ["A", "K", "1", "2", "+", "DIN"].map(|name| texts.contains(name))
    };
    assert_eq!(shown(1.1), [false, false, false, false, true, true]);
    assert_eq!(shown(1.7), [true; 6]);
}

#[test]
fn supplies_of_the_board_are_brighter_than_its_other_pins() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[],
        "board_slots":{"5V":1,"3V3":2,"GND":3,"D2":4,"A0":5}});
    let c = Canvas::load(&g).unwrap();
    let output = Context::default().run(RawInput::default(), |ctx| {
        let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
        c.render(&ctx.debug_painter(), view, None, None, None);
    });
    let shown = |name: &str| {
        let mut texts = output.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Text(text) if text.galley.text() == name => Some(text.galley.job.sections[0].format.color),
            _ => None,
        });
        texts.next()
    };
    assert_eq!(["5V", "3V3", "GND", "D2", "A0"].map(shown), [NAME, NAME, NAME, PIN, PIN].map(Some));
}

#[test]
fn a_part_that_is_pointed_at_is_half_as_blue_as_a_selected_one() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    // More blue than red, in the name of the part and in its body.
    let blue = |c: &Canvas| {
        let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let more = |color: Color32| i32::from(color.b()) - i32::from(color.r());
        let (mut name, mut body) = (0, 0);
        for shape in output.shapes {
            match shape.shape {
                Shape::Text(text) if text.galley.text().starts_with("R1") => {
                    name = more(text.galley.job.sections[0].format.color)
                }
                Shape::Rect(r) if r.rect.center() == c.diagram.parts["R1"].mid && r.stroke.width > 2. => {
                    body = more(r.stroke.color)
                }
                _ => {}
            }
        }
        [name, body]
    };
    let plain = blue(&c);
    c.pointed = Some("R1".into());
    let pointed = blue(&c);
    c.select(Selection::from(["R1".into()]));
    let selected = blue(&c);
    assert!(
        (0..2).all(|i| plain[i] + 10 < pointed[i] && pointed[i] + 10 < selected[i]),
        "{plain:?} {pointed:?} {selected:?}"
    );
}

#[test]
fn a_part_over_others_is_drawn_where_it_lands_with_a_light_copy_at_the_pointer() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor"},
        "layout":{"uno":[0,0],"R1":[500,40]},"wires":[]});
    let mut c = Canvas::load(&g).unwrap();
    let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
    // The names of resistors, the frames of selected parts and the frames of copies with their color.
    let drawn = |c: &Canvas| {
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let (mut names, mut frames, mut copies) = (vec![], vec![], vec![]);
        for shape in output.shapes {
            match shape.shape {
                Shape::Text(text) if text.galley.text().starts_with('R') => {
                    names.push(text.galley.text()[..2].to_owned())
                }
                Shape::Rect(r) if r.stroke.color == SELECTED => frames.push(r.rect),
                Shape::Rect(r) if r.stroke.width == 1. && r.fill.a() == 0 => {
                    copies.push((r.rect, r.stroke.color.r() > r.stroke.color.b()))
                }
                _ => {}
            }
        }
        (names, frames, copies)
    };
    c.select(Selection::from(["R1".into()]));
    let over = c.diagram.parts["uno"].mid - c.diagram.parts["R1"].mid;
    c.preview_drag(&g, (over, 0));
    let shown = c.preview.as_ref().unwrap();
    let (lands, held) = (frame(&shown.diagram.parts["R1"]), frame(&shown.held[0].1));
    assert_eq!(drawn(&c), (vec!["R1".into()], vec![lands], vec![(held, false)]));
    // Without room it stays, and the copy is red.
    let stays = frame(&c.diagram.parts["R1"]);
    let shown = c.preview.as_mut().unwrap();
    (shown.landing, shown.diagram) = (None, c.diagram.clone());
    assert_eq!(drawn(&c), (vec!["R1".into()], vec![stays], vec![(held, true)]));

    // A new part does the same, and only it looks selected.
    c.preview = None;
    let part = c.sample("Resistor", None, 0, "R2");
    let (at, landing) = (c.diagram.parts["uno"].mid.to_vec2(), vec2(500., 300.));
    let [lands, held] = [landing, at].map(|at| frame(&part.as_ref().unwrap().2).translate(at));
    let new = Placement {
        kind: "Resistor".into(),
        value: None,
        angle: 0,
        drag: false,
        slot: None,
        last: None,
        part,
        aim: Some((at, Some(landing))),
    };
    c.placement = Some(new);
    assert_eq!(drawn(&c), (vec!["R1".into(), "R2".into()], vec![lands], vec![(held, false)]));
    c.placement.as_mut().unwrap().aim = Some((at, None));
    assert_eq!(drawn(&c), (vec!["R1".into()], vec![], vec![(held, true)]));
}

#[test]
fn a_part_without_any_wire_is_dim_until_someone_turns_to_it() {
    let g = json!({"version":2,"parts":{"uno":"Uno Rev3","R1":"Resistor","R2":"Resistor"},
        "layout":{"uno":[0,0],"R1":[400,40],"R2":[400,200]},"wires":[["uno.D2","R2.1"]]});
    let mut c = Canvas::load(&g).unwrap();
    // How strong the names are, and the colors of a name and a value.
    let names = |c: &Canvas| {
        let view = View { bounds: Rect::EVERYTHING, z: 1., zero: Pos2::ZERO };
        let output = Context::default().run(RawInput::default(), |ctx| {
            c.render(&ctx.debug_painter(), view, None, None, None);
        });
        let texts = output.shapes.into_iter().filter_map(|s| match s.shape {
            Shape::Text(text) if text.galley.text().starts_with('R') => {
                let colors: Vec<_> = text.galley.job.sections.iter().map(|part| part.format.color).collect();
                let strength = f32::from(text.fallback_color.a()) / 255.;
                Some((text.galley.text()[..2].to_owned(), (strength, colors)))
            }
            _ => None,
        });
        texts.collect::<BTreeMap<_, _>>()
    };
    let shown = names(&c);
    assert!((shown["R1"].0 - LOOSE).abs() < 0.01);
    assert_eq!(shown["R2"], (1., vec![NAME, DETAIL]), "one wire is enough");
    c.pointed = Some("R1".into());
    assert!((LOOSE + 0.1..0.9).contains(&names(&c)["R1"].0));
    c.pointed = None;
    c.pending = Some("R1.2".into());
    assert_eq!(names(&c)["R1"].0, 1.);
    c.pending = None;
    c.select(Selection::from(["R1".into()]));
    assert_eq!(names(&c)["R1"].0, 1.);
}
