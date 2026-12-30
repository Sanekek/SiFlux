//! Coordinates match the pin centers used in the version 2 sketch format.
use crate::{
    canvas::{rotate, value::grid},
    theme::*,
};
use eframe::egui::*;
use embedded_lab::desktop::{
    Grid,
    display::{lcd, matrix::Module, oled},
};
use serde_json::Value;

pub fn offset(kind: &str) -> Vec2 {
    let [x, y] = embedded_lab::desktop::part_offset(kind);
    vec2(x as f32, y as f32)
}
pub fn lead(kind: &str) -> f32 {
    match kind {
        "Battery" | "Capacitor" => 24.,
        "Inductor" => 44.,
        "LED" | "Diode" | "Schottky diode" | "Zener diode" | "Buzzer" => 32.,
        "Ground" | "Junction" => 0.,
        _ => 40.,
    }
}
/// The height of the middle of a drawing above or below its terminals.
fn middle(kind: &str) -> f32 {
    let (top, bottom) = match kind {
        OLED => (-40., OLED_BOARD.max.y),
        _ if tall(kind) => (0., 0.),
        "LED" => (-26., 13.),
        "Pushbutton" => (-24., 3.),
        "Switch" => (-15., 3.),
        "Limit switch" => (-22., 3.),
        "Slide switch" => (-3., 32.),
        "Potentiometer" => (-8., 32.),
        "Photoresistor" => (-24., 8.),
        "Inductor" => (-10., 2.),
        "Buzzer" => (-31., 15.),
        "Ground" => (0., 18.),
        _ if kind.ends_with(" sensor") => (-18., 32.),
        _ => (0., 0.),
    };
    (top + bottom) / 2.
}
/// Large parts, most of them with rows of terminals on their sides.
pub fn tall(kind: &str) -> bool {
    kind == OLED || row(kind, 0).is_some()
}
pub const MATRIX: &str = "LED matrix";
/// The side of a module, with its 8 × 8 LEDs.
const MODULE: f32 = embedded_lab::desktop::SIDE as f32;
/// How far the board of a module reaches beyond its LEDs.
const RIM: f32 = 6.;
/// The names of the terminals of an LED matrix.
const HEADER: Rect = Rect { min: pos2(-20., -MODULE / 2. - RIM), max: pos2(20., MODULE / 2. + RIM) };

/// The modules of an LED matrix, in the order of the data. The terminals are on the right, beside the
/// first one.
fn modules(grid: &Grid) -> impl Iterator<Item = Rect> {
    let places = grid.places();
    let (last, first) = (places.iter().map(|place| place.x).max().unwrap_or_default(), places[0].y);
    places.iter().map(move |place| {
        let right = HEADER.left() - f32::from(last - place.x);
        let middle = f32::from(place.y - first);
        Rect::from_center_size(pos2(right - MODULE / 2., middle), Vec2::splat(MODULE))
    })
}

/// The five wires of each cable between boards of an LED matrix that do not touch, as curves.
fn cables(grid: &Grid) -> Vec<[Pos2; 4]> {
    // A board with the middle of its input or output, the way out of it and the way along it.
    let boards: Vec<_> = modules(grid).map(|module| module.expand(RIM)).zip(grid.places()).collect();
    let end = |n: usize, side: f32| {
        let (board, place) = boards[n];
        let turned = |v: Vec2| rotate(v, u64::from(place.turns) * 90);
        let way = turned(vec2(side, 0.));
        (board, board.center() + way * board.width() / 2., way, turned(Vec2::Y))
    };
    let mut wires = vec![];
    // The first cable comes from the terminals.
    let mut last = (HEADER, HEADER.left_center(), -Vec2::X, Vec2::Y);
    for n in 0..boards.len() {
        let (a, from, out, down) = std::mem::replace(&mut last, end(n, -1.));
        let (b, to, back, below) = end(n, 1.);
        if a.intersects(b) {
            continue;
        }
        if out.dot(to - from) < -1. || back.dot(from - to) < -1. {
            // It leaves or arrives on the far side, so it runs straight behind both boards.
            let (from, to) = (a.center(), b.center());
            let across = (to - from).normalized().rot90();
            wires.extend([-20., -10., 0., 10., 20.].map(|y| {
                let (from, to) = (from + across * y, to + across * y);
                [from, from, to, to]
            }));
        } else {
            let reach = (from.distance(to) / 2.).min(MODULE * 0.6);
            wires.extend([-40., -20., 0., 20., 40.].map(|y| {
                let (from, to) = (from + down * y, to + below * y);
                [from, from + out * reach, to + back * reach, to]
            }));
        }
    }
    wires
}

pub const OLED: &str = "OLED display";
/// The board of an OLED display. Its terminals are above it.
const OLED_BOARD: Rect = Rect { min: pos2(-106., -20.), max: pos2(106., 116.) };
/// The glass, with 1.5 units for each dot.
const GLASS: Rect = Rect { min: pos2(-96., 12.), max: pos2(96., 108.) };

pub const LCD: &str = "LCD display";
/// The board of an LCD display with its frame, glass and dots, close to the shape of a real one. Its
/// terminals are on the left.
const LCD_BOARD: Rect = Rect { min: pos2(-20., -74.), max: pos2(284., 74.) };
const LCD_FRAME: Rect = Rect { min: pos2(18., -46.), max: pos2(276., 46.) };
const LCD_GLASS: Rect = Rect { min: pos2(27., -31.), max: pos2(267., 31.) };
/// How many dots there are with the gaps between the characters, and the size of one.
const LCD_DOTS: [usize; 2] = [6 * lcd::COLUMNS - 1, 17];
const LCD_DOT: Vec2 = vec2(2.24, 2.65);

/// The dots of an LCD display from the one at `x` and `y`.
fn lcd_dots(x: usize, y: usize, count: [usize; 2]) -> Rect {
    let size = |[x, y]: [usize; 2]| vec2(x as f32, y as f32) * LCD_DOT;
    let corner = LCD_GLASS.center() - size(LCD_DOTS) / 2.;
    Rect::from_min_size(corner + size([x, y]), size(count))
}

/// The body of a display and its leads. Other parts have none.
pub fn display_bounds(kind: &str, value: Option<&Value>) -> Option<Rect> {
    match kind {
        MATRIX => Some(matrix_bounds(grid(value).as_ref())),
        OLED => Some(OLED_BOARD.with_min_y(-lead(OLED))),
        LCD => Some(LCD_BOARD.with_min_x(-lead(LCD))),
        _ => None,
    }
}

/// What the dots of a display show.
pub struct Screen {
    /// One for each part, so that a new picture replaces the old one.
    id: Id,
    columns: usize,
    /// From the top. The lowest bit is the dot on the right.
    pub rows: Vec<u128>,
    /// The share of the full brightness, or of the backlight.
    light: f32,
    /// The first line of an LCD display has a box behind every character.
    boxes: bool,
}

impl Screen {
    pub fn oled(id: Id, picture: &oled::Picture) -> Self {
        // Little current still gives a visible picture.
        let light = 0.4 + 0.6 * picture.brightness.powf(0.5);
        Self { id, columns: 128, rows: picture.rows.to_vec(), light, boxes: false }
    }

    /// Characters of 5 × 8 dots, one dot apart.
    pub fn lcd(id: Id, picture: &lcd::Picture) -> Self {
        let row = |line: &[[u8; 8]; lcd::COLUMNS], y: usize| {
            line.iter().fold(0, |row, character| row << 6 | u128::from(character[y]))
        };
        let [first, second] = &*picture.characters;
        let lines = [first, second].map(|line| (0..8).map(move |y| row(line, y)));
        let [first, second] = lines;
        let rows = first.chain([0]).chain(second).collect();
        let light = f32::from(u8::from(picture.light));
        Self { id, columns: LCD_DOTS[0], rows, light, boxes: picture.boxes }
    }

    /// Draw the dots between these corners, clockwise from the top left.
    fn paint(&self, p: &Painter, corners: [Pos2; 4], color: Color32) {
        let mut mesh = Mesh::with_texture(self.texture(p.ctx()));
        let ends = [pos2(0., 0.), pos2(1., 0.), pos2(1., 1.), pos2(0., 1.)];
        mesh.vertices = corners.into_iter().zip(ends).map(|(pos, uv)| epaint::Vertex { pos, uv, color }).collect();
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        p.add(Shape::mesh(mesh));
    }

    /// The dots as white squares, which a mesh can tint and turn.
    fn texture(&self, ctx: &Context) -> TextureId {
        /// More than one texel for each dot, so that a dot keeps its edges in a large view.
        const FINE: usize = 3;
        type Kept = (std::sync::Arc<[u128]>, TextureHandle);
        let kept = ctx.data(|data| data.get_temp::<Kept>(self.id));
        if let Some((rows, handle)) = &kept
            && **rows == *self.rows
        {
            return handle.id();
        }
        let size = [self.columns * FINE, self.rows.len() * FINE];
        let dot = |x: usize, y: usize| self.rows[y / FINE] >> (self.columns - 1 - x / FINE) & 1 != 0;
        let dots = (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| (x, y)));
        let dots = dots.map(|(x, y)| if dot(x, y) { Color32::WHITE } else { Color32::TRANSPARENT }).collect();
        let image = ColorImage::new(size, dots);
        // Smaller copies keep thin lines visible when the view is far away.
        let options = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
        let handle = match kept {
            Some((_, mut handle)) => {
                handle.set(image, options);
                handle
            }
            None => ctx.load_texture("screen", image, options),
        };
        let texture = handle.id();
        ctx.data_mut(|data| data.insert_temp::<Kept>(self.id, (self.rows.as_slice().into(), handle)));
        texture
    }
}

/// The body of an LED matrix and its leads.
pub fn matrix_bounds(grid: Option<&Grid>) -> Rect {
    let Some(grid) = grid else { return Rect::ZERO };
    modules(grid).fold(HEADER.with_max_x(lead(MATRIX)), |all, module| all.union(module.expand(RIM)))
}

/// The side and height of a terminal of a tall part.
pub fn row(kind: &str, terminal: usize) -> Option<(f32, f32)> {
    const ROWS: [f32; 3] = [-40., 0., 40.];
    match (kind, terminal) {
        ("RGB LED" | "Relay" | "Servo" | "Distance sensor", 0..3) => Some((-1., ROWS[terminal])),
        ("RGB LED", 3) => Some((1., 0.)),
        ("Distance sensor", 3) => Some((1., 40.)),
        ("Relay", 3..6) => Some((1., ROWS[terminal - 3])),
        // The connector is on the right when the text is upright.
        (MATRIX, 0..5) => Some((1., terminal as f32 * 20. - 40.)),
        (LCD, 0..4) => Some((-1., terminal as f32 * 40. - 60.)),
        _ => None,
    }
}
/// Where a terminal of a part without a turn is, and the way its wire leaves.
pub fn terminal(kind: &str, index: usize, count: usize) -> (Vec2, Vec2) {
    let span = lead(kind);
    if kind == "Junction" {
        (Vec2::ZERO, Vec2::ZERO)
    } else if kind == "Ground" {
        (Vec2::ZERO, -Vec2::Y)
    } else if kind == OLED {
        (vec2(index as f32 * 40. - 60., -span), -Vec2::Y)
    } else if let Some((side, row)) = row(kind, index) {
        (vec2(span * side, row), vec2(side, 0.))
    } else if count == 3 && index == 1 {
        (vec2(0., 32.), Vec2::Y)
    } else {
        let side = if index == 0 { -1. } else { 1. };
        (vec2(span * side, 0.), vec2(side, 0.))
    }
}
/// The color of an LED with this value.
pub fn led_tint(value: Option<&Value>) -> Color32 {
    match value.and_then(|value| value["color"].as_str()) {
        Some("green") => rgb(0x92c9a6),
        Some("blue") => rgb(0x8dbceb),
        Some("amber") => rgb(0xf1bf76),
        Some("white") => rgb(0xf4f5f7),
        _ => rgb(0xeb9388),
    }
}
pub fn rgb_tint(color: &str) -> Color32 {
    match color {
        "R" => rgb(0xeb9388),
        "G" => rgb(0x92c9a6),
        _ => rgb(0x8dbceb),
    }
}
pub struct State {
    /// Shines, sounds, turns or detects. A contact is closed.
    pub lit: bool,
    pub tint: Color32,
    /// For its lines.
    pub ink: Color32,
    /// From 0 at the lowest level to 1 at the highest.
    pub setting: Option<f32>,
    /// Which of red, green and blue shine.
    pub colors: [bool; 3],
    /// Where the arm of a servo stands.
    pub degrees: f32,
    /// How the modules of an LED matrix stand.
    pub grid: Option<Grid>,
    /// What they show, in the order of the data. Without a run there is nothing.
    pub modules: Vec<Module>,
    /// What an OLED or LCD display shows during a run.
    pub screen: Option<Screen>,
}
impl State {
    /// A part with this value that does nothing.
    pub fn idle(value: Option<&Value>) -> Self {
        Self { tint: led_tint(value), grid: grid(value), ..Default::default() }
    }
}
impl Default for State {
    fn default() -> Self {
        Self {
            lit: false,
            tint: rgb(0xeb9388),
            ink: rgb(0xe1e3e6),
            setting: None,
            colors: [false; 3],
            degrees: 90.,
            grid: None,
            modules: vec![],
            screen: None,
        }
    }
}
/// The static appearance of a part when no simulation is running.
#[derive(Clone, PartialEq)]
pub struct IdleState {
    pub lit: bool,
    pub tint: Color32,
    pub setting: Option<f32>,
    pub grid: Option<Grid>,
}

impl Default for IdleState {
    fn default() -> Self {
        Self { lit: false, tint: rgb(0xeb9388), setting: None, grid: None }
    }
}

impl IdleState {
    pub fn to_state(&self) -> State {
        State {
            lit: self.lit,
            tint: self.tint,
            setting: self.setting,
            grid: self.grid.clone(),
            ..Default::default()
        }
    }
}

/// A part in the library. One module stands for an LED matrix of any size.
fn example(kind: &str, value: Option<&Value>) -> (State, f32) {
    let mut state = State::idle(value);
    if kind != MATRIX {
        return (state, display_bounds(kind, None).map_or(0., |bounds| bounds.center().x));
    }
    static ONE: std::sync::OnceLock<(Grid, f32)> = std::sync::OnceLock::new();
    let (grid, middle) = ONE.get_or_init(|| {
        let grid: Grid = "1x1".parse().unwrap();
        let middle = matrix_bounds(Some(&grid)).center().x;
        (grid, middle)
    });
    state.grid = Some(grid.clone());
    (state, *middle)
}
/// A small drawing around `center`. `value` colors an LED.
pub fn icon(p: &Painter, center: Pos2, kind: &str, value: Option<&Value>) {
    let z = match kind {
        OLED => 0.2,
        LCD => 0.15,
        _ if tall(kind) => 0.27,
        _ => 0.5,
    };
    let (state, middle_x) = example(kind, value);
    let span = if matches!(kind, "Ground" | "Junction") { 0. } else { 46. };
    paint(p, center - vec2(middle_x, middle(kind)) * z, kind, z, 0, span, state);
}
/// A larger drawing with the names of the terminals.
pub fn labeled(p: &Painter, center: Pos2, kind: &str, value: Option<&Value>) {
    let tall = tall(kind);
    let z = match kind {
        LCD => 0.45,
        _ if tall => 0.66,
        _ => 1.,
    };
    let (state, middle_x) = example(kind, value);
    let mid = center - vec2(middle_x, middle(kind)) * z;
    draw(p, mid, kind, z, 0, state);
    let names = embedded_lab::desktop::part_terminals(kind);
    for (i, name) in names.iter().enumerate().filter(|_| kind != "Junction") {
        let (at, out) = terminal(kind, i, names.len());
        let at = mid + at * z;
        p.circle(at, 2.9 * z, PAPER, Stroke::new(1.4 * z, rgb(0xd3d6da)));
        let (align, shift) = match (kind, out.x) {
            ("Ground", _) => continue,
            (OLED, _) => (Align2::CENTER_BOTTOM, vec2(0., -5.)),
            (_, 0.) => (Align2::LEFT_CENTER, vec2(7., 0.)),
            (_, x) if x < 0. => (Align2::RIGHT_CENTER, vec2(-7., 0.)),
            _ => (Align2::LEFT_CENTER, vec2(7., 0.)),
        };
        text(p, at + shift, align, name, if tall { 10.5 } else { 12. }, rgb(0xbdc1c6));
    }
}
/// A text around `center`, turned clockwise.
pub fn turned_text(p: &Painter, center: Pos2, text: &str, size: f32, ink: Color32, angle: f32) {
    let galley = p.layout_no_wrap(text.to_owned(), FontId::monospace(super::zoom_font(size)), ink);
    let start = center - emath::Rot2::from_angle(angle) * galley.size() * 0.5;
    p.add(epaint::TextShape::new(start, galley, ink).with_angle(angle));
}
pub fn draw(p: &Painter, mid: Pos2, kind: &str, z: f32, deg: u64, state: State) {
    paint(p, mid, kind, z, deg, lead(kind), state);
}
fn paint(p: &Painter, mid: Pos2, kind: &str, z: f32, deg: u64, span: f32, state: State) {
    let State { lit, tint, ink, setting, colors, degrees, grid, modules, screen } = state;
    let point = |x: f32, y: f32| mid + rotate(vec2(x, y), deg) * z;
    let highlight = lit
        && (matches!(
            kind,
            "Buzzer" | "Potentiometer" | "Photoresistor" | "Thermistor" | "Relay" | "DC motor" | "Servo"
        ) || kind.ends_with(" sensor"));
    let ink = Stroke::new(2.2 * z, if highlight { rgb(0x48d4be) } else { ink });
    let line = |x, y, u, v| {
        p.line_segment([point(x, y), point(u, v)], ink);
    };
    let leads = |gap: f32| {
        line(-span, 0., -gap, 0.);
        line(gap, 0., span, 0.);
    };
    let rect_at = |x: f32, y: f32, u: f32, v: f32| {
        p.rect_stroke(Rect::from_two_pos(point(x, y), point(u, v)), 0., ink, StrokeKind::Middle);
    };
    let rect = |x: f32, y: f32| rect_at(-x, -y, x, y);
    let place = |r: Rect| Rect::from_two_pos(point(r.left(), r.top()), point(r.right(), r.bottom()));
    let corners =
        |r: Rect| [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|at| point(at.x, at.y));
    match kind {
        "kit" => {
            let body = Rect::from_two_pos(point(-61., -107.), point(61., 107.));
            p.rect(body, 0., rgb(0x1d1f22), Stroke::new(1.8 * z, rgb(0xc1c5ca)), StrokeKind::Middle);
            let title = Rect::from_two_pos(point(-60., -106.), point(60., -73.));
            p.rect_filled(title, 0., rgb(0x2d3034));
            if z * p.ctx().pixels_per_point() >= 0.58 {
                let font = FontId::monospace(super::zoom_font(14. * z));
                let galley = p.layout_no_wrap("Uno Rev3".into(), font.clone(), INK);
                let angle = if deg.is_multiple_of(180) { 0. } else { -std::f32::consts::FRAC_PI_2 };
                let start = title.center() - emath::Rot2::from_angle(angle) * galley.size() * 0.5;
                p.add(epaint::TextShape::new(start, galley, INK).with_angle(angle));
                let ink = rgb(0xa0a5ab);
                let galley = p.layout_no_wrap("ATmega328P".into(), font, ink);
                let angle = (deg as f32 - 90.).to_radians();
                let start = point(-37., 15.) - emath::Rot2::from_angle(angle) * galley.size() * 0.5;
                p.add(epaint::TextShape::new(start, galley, ink).with_angle(angle));
            }
        }
        "LED" | "Diode" | "Schottky diode" | "Zener diode" => {
            leads(12.);
            p.add(Shape::convex_polygon(
                vec![point(-12., -13.), point(12., 0.), point(-12., 13.)],
                if lit { tint } else { Color32::TRANSPARENT },
                ink,
            ));
            line(12., -13., 12., 13.);
            match kind {
                // Both ends of the cathode bend back, squarely or like a Z.
                "Schottky diode" => {
                    for (side, bend) in [(1., -13.), (-1., 13.)] {
                        line(12., bend, 12. + 6. * side, bend);
                        line(12. + 6. * side, bend, 12. + 6. * side, bend + 5. * side);
                    }
                }
                "Zener diode" => {
                    line(12., -13., 18., -17.);
                    line(12., 13., 6., 17.);
                }
                _ => (),
            }
            if kind == "LED" {
                for x in [1., 13.] {
                    p.arrow(point(x, -14.), rotate(vec2(12., -12.), deg) * z, Stroke::new(2. * z, tint));
                }
            }
        }
        "Capacitor" | "Battery" => {
            let gap = if kind == "Battery" { 6. } else { 5. };
            leads(gap);
            let h = if kind == "Battery" { 17. } else { 16. };
            line(-gap, -h, -gap, h);
            let h = if kind == "Battery" { 9. } else { 16. };
            line(gap, -h, gap, h);
        }
        "RGB LED" => {
            for (row, (on, color)) in colors.into_iter().zip(["R", "G", "B"]).enumerate() {
                let y = row as f32 * 40. - 40.;
                line(-span, y, -12., y);
                line(10., y, 22., y);
                p.add(Shape::convex_polygon(
                    vec![point(-12., y - 11.), point(10., y), point(-12., y + 11.)],
                    if on { rgb_tint(color) } else { Color32::TRANSPARENT },
                    Stroke::new(2.2 * z, rgb_tint(color)),
                ));
                line(10., y - 11., 10., y + 11.);
            }
            line(22., -40., 22., 40.);
            line(22., 0., span, 0.);
        }
        "Relay" => {
            let coil = Rect::from_two_pos(point(-20., -12.), point(-6., 12.));
            p.rect_stroke(coil, 0., ink, StrokeKind::Middle);
            line(-20., 8., -6., -8.);
            line(-span, 0., -20., 0.);
            for y in [-1., 1.] {
                line(-span, y * 40., -13., y * 40.);
                line(-13., y * 40., -13., y * 12.);
                line(span, y * 40., 20., y * 40.);
                line(20., y * 40., 20., y * 16.);
            }
            line(span, 0., 6., 0.);
            p.circle_filled(point(6., 0.), 3. * z, ink.color);
            line(6., 0., 20., if lit { -16. } else { 16. });
        }
        "Servo" => {
            for y in [-40., 0., 40.] {
                line(-span, y, -26., y);
            }
            rect_at(-26., -52., 36., 52.);
            // The scale runs from 0° on the right over the top to 180°.
            let hub = |degrees: f32, r: f32| {
                let angle = degrees.to_radians();
                (5. + r * angle.cos(), 16. - r * angle.sin())
            };
            for tick in 0..=4 {
                let ((x, y), (u, v)) = (hub(tick as f32 * 45., 26.), hub(tick as f32 * 45., 29.));
                line(x, y, u, v);
            }
            let ((x, y), (u, v)) = (hub(degrees + 180., 7.), hub(degrees, 22.));
            p.line_segment([point(x, y), point(u, v)], Stroke::new(6. * z, ink.color));
            let (x, y) = hub(0., 0.);
            p.circle(point(x, y), 6. * z, PAPER, ink);
        }
        "Distance sensor" => {
            for y in [-40., 0., 40.] {
                line(-span, y, -26., y);
            }
            line(20., 40., span, 40.);
            rect_at(-26., -52., 20., 52.);
            // Speaker and microphone.
            for y in [-25., 25.] {
                p.circle_stroke(point(-3., y), 15. * z, ink);
                p.circle_stroke(point(-3., y), 6. * z, ink);
            }
            if let Some(level) = setting {
                let bar = Rect::from_two_pos(point(-20., -3.), point(-20. + level * 34., 3.));
                p.rect_filled(bar, 1., rgb(0x8dbceb));
            }
        }
        MATRIX => {
            for y in [-40., -20., 0., 20., 40.] {
                line(20., y, span, y);
            }
            let Some(grid) = grid else { return };
            for wire in cables(&grid) {
                let wire = wire.map(|at| point(at.x, at.y));
                let look = Stroke::new(1.8 * z, rgb(0x33363b));
                p.add(epaint::CubicBezierShape::from_points_stroke(wire, false, Color32::TRANSPARENT, look));
            }
            // One line goes around all boards that touch.
            let boards = || self::modules(&grid).map(|module| module.expand(RIM)).chain([HEADER]);
            // On whole pixels, or the soft edges of two fills would show where they overlap.
            let scale = p.ctx().pixels_per_point();
            let width = (ink.width * scale).round().max(1.) / scale;
            // The inner fill has to cover the outer one completely, even when darkened.
            let alpha = p.opacity();
            let mut flat = p.clone();
            flat.set_opacity(1.);
            for (inside, color) in [(0., ink.color), (width, rgb(0x1a1b1e))] {
                let color = PAPER.lerp_to_gamma(color, alpha);
                for board in boards() {
                    let board = place(board).expand(ink.width / 2.);
                    let [min, max] = [board.min, board.max].map(|at| (at * scale).round() / scale);
                    flat.rect_filled(Rect::from_min_max(min, max).shrink(inside), 0., color);
                }
            }
            let seam = Stroke::new(z, rgb(0x55585d));
            for module in self::modules(&grid) {
                p.rect_stroke(place(module), 0., seam, StrokeKind::Middle);
            }
            let several = grid.rows().is_none_or(|rows| rows.rows > 1);
            let dot_r = 4.6 * z;
            let mut small_dots = (dot_r <= 2.0).then(Mesh::default);
            for (n, (at, turns)) in
                self::modules(&grid).zip(grid.places().iter().map(|place| place.turns)).enumerate()
            {
                let module = modules.get(n).copied().unwrap_or_default().turned(turns);
                let (right, middle) = (at.right(), at.center().y);
                // An LED looks half as bright with far less than half of the time.
                let chip_share = 0.4 + 0.6 * module.brightness.powf(0.5);
                for (y, row) in module.levels.iter().enumerate() {
                    for (col, &level) in row.iter().enumerate() {
                        let duty = f32::from(level) / 255.;
                        let share = if duty > 0. { chip_share * duty.powf(0.65) } else { 0. };
                        let x = 7 - col;
                        let at = point(right - 6. - x as f32 * 12., middle + y as f32 * 12. - 42.);
                        let color = rgb(0x3a2a2c).lerp_to_gamma(rgb(0xff5548), share);
                        if let Some(mesh) = &mut small_dots {
                            mesh.add_colored_rect(Rect::from_center_size(at, Vec2::splat(dot_r * 1.8)), color);
                        } else {
                            p.circle_filled(at, dot_r, color);
                        }
                    }
                }
            }
            if let Some(mesh) = small_dots {
                p.add(mesh);
            }
            // One row needs no numbers. Libraries count from zero.
            if modules.is_empty() && several && z * p.ctx().pixels_per_point() >= 0.3 {
                let ink = rgb(0xc9ccd1).gamma_multiply(0.22);
                for (n, (at, turns)) in
                    self::modules(&grid).zip(grid.places().iter().map(|place| place.turns)).enumerate()
                {
                    let angle = (deg as f32 + f32::from(turns) * 90.).to_radians();
                    turned_text(p, point(at.center().x, at.center().y), &n.to_string(), 40. * z, ink, angle);
                }
            }
        }
        OLED => {
            for terminal in 0..4 {
                let (at, _) = self::terminal(OLED, terminal, 4);
                line(at.x, -span, at.x, OLED_BOARD.top());
            }
            p.rect(place(OLED_BOARD), 0., rgb(0x1a1b1e), ink, StrokeKind::Middle);
            p.rect(place(GLASS.expand(4.)), 0., rgb(0x050608), Stroke::new(z, rgb(0x55585d)), StrokeKind::Middle);
            if let Some(screen) = screen {
                screen.paint(p, corners(GLASS), rgb(0xd6efff).gamma_multiply(screen.light));
            }
        }
        LCD => {
            for terminal in 0..4 {
                let (at, _) = self::terminal(LCD, terminal, 4);
                line(-span, at.y, LCD_BOARD.left(), at.y);
            }
            let light = screen.as_ref().map_or(0., |screen| screen.light);
            let glass = rgb(0x141c33).lerp_to_gamma(rgb(0x2c5cc5), light);
            let dots = rgb(0x4a5878).lerp_to_gamma(rgb(0xf1f5ff), light);
            p.rect(place(LCD_BOARD), 0., rgb(0x1a1b1e), ink, StrokeKind::Middle);
            p.rect(place(LCD_FRAME), 0., rgb(0x050608), Stroke::new(z, rgb(0x55585d)), StrokeKind::Middle);
            p.rect_filled(place(LCD_GLASS), 0., glass);
            for (y, share) in [(0, if screen.as_ref().is_some_and(|s| s.boxes) { 0.5 } else { 0.06 }), (9, 0.06)] {
                for x in 0..lcd::COLUMNS {
                    p.rect_filled(place(lcd_dots(6 * x, y, [5, 8])), 0., glass.lerp_to_gamma(dots, share));
                }
            }
            if let Some(screen) = screen {
                screen.paint(p, corners(lcd_dots(0, 0, LCD_DOTS)), dots);
            }
        }
        "DC motor" => {
            leads(17.);
            p.circle_stroke(mid, 17. * z, ink);
            p.text(mid, Align2::CENTER_CENTER, "M", FontId::monospace(super::zoom_font(18. * z)), ink.color);
        }
        "Slide switch" => {
            leads(20.);
            for (x, y) in [(-17., 0.), (17., 0.), (0., 20.)] {
                p.circle_stroke(point(x, y), 3. * z, ink);
            }
            line(0., 32., 0., 23.);
            line(0., 17., if lit { 15. } else { -15. }, 3.);
        }
        "Reed switch" => {
            // Two blades in a glass tube.
            leads(26.);
            p.rect_stroke(
                Rect::from_two_pos(point(-28., -10.), point(28., 10.)),
                CornerRadius::same((10. * z) as u8),
                ink,
                StrokeKind::Middle,
            );
            line(-26., 0., 6., if lit { 0. } else { -5. });
            line(-6., 3., 26., 3.);
            line(26., 0., 26., 3.);
        }
        "Tilt switch" => {
            // The ball rolls onto both contacts.
            leads(24.);
            rect(24., 11.);
            let x = if lit { 14. } else { -14. };
            p.circle_filled(point(x, 3.), 7. * z, ink.color);
            line(24., 0., 12., 0.);
        }
        kind if kind.ends_with(" sensor") => {
            leads(26.);
            line(0., 18., 0., 32.);
            rect(26., 18.);
            if let Some(level) = setting {
                let bar = Rect::from_two_pos(point(-23., 15.), point(-23. + level * 46., 10.));
                p.rect_filled(bar, 1., rgb(0x8dbceb));
            }
            let arc = |x: f32, y: f32, r: f32, from: f32, to: f32| {
                let points = (0..=12)
                    .map(|n| {
                        let angle = (from + (to - from) * n as f32 / 12.).to_radians();
                        point(x + r * angle.cos(), y - r * angle.sin())
                    })
                    .collect();
                p.add(Shape::line(points, ink));
            };
            match kind {
                "Moisture sensor" => {
                    arc(0., 1., 6., 150., 390.);
                    line(-5.2, -2., 0., -13.);
                    line(5.2, -2., 0., -13.);
                }
                "Water sensor" => {
                    for y in [-8., 0.] {
                        for x in [-10., 10.] {
                            arc(x - 5., y, 5., 0., 180.);
                            arc(x + 5., y, 5., 180., 360.);
                        }
                    }
                }
                "Motion sensor" => {
                    for r in [6., 11., 16.] {
                        arc(-10., 0., r, -45., 45.);
                    }
                    p.circle_filled(point(-10., 0.), 2.5 * z, ink.color);
                }
                "Obstacle sensor" => {
                    line(-14., -5., 8., -5.);
                    line(8., 5., -14., 5.);
                    line(-14., 5., -9., 1.);
                    line(-14., 5., -9., 9.);
                    line(12., -11., 12., 11.);
                }
                _ => {
                    p.circle_filled(point(0., -2.), 3.5 * z, ink.color);
                    arc(0., -2., 9., 0., 360.);
                }
            }
        }
        "Pushbutton" | "Switch" | "Limit switch" => {
            leads(20.);
            for x in [-17., 17.] {
                p.circle_stroke(point(x, 0.), 3. * z, ink);
            }
            if kind != "Pushbutton" {
                line(-17., 0., if lit { 17. } else { 12. }, if lit { 0. } else { -15. });
                if kind == "Limit switch" {
                    // The roller that something pushes down.
                    p.circle_stroke(point(2., if lit { -7. } else { -17. }), 5. * z, ink);
                }
            } else {
                let y = if lit { -3. } else { -13. };
                line(-21., y, 21., y);
                line(0., y, 0., y - 11.);
                line(-8., y - 11., 8., y - 11.);
            }
        }
        "Ground" => {
            line(0., 0., 0., 8.);
            for (x, y) in [(16., 8.), (10., 13.), (4., 18.)] {
                line(-x, y, x, y);
            }
        }
        "Junction" => {
            p.circle_filled(mid, 5. * z, INK);
        }
        "Inductor" | "Buzzer" => {
            let arc = |x: f32, y: f32, w: f32, h: f32, angle: f32| {
                let points = (0..=16)
                    .map(|n| {
                        let t = std::f32::consts::PI * n as f32 / 16. + angle;
                        point(x + w * t.cos(), y - h * t.sin())
                    })
                    .collect();
                p.add(Shape::line(points, ink));
            };
            if kind == "Inductor" {
                leads(28.);
                for x in [-21., -7., 7., 21.] {
                    arc(x, 0., 7., 10., 0.);
                }
            } else {
                leads(15.);
                line(-15., -15., -15., 15.);
                arc(-15., 0., 30., 15., -std::f32::consts::FRAC_PI_2);
                arc(0., -20., 9., 6., 0.);
                arc(0., -24., 12., 7., 0.);
            }
        }
        "Fuse" => {
            if lit {
                leads(22.);
                p.line_segment([point(-15., 6.), point(15., -6.)], Stroke::new(2.2 * z, rgb(0xeb9388)));
            } else {
                leads(0.);
            }
            rect(22., 10.);
        }
        _ => {
            leads(24.);
            rect(24., 8.);
            if kind == "Potentiometer" {
                let wiper = (setting.unwrap_or(0.5) - 0.5) * 40.;
                p.arrow(point(0., 32.), rotate(vec2(wiper, -23.), deg) * z, ink);
            }
            if matches!(kind, "Photoresistor" | "Thermistor")
                && let Some(level) = setting
            {
                let bar = Rect::from_two_pos(point(-21., -5.), point(-21. + level * 42., 5.));
                p.rect_filled(bar, 1., rgb(if kind == "Thermistor" { 0xeb9388 } else { 0xf2cc93 }));
            }
            if kind == "Thermistor" {
                line(-26., 16., -16., 16.);
                line(-16., 16., 18., -16.);
            }
            if kind == "Photoresistor" {
                for x in [-8., 4.] {
                    p.arrow(point(x - 8., -24.), rotate(vec2(8., 10.), deg) * z, ink);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cables_connect_the_boards_that_do_not_touch() {
        let cables = |grid: &str| cables(&grid.parse().unwrap());
        for grid in ["1x4", "3x2 snake top", "1> . / 2 0"] {
            assert!(cables(grid).is_empty(), "{grid}");
        }
        // Straight from the left of one board to the right of the next, in the middle of both.
        let wires = cables("2 1 . 0");
        assert_eq!(wires.len(), 5);
        let [from, .., to] = wires[2];
        assert_eq!((from, to), (pos2(-122., 0.), pos2(-206., 0.)));
        // Only a small gap needs one too, but not the rims of two boards.
        assert_eq!((cables("120,0 0,0").len(), cables("100,0 0,0").len()), (5, 0));
        // The first module can be away from the terminals.
        let wires = cables(". 1 / . . / 0 .");
        assert_eq!(wires.len(), 10);
        assert_eq!((wires[2][0], wires[2][3]), (pos2(-20., 0.), pos2(-110., 0.)));
        // The next one arrives on the far side, so it comes from behind.
        assert_eq!((wires[7][0], wires[7][3]), (pos2(-164., 0.), pos2(-68., -192.)));
    }
}
