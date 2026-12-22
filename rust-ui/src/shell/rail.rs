//! The narrow icon rail that selects a sidebar section.
use super::*;

// egui rounds rectangle radii to whole points. Sample each half-point corner
// at its two tangents and midpoint so the folder and rectangles match.
pub(super) fn rail_outline(corners: &[Pos2], stroke: Stroke) -> Shape {
    pub(super) const RADIUS: f32 = 0.5;
    let n = corners.len();
    let mut path = Vec::with_capacity(3 * n);
    for (i, &corner) in corners.iter().enumerate() {
        let a = (corners[(i + n - 1) % n] - corner).normalized();
        let b = (corners[(i + 1) % n] - corner).normalized();
        // The folder tab has two 45-degree turns. All other turns are 90 degrees.
        let trim = if a.dot(b) < -0.5 { RADIUS * (std::f32::consts::SQRT_2 - 1.) } else { RADIUS };
        let center = (a + b).normalized() * trim.hypot(RADIUS);
        path.push(corner + a * trim);
        path.push(corner + center - center.normalized() * RADIUS);
        path.push(corner + b * trim);
    }
    Shape::closed_line(path, stroke)
}

pub(super) fn sidebar_rail(ui: &mut Ui, panes: &mut Panes, parts: bool, reviewing: bool) {
    let rail = ui.max_rect();
    let p = ui.painter();
    p.vline(rail.right() - 0.5, rail.y_range(), SEP);
    if !parts && panes.section == 0 && !reviewing {
        panes.section = 2;
    }
    let buttons = std::array::from_fn::<_, { SECTIONS.len() }, _>(|index| {
        let slot = Rect::from_min_size(rail.min + vec2(0., 3. + index as f32 * RAIL), Vec2::splat(RAIL));
        let enabled = !reviewing && (index != 0 || parts);
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let res = ui.interact(slot, Id::new(("sidebar", SECTIONS[index])), sense);
        if enabled && res.clicked() {
            panes.layout.left = !panes.layout.left || panes.section != index;
            panes.section = index;
        }
        (res, enabled)
    });
    for (index, (res, enabled)) in buttons.into_iter().enumerate() {
        let slot = res.rect;
        let name = SECTIONS[index];
        let selected = enabled && panes.layout.left && panes.section == index;
        res.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, enabled && ui.is_enabled(), selected, name)
        });
        let hot = enabled && (res.hovered() || res.has_focus());
        if selected || hot {
            p.rect(
                slot.shrink(5.),
                2.,
                if hot { BORDER } else { rgb(0x292a2d) },
                BUTTON_BORDER,
                StrokeKind::Inside,
            );
        }
        if selected {
            p.rect_filled(Rect::from_center_size(slot.left_center() + vec2(1., 0.), vec2(2., 24.)), 1., INK);
        }
        let stroke = Stroke::new(
            1.6_f32,
            if !enabled {
                rgb(0x66696e)
            } else if selected || hot {
                Color32::WHITE
            } else {
                MUTED
            },
        );
        let at = |x, y| slot.center() + vec2(x, y);
        match index {
            0 => {
                p.add(rail_outline(&[at(-6.5, -6.5), at(6.5, -6.5), at(6.5, 6.5), at(-6.5, 6.5)], stroke));
                p.circle_filled(at(-3., -3.), 1.3, stroke.color);
                for d in [-4., 0., 4.] {
                    for sign in [-1., 1.] {
                        p.line_segment([at(d, sign * 6.), at(d, sign * 10.)], stroke);
                        p.line_segment([at(sign * 6., d), at(sign * 10., d)], stroke);
                    }
                }
            }
            1 => {
                p.add(rail_outline(&[at(-10., -9.), at(10., -9.), at(10., 4.), at(-10., 4.)], stroke));
                p.line_segment([at(0., 4.), at(0., 8.5)], stroke);
                p.line_segment([at(-5., 8.5), at(5., 8.5)], stroke);
                p.add(Shape::line(
                    vec![at(-7., 0.), at(-3., 0.), at(-3., -5.), at(3., -5.), at(3., 0.), at(7., 0.)],
                    stroke,
                ));
            }
            LIBRARIES => {
                // Two books on a shelf and one leaning against them.
                for x in [-9.5, -3.5] {
                    p.add(rail_outline(&[at(x, -9.), at(x + 5., -9.), at(x + 5., 9.), at(x, 9.)], stroke));
                    p.line_segment([at(x, -4.5), at(x + 5., -4.5)], stroke);
                }
                p.add(rail_outline(&[at(3., -6.8), at(7.4, -8.2), at(11.6, 7.6), at(7.2, 9.)], stroke));
            }
            DEBUGGER => {
                // A bug, seen from above.
                let body = Rect::from_center_size(at(0., 2.), vec2(10., 14.));
                p.rect_stroke(body, 5., stroke, StrokeKind::Middle);
                p.line_segment([at(-4., -1.5), at(4., -1.5)], stroke);
                p.line_segment([at(0., -1.5), at(0., 9.)], stroke);
                for side in [-1., 1.] {
                    p.line_segment([at(side * 1.5, -5.), at(side * 4., -9.5)], stroke);
                    p.line_segment([at(side * 5., 3.), at(side * 9.5, 3.)], stroke);
                    p.line_segment([at(side * 4.8, -0.5), at(side * 9., -4.)], stroke);
                    p.line_segment([at(side * 4.8, 6.), at(side * 9., 9.)], stroke);
                }
            }
            _ => {
                p.add(rail_outline(
                    &[at(-10., -8.), at(-3., -8.), at(0., -5.), at(10., -5.), at(10., 8.), at(-10., 8.)],
                    stroke,
                ));
                p.line_segment([at(-10., -1.), at(10., -1.)], stroke);
            }
        }
        if enabled {
            res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name);
        } else {
            res.on_hover_text(if reviewing {
                "Finish reviewing changes first"
            } else {
                "Parts · Available while editing wiring"
            });
        }
    }
    if reviewing {
        let slot = Rect::from_min_size(rail.min + vec2(0., 3. + SECTIONS.len() as f32 * RAIL), Vec2::splat(RAIL));
        let changes = flat(ui, slot.shrink(5.), "", panes.layout.left);
        text(ui.painter(), slot.center(), Align2::CENTER_CENTER, "±", 19., INK);
        if changes.on_hover_text("Changes").clicked() {
            panes.layout.left = !panes.layout.left;
        }
    }
}
