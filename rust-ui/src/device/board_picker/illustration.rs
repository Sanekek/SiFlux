//! Stylized silhouettes for recognition only. Pin mapping belongs to the circuit canvas.
use crate::theme::{PAPER, SEP, rgb, text};
use eframe::egui::*;
use embedded_lab::desktop::{Board, Family};

const PCB: Color32 = rgb(0x21383d);
const EDGE: Color32 = rgb(0x709696);
const DARK: Color32 = rgb(0x121e22);
const METAL: Color32 = rgb(0x87999b);
const GOLD: Color32 = rgb(0xb6a883);

pub(super) fn show(ui: &mut Ui, model: Board, height: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    p.rect(r, 3., PAPER, SEP, StrokeKind::Inside);
    for x in 0..(r.width() as usize / 13) {
        for y in 0..(height as usize / 13) {
            p.circle_filled(r.min + vec2(8. + x as f32 * 13., 9. + y as f32 * 13.), 0.85, rgb(0x303236));
        }
    }
    let id = model.id;
    let esp = match model.family() {
        Family::Avr | Family::Added => false,
        Family::Esp32 | Family::Esp8266 => true,
    };
    let size = match id {
        "lilypad" => Vec2::splat(92.),
        "mega2560" => vec2(180., 94.),
        "uno" | "leonardo" | "diecimila" => vec2(128., 94.),
        "nano" | "nano-esp32" => vec2(218., 88.),
        "c3-supermini" | "xiao-c3" | "xiao-c6" | "xiao-s3" => vec2(116., 90.),
        "c6-supermini" => vec2(138., 90.),
        "micro" => vec2(218., 76.),
        "pro" | "mini" | "fio" => vec2(159., 84.),
        "esp32cam" | "esp32c3" | "esp32c6" | "d1-mini" | "esp8266" => vec2(147., 90.),
        _ => vec2(185., 90.),
    };
    let board = Rect::from_center_size(r.center(), size);
    let at = |x: f32, y: f32| board.min + vec2(x, y);
    let block = |x, y, w, h, color| p.rect_filled(Rect::from_min_size(at(x, y), vec2(w, h)), 1., color);
    let pad = |c| p.circle(c, 2.8, DARK, Stroke::new(1_f32, GOLD));
    let (w, h) = (size.x, size.y);
    let mid = h / 2.;
    if id == "lilypad" {
        p.circle(board.center(), mid, rgb(0x40344e), Stroke::new(1_f32, rgb(0xaa97ad)));
        for n in 0..20 {
            pad(board.center() + Vec2::angled(std::f32::consts::TAU * n as f32 / 20.) * 39.);
        }
        chip(&p, board.center(), 18.);
        text(&p, board.center() + vec2(0., 24.), Align2::CENTER_CENTER, "LILYPAD", 7., METAL);
        return;
    }
    p.rect(board, 3., PCB, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
    if model.family() == Family::Added {
        // Its real shape is not known.
        for j in 0..12 {
            for y in [8., h - 8.] {
                pad(at(9. + j as f32 * (w - 18.) / 11., y));
            }
        }
        chip(&p, board.center(), 30.);
        return;
    }
    let wide = matches!(id, "uno" | "leonardo" | "mega2560" | "diecimila");
    let usb_width = if esp || id == "leonardo" {
        21.
    } else if wide {
        28.
    } else {
        38.
    };
    if !matches!(id, "pro" | "mini" | "esp32cam" | "esp8266") {
        let y = if wide { 18. } else { mid - usb_width * 0.4 };
        block(-6., y, usb_width, usb_width * 0.8, METAL);
        block(-3., y + 1., 3., usb_width * 0.8 - 2., EDGE);
        for dy in [5., usb_width * 0.8 - 9.] {
            block(usb_width - 13., y + dy, 4., 4., rgb(0x46585a));
        }
    }
    let button = |x, y| {
        block(x - 6., y - 6., 12., 12., METAL);
        p.circle_filled(at(x, y), 4., DARK);
    };
    let components = |x, y, count| {
        for i in 0..count {
            let y = y + i as f32 * 5.;
            block(x, y, 8., 3., METAL);
            block(x + 1.5, y, 5., 3., if i == 2 { GOLD } else { DARK });
        }
    };
    if wide {
        let mega = id == "mega2560";
        for (x, y, count) in [(24., 3., 10), (77., 3., 8), (40., h - 9., 8), (83., h - 9., 6)] {
            block(x, y, count as f32 * 5., 6., DARK);
            for j in 0..count {
                block(x + 1.5 + j as f32 * 5., y + 2., 2., 2., METAL);
            }
        }
        if mega {
            for x in [w - 14., w - 8.] {
                block(x, 4., 6., 86., DARK);
                for j in 0..17 {
                    block(x + 2., 6. + j as f32 * 5., 2., 2., METAL);
                }
            }
        }
        button(10., 9.);
        block(-6., 69., 25., 17., DARK);
        block(-4., 69., 5., 17., rgb(0x303f42));
        chip(&p, at(37., 25.), 12.);
        components(54., 15., 4);
        components(24., 44., 5);
        for x in [31., 43.] {
            p.circle_filled(at(x, 76.), 5., METAL);
        }
        if mega || id == "leonardo" {
            chip(&p, at(w * 0.59, 56.), if mega { 26. } else { 20. });
        } else {
            for j in 0..14 {
                block(52. + j as f32 * 4.5, 48., 2., 24., METAL);
            }
            block(50., 51., 63., 18., DARK);
        }
        let name = match id {
            "mega2560" => "MEGA",
            "leonardo" => "LEONARDO",
            "uno" => "UNO",
            _ => "AVR",
        };
        text(&p, at(w * 0.7, 26.), Align2::CENTER_CENTER, name, 10., rgb(0xbacdc9));
        return;
    }
    let pins = match id {
        "xiao-c3" | "xiao-c6" | "xiao-s3" => 7,
        "d1-mini" | "esp8266" | "c3-supermini" => 8,
        "c6-supermini" => 10,
        "nano-esp32" => 15,
        _ if esp => 16,
        _ if w > 170. => 15,
        _ => 12,
    };
    for j in 0..pins {
        let x = 9. + j as f32 * (w - 18.) / (pins - 1) as f32;
        for y in [8., h - 8.] {
            pad(at(x, y));
        }
    }
    let name = match id {
        "esp32s3" | "xiao-s3" | "nano-esp32" => "S3",
        "esp32s2" => "S2",
        "esp32c3" | "c3-supermini" | "xiao-c3" => "C3",
        "esp32c6" | "c6-supermini" | "xiao-c6" => "C6",
        "nodemcu" | "d1-mini" | "esp8266" => "ESP8266",
        _ => "ESP32",
    };
    if matches!(id, "c3-supermini" | "c6-supermini") {
        // The chip is bare, with a small antenna at the end.
        for y in [mid - 15., mid + 15.] {
            button(32., y);
        }
        block(w * 0.56 - 14., mid - 14., 28., 28., DARK);
        text(&p, at(w * 0.56, mid), Align2::CENTER_CENTER, name, 10., METAL);
        components(w - 34., 24., 3);
        block(w - 16., mid - 12., 8., 24., GOLD);
    } else if matches!(id, "xiao-c3" | "xiao-c6" | "xiao-s3") {
        for y in [22., h - 22.] {
            block(20., y - 3., 9., 6., METAL);
            p.circle_filled(at(24.5, y), 2., DARK);
        }
        block(36., 17., w - 46., h - 34., METAL);
        text(&p, at(w / 2. + 13., mid), Align2::CENTER_CENTER, name, 10., PCB);
    } else if id == "nano-esp32" {
        components(50., 20., 3);
        components(50., 54., 3);
        button(82., mid);
        block(w - 106., 17., 98., 54., DARK);
        block(w - 103., 20., 68., 48., METAL);
        text(&p, at(w - 69., mid), Align2::CENTER_CENTER, name, 10., PCB);
    } else if id == "esp32cam" {
        block(10., 17., 82., 56., METAL);
        block(28., 20., 46., 50., DARK);
        p.circle(at(51., mid), 19., PCB, Stroke::new(1_f32, EDGE));
        p.circle_filled(at(51., mid), 13., DARK);
        p.circle_filled(at(48., mid - 4.), 3., METAL);
        components(110., 25., 8);
    } else if esp {
        // The generic one is only the module.
        if id != "esp8266" {
            button(15., 22.);
            button(15., h - 22.);
        }
        chip(&p, at(39., mid), 15.);
        components(55., 20., 3);
        components(55., 57., 3);
        block(w - 81., 16., 80., 58., DARK);
        block(w - 78., 19., 53., 52., METAL);
        text(&p, at(w - 52., mid), Align2::CENTER_CENTER, name, 10., PCB);
        for j in 0..6 {
            let y = 22. + j as f32 * 7.;
            p.add(Shape::line(
                vec![at(w - 20., y), at(w - 7., y), at(w - 7., y + 3.), at(w - 20., y + 3.), at(w - 20., y + 7.)],
                Stroke::new(1_f32, GOLD),
            ));
        }
    } else {
        for j in 0..5 {
            let x = w / 2. - j as f32 * 6.;
            p.add(Shape::line(
                vec![
                    at(x, 14.),
                    at(x, 16. + j as f32 * 2.),
                    at(x - 15., 31. + j as f32 * 2.),
                    at(x - 31., 31. + j as f32 * 2.),
                ],
                Stroke::new(1_f32, rgb(0x38585b)),
            ));
        }
        chip(&p, board.center(), 25.);
        button(w - 50., mid);
        components(w * 0.25, 19., 3);
        components(w - 29., 19., 2);
        components(w - 29., h - 27., 2);
        block(w * 0.25, h - 34., 12., 14., DARK);
        block(w * 0.62, mid - 8., 6., 16., METAL);
        if w > 170. {
            for j in 0..6 {
                pad(at(w - 17. + (j % 2) as f32 * 9., mid - 9. + (j / 2) as f32 * 9.));
            }
            for j in 0..4 {
                block(38., mid - 20. + j as f32 * 11., 5., 6., if j == 1 { GOLD } else { METAL });
            }
        }
        let name = if id == "pro" { "PRO MINI".into() } else { id.to_ascii_uppercase() };
        text(&p, at(w / 2., h - 17.), Align2::CENTER_CENTER, &name, 7., rgb(0xbacdc9));
    }
}

fn chip(p: &Painter, center: Pos2, size: f32) {
    let mut corners = Vec::new();
    for direction in [Vec2::RIGHT, Vec2::DOWN, Vec2::LEFT, Vec2::UP] {
        let a = center + direction * (size * std::f32::consts::FRAC_1_SQRT_2);
        let b = center + direction.rot90() * (size * std::f32::consts::FRAC_1_SQRT_2);
        corners.push(a);
        for j in 1..9 {
            let pin = a.lerp(b, j as f32 / 9.);
            p.line_segment([pin, pin + (direction + direction.rot90()) * 2.5], Stroke::new(1.5_f32, METAL));
        }
    }
    p.add(Shape::convex_polygon(corners, DARK, Stroke::new(1_f32, rgb(0x526368))));
}
