//! Small pieces shared by the library list and the open library.
use super::*;

/// A line of facts: text on the left, a short state or version on the right.
pub(super) fn pair(ui: &mut Ui, left: &str, right: &str, color: Color32) {
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::hover());
    let p = ui.painter().clone();
    let font = FontId::monospace(11.5);
    let galley = p.layout_no_wrap(right.to_owned(), font.clone(), color);
    let at = Rect::from_min_max(pos2(rect.right() - galley.size().x, rect.top()), rect.max);
    let shown = fit_label(&p, left, &font, (at.left() - rect.left() - 8.).max(16.));
    if shown != left {
        res.on_hover_text(left);
    }
    text(&p, rect.left_center(), Align2::LEFT_CENTER, &shown, 11.5, MUTED);
    p.galley(at.min + vec2(0., (LINE - galley.size().y) / 2.), galley, color);
}

/// Calm text link: muted or ink by default, shifting to teal on hover.
pub(super) fn quiet_link(ui: &mut Ui, label: &str, hint: &str, external: bool) -> bool {
    let font = FontId::monospace(11.5);
    let suffix = if external { " ↗" } else { "" };
    let shown = fit_label(ui.painter(), &format!("{label}{suffix}"), &font, ui.available_width());
    let base = if external { INK } else { DIM };
    let galley = ui.painter().layout_no_wrap(shown.clone(), font.clone(), base);
    let (rect, res) = ui.allocate_exact_size(vec2(galley.size().x, LINE), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, label));
    let hot = res.hovered() || res.has_focus();
    let color = if hot { if external { TEAL } else { INK } } else { base };
    let galley = ui.painter().layout_no_wrap(shown, font, color);
    ui.painter().galley(rect.min + vec2(0., (LINE - galley.size().y) / 2.), galley, color);
    if external || hot {
        let line = if hot { color } else { rgb(0x4e5159) };
        ui.painter().hline(rect.x_range(), rect.bottom() - 2., Stroke::new(1_f32, line));
    }
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    if hint.is_empty() { res } else { res.on_hover_text(hint) }.clicked()
}

pub(super) fn fact(ui: &mut Ui, label: &str, value: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(64., LINE), Sense::hover());
        text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, label, 11.5, DIM);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 1.;
            value(ui);
        });
    });
}

/// Quiet outlined text button used for everyday project actions.
pub(super) fn quiet_button(ui: &mut Ui, label: &str, hint: &str) -> Response {
    let font = FontId::monospace(12.);
    let w = (ui.painter().layout_no_wrap(label.to_owned(), font.clone(), INK).size().x + 18.).ceil();
    let (rect, mut res) = ui.allocate_exact_size(vec2(w, 26.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let active = res.is_pointer_button_down_on();
    let (fill, stroke, fg) = if active {
        (rgb(0x2e3036), BUTTON_BORDER, Color32::WHITE)
    } else if hot {
        (rgb(0x26282c), BUTTON_BORDER, INK)
    } else {
        (Color32::TRANSPARENT, Stroke::new(1_f32, QUIET_BORDER), MUTED)
    };
    ui.painter().rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(ui.painter(), rect.center(), Align2::CENTER_CENTER, label, 12., fg);
    if hint.is_empty() { res } else { res.on_hover_text(hint) }
}

/// Three-dot overflow trigger painted with vectors so it never depends on host glyphs.
pub(super) fn overflow_button(ui: &mut Ui, id: &str, hint: &str) -> Response {
    let (rect, mut res) = ui.allocate_exact_size(Vec2::splat(26.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    let hot = res.hovered() || res.has_focus() || Popup::is_id_open(ui.ctx(), ui.id().with(id));
    if hot {
        ui.painter().rect(rect, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
    }
    let color = if hot { Color32::WHITE } else { MUTED };
    for dx in [-4.5_f32, 0., 4.5] {
        ui.painter().circle_filled(rect.center() + vec2(dx, 0.), 1.35, color);
    }
    res
}

/// Pinned amber warning banner so board and retirement notices never hide.
pub(super) fn warn_banner(ui: &mut Ui, message: &str) {
    Frame::new()
        .fill(AMBER_BG)
        .stroke(Stroke::new(1_f32, AMBER_BORDER))
        .corner_radius(2)
        .inner_margin(Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(message).size(11.5).color(AMBER)).wrap());
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IncludeAction {
    None,
    Insert,
    Copy,
}

/// Recessed `#include <Header.h>` bar with an Insert action (installed) or Copy action (catalog).
pub(super) fn include_snippet(
    ui: &mut Ui,
    header: &str,
    installed: bool,
    in_sketch: bool,
    copied: bool,
) -> IncludeAction {
    let (rect, row_res) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    let p = ui.painter().clone();
    p.rect(rect, 2., PAPER, Stroke::new(1_f32, SNIPPET_BORDER), StrokeKind::Inside);

    let full = format!("#include <{header}>");
    let small = FontId::monospace(11.);
    let mut out = IncludeAction::None;
    let right_limit = if installed && in_sketch {
        let label = "✓ in sketch";
        let g = p.layout_no_wrap(label.into(), small, DIM);
        let x = rect.right() - 8. - g.size().x;
        p.galley(pos2(x, rect.center().y - g.size().y * 0.5), g, DIM);
        x - 8.
    } else {
        let (label, primary, hint) = if installed {
            ("Insert", true, format!("Add {full} to sketch"))
        } else if copied {
            ("✓ Copied", false, format!("Copy {full} again"))
        } else {
            ("Copy", false, format!("Copy {full}"))
        };
        let btn_w = (p.layout_no_wrap(label.into(), small.clone(), INK).size().x + 14.).ceil();
        let btn = Rect::from_min_size(pos2(rect.right() - 5. - btn_w, rect.center().y - 10.), vec2(btn_w, 20.));
        let res = ui
            .interact(btn, ui.id().with(("inc", header, label)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint);
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, format!("{label} {header}")));
        let hot = res.hovered() || res.has_focus();
        let active = res.is_pointer_button_down_on();
        let (fill, stroke, fg) = if primary {
            ChatBtnStyle::Primary.colors(hot, active, true)
        } else if active {
            (rgb(0x2e3036), BUTTON_BORDER, Color32::WHITE)
        } else if hot {
            (rgb(0x26282c), BUTTON_BORDER, INK)
        } else {
            (Color32::TRANSPARENT, Stroke::new(1_f32, QUIET_BORDER), if copied { TEAL } else { MUTED })
        };
        p.rect(btn, 2., fill, stroke, StrokeKind::Inside);
        text(&p, btn.center(), Align2::CENTER_CENTER, label, 11., fg);
        if res.clicked() {
            out = if installed { IncludeAction::Insert } else { IncludeAction::Copy };
        }
        btn.left() - 8.
    };

    let code_font = FontId::monospace(11.5);
    let left = rect.left() + 9.;
    let avail = (right_limit - left).max(20.);
    let kw = "#include ";
    let kw_w = p.layout_no_wrap(kw.into(), code_font.clone(), DIM).size().x;
    let angle = format!("<{header}>");
    if avail > kw_w + 24. {
        let shown = fit_label(&p, &angle, &code_font, avail - kw_w);
        if shown != angle {
            row_res.on_hover_text(&full);
        }
        text(&p, pos2(left, rect.center().y), Align2::LEFT_CENTER, kw, 11.5, DIM);
        text(&p, pos2(left + kw_w, rect.center().y), Align2::LEFT_CENTER, &shown, 11.5, INK);
    } else {
        let shown = fit_label(&p, &angle, &code_font, avail);
        row_res.on_hover_text(&full);
        text(&p, pos2(left, rect.center().y), Align2::LEFT_CENTER, &shown, 11.5, INK);
    }
    out
}

/// Collapsible section row inside an open library (e.g. Examples, Details).
pub(super) fn drawer_header(ui: &mut Ui, label: &str, summary: &str, open: bool) -> bool {
    let (rect, mut res) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, open, label));
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1_f32, DIVIDER));
    let hot = res.hovered() || res.has_focus();
    let tri = rect.left_center() + vec2(4., 1.);
    let d = if open { vec2(0., 3.5) } else { vec2(3.5, 0.) };
    p.add(Shape::convex_polygon(
        vec![tri + d * 0.5, tri - d * 0.5 + d.rot90(), tri - d * 0.5 - d.rot90()],
        if hot { INK } else { DIM },
        Stroke::NONE,
    ));
    let label_color = if hot { INK } else { MUTED };
    let label_w = p
        .text(rect.left_center() + vec2(15., 1.), Align2::LEFT_CENTER, label, FontId::monospace(11.5), label_color)
        .width();
    if !summary.is_empty() {
        let sum_font = FontId::monospace(11.);
        let room = (rect.width() - 15. - label_w - 14.).max(0.);
        if room > 24. {
            let shown = fit_label(p, summary, &sum_font, room);
            text(p, rect.right_center() + vec2(0., 1.), Align2::RIGHT_CENTER, &shown, 11., DIM);
        }
    }
    res.clicked()
}

/// Calm example row: sketch name on the left, board folder tag on the right.
pub(super) fn example_row(ui: &mut Ui, name: &str) -> bool {
    let (rect, mut res) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("Open {name} in the editor"));
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    let p = ui.painter();
    let hot = res.hovered() || res.has_focus();
    if hot {
        p.rect_filled(rect, 2., rgb(0x25272c));
    }
    let (board, sketch) = match name.rsplit_once('/') {
        Some((prefix, tail)) => (prefix.split('/').next_back().unwrap_or(prefix), tail),
        None => ("", name),
    };
    let tag = match (board.is_empty(), hot) {
        (false, true) => format!("{board} →"),
        (false, false) => board.to_owned(),
        (true, true) => "→".into(),
        (true, false) => String::new(),
    };
    let tag_font = FontId::monospace(10.5);
    let tag_w = if tag.is_empty() {
        0.
    } else {
        let color = if hot { TEAL } else { DIM };
        p.text(rect.right_center() - vec2(6., 0.), Align2::RIGHT_CENTER, &tag, tag_font, color).width() + 10.
    };
    let name_font = FontId::monospace(11.5);
    let shown = fit_label(p, sketch, &name_font, (rect.width() - 12. - tag_w).max(20.));
    text(
        p,
        rect.left_center() + vec2(6., 0.),
        Align2::LEFT_CENTER,
        &shown,
        11.5,
        if hot { Color32::WHITE } else { INK },
    );
    res.clicked()
}

/// A small square button with a painted icon.
pub(super) fn icon(ui: &mut Ui, center: Pos2, id: &str, hint: &str, on: bool) -> (Response, Color32) {
    let rect = Rect::from_center_size(center, Vec2::splat(26.));
    let res = ui.interact(rect, ui.id().with(id), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    let hot = on || res.hovered() || res.has_focus();
    if hot {
        ui.painter().rect(rect, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
    }
    let color = if on {
        TEAL
    } else if hot {
        Color32::WHITE
    } else {
        MUTED
    };
    (res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint), color)
}

pub(super) fn cross(p: &Painter, center: Pos2, arm: Vec2, stroke: Stroke) {
    for d in [arm, arm.rot90()] {
        p.line_segment([center - d, center + d], stroke);
    }
}
