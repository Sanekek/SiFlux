//! Fusion palette and logical geometry from the original SiFlux desktop.
use eframe::egui::*;
pub const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const PANEL: Color32 = rgb(0x1a1b1d);
pub const PAPER: Color32 = rgb(0x131416);
pub const INK: Color32 = rgb(0xe0e1e3);
pub const MUTED: Color32 = rgb(0xadafb4);
pub const BORDER: Color32 = rgb(0x38393c);
pub const FIELD: Color32 = rgb(0x151618);
pub const SEP: Stroke = Stroke {
    width: 1.,
    color: BORDER,
};

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    // Use only fixed system font locations, never fonts selected by a project.
    for path in [
        "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("host".into(), FontData::from_owned(bytes).into());
            for family in [FontFamily::Monospace, FontFamily::Proportional] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .insert(0, "host".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_visuals(Visuals::dark());
    ctx.style_mut(|s| {
        for (style, id) in &mut s.text_styles {
            *id = FontId::monospace(match style {
                TextStyle::Heading => 16.,
                TextStyle::Small => 12.,
                _ => 13.,
            });
        }
        s.spacing.item_spacing = vec2(6., 6.);
        s.spacing.button_padding = vec2(9., 5.);
        s.spacing.interact_size.y = 29.;
        s.visuals.text_alpha_from_coverage = epaint::AlphaFromCoverage::Linear;
        s.visuals.panel_fill = PANEL;
        s.visuals.window_fill = PANEL;
        s.visuals.extreme_bg_color = FIELD;
        s.visuals.faint_bg_color = rgb(0x1c1d20);
        s.visuals.selection.bg_fill = rgb(0x50545a);
        s.visuals.widgets.noninteractive.fg_stroke.color = INK;
        s.visuals.widgets.inactive.fg_stroke.color = INK;
        s.visuals.widgets.noninteractive.bg_stroke = SEP;
        for w in [
            &mut s.visuals.widgets.inactive,
            &mut s.visuals.widgets.hovered,
            &mut s.visuals.widgets.active,
        ] {
            w.corner_radius = 3.into();
            w.bg_stroke = Stroke::new(1_f32, rgb(0x454649));
            w.weak_bg_fill = rgb(0x292a2d);
            w.bg_fill = FIELD;
        }
        s.visuals.widgets.hovered.weak_bg_fill = rgb(0x383a3d);
        s.visuals.widgets.active.weak_bg_fill = rgb(0x343639);
    });
}
pub fn pane(ui: &mut Ui, r: Rect, id: &str) -> Ui {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child
}
pub fn text(p: &Painter, at: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(at, align, s, FontId::monospace(size), color);
}
pub fn flat(ui: &mut Ui, r: Rect, label: &str, on: bool) -> Response {
    let res = ui.interact(r, ui.id().with(label), Sense::click());
    if on || res.hovered() || res.has_focus() {
        ui.painter().rect_filled(r, 3., rgb(0x343639));
    }
    text(
        ui.painter(),
        r.center(),
        Align2::CENTER_CENTER,
        label,
        13.,
        INK,
    );
    res
}
pub fn tab(ui: &mut Ui, x: f32, label: &str, width: f32, on: bool) -> Response {
    let r = Rect::from_min_size(ui.max_rect().min + vec2(x, 0.), vec2(width, 39.));
    let res = ui.interact(r, ui.id().with(label), Sense::click());
    let p = ui.painter();
    p.rect_filled(
        r,
        0.,
        if on {
            PAPER
        } else if res.hovered() {
            rgb(0x292a2d)
        } else {
            rgb(0x1c1d20)
        },
    );
    p.vline(r.right() - 0.5, r.y_range(), SEP);
    if on {
        p.rect_filled(
            Rect::from_min_size(r.min, vec2(width, 2.)),
            0.,
            rgb(0xd6d8db),
        );
    }
    text(
        p,
        r.left_center() + vec2(17., 1.),
        Align2::LEFT_CENTER,
        label,
        13.,
        if on { Color32::WHITE } else { MUTED },
    );
    res
}
pub fn gradient(p: &Painter, r: Rect, from: Color32, to: Color32) {
    let mut mesh = Mesh::default();
    for (point, color) in [
        (r.left_top(), from),
        (r.right_top(), from),
        (r.right_bottom(), to),
        (r.left_bottom(), to),
    ] {
        mesh.colored_vertex(point, color)
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(2, 3, 0);
    p.add(mesh);
}
