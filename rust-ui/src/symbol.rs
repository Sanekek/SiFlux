//! Coordinates match the pin centers used in the version 2 sketch format.
use crate::{canvas::rotate, theme::*};
use eframe::egui::*;

pub fn offset(kind: &str) -> Vec2 {
    let [x, y] = embedded_lab::desktop::part_offset(kind);
    vec2(x as f32, y as f32)
}
pub fn lead(kind: &str) -> f32 {
    match kind {
        "Battery" | "Capacitor" => 24.,
        "Inductor" => 44.,
        "LED" | "Diode" | "Buzzer" => 32.,
        "Ground" | "Junction" => 0.,
        _ => 40.,
    }
}
pub struct State {
    pub lit: bool,
    pub tint: Color32,
    pub setting: Option<f32>,
}
impl Default for State {
    fn default() -> Self {
        Self { lit: false, tint: rgb(0xeb9388), setting: None }
    }
}
pub fn icon(p: &Painter, mid: Pos2, kind: &str) {
    paint(p, mid, kind, 0.52, 0, 46., State::default());
}
pub fn draw(p: &Painter, mid: Pos2, kind: &str, z: f32, deg: u64, state: State) {
    paint(p, mid, kind, z, deg, lead(kind), state);
}
fn paint(p: &Painter, mid: Pos2, kind: &str, z: f32, deg: u64, span: f32, state: State) {
    let State { lit, tint, setting } = state;
    let point = |x: f32, y: f32| mid + rotate(vec2(x, y), deg) * z;
    let highlight = lit && matches!(kind, "Buzzer" | "Potentiometer" | "Photoresistor");
    let ink = Stroke::new(2.2 * z, if highlight { rgb(0x48d4be) } else { rgb(0xe1e3e6) });
    let line = |x, y, u, v| {
        p.line_segment([point(x, y), point(u, v)], ink);
    };
    let leads = |gap: f32| {
        line(-span, 0., -gap, 0.);
        line(gap, 0., span, 0.);
    };
    let rect = |x: f32, y: f32| {
        p.rect_stroke(Rect::from_two_pos(point(-x, -y), point(x, y)), 0., ink, StrokeKind::Middle);
    };
    match kind {
        _ if kind == "kit" || embedded_lab::desktop::wiring_board(kind).is_some() => {
            let half = if kind == "kit" { 107. } else { offset(kind).y };
            let body = Rect::from_two_pos(point(-61., -half), point(61., half));
            p.rect(body, 0., rgb(0x1d1f22), Stroke::new(1.8 * z, rgb(0xc1c5ca)), StrokeKind::Middle);
            let title = Rect::from_two_pos(point(-60., 1. - half), point(60., 34. - half));
            p.rect_filled(title, 0., rgb(0x2d3034));
            if z * p.ctx().pixels_per_point() >= 0.58 {
                let galley = p.layout_no_wrap(
                    kind.split_once(' ')
                        .filter(|_| kind.starts_with("ESP ") || kind.starts_with("AVR "))
                        .map_or("Uno Rev3", |(_, name)| name)
                        .into(),
                    FontId::monospace(if kind.len() > 17 { 10. * z } else { 14. * z }),
                    INK,
                );
                let angle = if deg.is_multiple_of(180) { 0. } else { -std::f32::consts::FRAC_PI_2 };
                let start = title.center() - emath::Rot2::from_angle(angle) * galley.size() * 0.5;
                p.add(epaint::TextShape::new(start, galley, INK).with_angle(angle));
                if kind == "kit" {
                    let ink = rgb(0xa0a5ab);
                    let galley = p.layout_no_wrap("ATmega328P".into(), FontId::monospace(14. * z), ink);
                    let angle = (deg as f32 - 90.).to_radians();
                    let start = point(-37., 15.) - emath::Rot2::from_angle(angle) * galley.size() * 0.5;
                    p.add(epaint::TextShape::new(start, galley, ink).with_angle(angle));
                }
            }
        }
        "LED" | "Diode" => {
            leads(12.);
            p.add(Shape::convex_polygon(
                vec![point(-12., -13.), point(12., 0.), point(-12., 13.)],
                if lit { tint } else { Color32::TRANSPARENT },
                ink,
            ));
            line(12., -13., 12., 13.);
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
        "Pushbutton" | "Switch" => {
            leads(20.);
            for x in [-17., 17.] {
                p.circle_stroke(point(x, 0.), 3. * z, ink);
            }
            if kind == "Switch" {
                line(-17., 0., if lit { 17. } else { 12. }, if lit { 0. } else { -15. });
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
            if kind == "Photoresistor" {
                if let Some(light) = setting {
                    let bar = Rect::from_two_pos(point(-21., -5.), point(-21. + light * 42., 5.));
                    p.rect_filled(bar, 1., rgb(0xf2cc93));
                }
                for x in [-8., 4.] {
                    p.arrow(point(x - 8., -24.), rotate(vec2(8., 10.), deg) * z, ink);
                }
            }
        }
    }
}
