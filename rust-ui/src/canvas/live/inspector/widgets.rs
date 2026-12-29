//! Shared painting helpers for pin inspector scrub bars, toggles, drawer buttons and headers.
use super::*;

/// Paints a single-row A2 bar (filled left-to-right with bottom accent line).
/// When `interactive` is false, paints without consuming pointer hover so the parent row keeps its hitbox.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_scrub_bar(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    share: f32,
    left_label: Option<&str>,
    right_label: &str,
    interactive: bool,
    tooltip: &str,
) -> (Option<Response>, Option<f32>) {
    let mut res = if interactive {
        let r = ui.interact(rect, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
        r.widget_info(|| WidgetInfo::labeled(WidgetType::Slider, true, right_label));
        Some(r)
    } else {
        None
    };

    let hovered = res.as_ref().is_some_and(|r| r.hovered() || r.has_focus());
    let active = res.as_ref().is_some_and(|r| r.dragged() || r.is_pointer_button_down_on());
    let p = ui.painter();
    let border = if active {
        Stroke::new(1_f32, FOCUS)
    } else if hovered {
        Stroke::new(1_f32, rgb(0x6b7280))
    } else {
        BUTTON_BORDER
    };
    p.rect(rect, 2., FIELD, border, StrokeKind::Inside);

    let inner = rect.shrink(1.);
    let clamped = share.clamp(0., 1.);
    let fill_w = inner.width() * clamped;
    if fill_w > 0.5 {
        let fill_rect = Rect::from_min_size(inner.min, vec2(fill_w, inner.height()));
        p.rect_filled(fill_rect, 0., FOCUS.gamma_multiply(0.18));
        p.rect_filled(
            Rect::from_min_max(
                pos2(inner.left(), inner.bottom() - 2.),
                pos2(inner.left() + fill_w, inner.bottom()),
            ),
            0.,
            FOCUS,
        );
    }

    let right_w = p.layout_no_wrap(right_label.to_owned(), FontId::monospace(11.5), FOCUS).size().x;
    let show_left = left_label.filter(|left| {
        let left_w = p.layout_no_wrap((*left).to_owned(), FontId::monospace(10.5), MUTED).size().x;
        left_w + right_w + 16. <= inner.width()
    });
    let clip = p.with_clip_rect(inner.intersect(ui.clip_rect()));
    if let Some(left) = show_left {
        text(&clip, pos2(inner.left() + 5., rect.center().y), Align2::LEFT_CENTER, left, 10.5, MUTED);
    }
    text(&clip, pos2(inner.right() - 5., rect.center().y), Align2::RIGHT_CENTER, right_label, 11.5, FOCUS);

    let mut next_share = if let Some(r) = &res
        && (r.dragged() || r.clicked() || r.is_pointer_button_down_on())
    {
        r.interact_pointer_pos().map(|pos| ((pos.x - inner.left()) / inner.width().max(1.)).clamp(0., 1.))
    } else {
        None
    };
    if next_share.is_none()
        && let Some(r) = &res
        && r.has_focus()
    {
        let step = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 0.02 };
        if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
            next_share = Some((clamped - step).clamp(0., 1.));
        } else if ui.input(|i| i.key_pressed(Key::ArrowRight)) {
            next_share = Some((clamped + step).clamp(0., 1.));
        }
    }
    if !tooltip.is_empty() {
        res = res.map(|r| r.on_hover_text(tooltip));
    }
    (res, next_share)
}

/// Paints a compact inline toggle button (blueish when active, quiet outline when idle).
pub(super) fn paint_inline_toggle(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    label: &str,
    active: bool,
    tooltip: &str,
) -> Response {
    let res =
        ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tooltip);
    res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, label));
    let hovered = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = if active {
        (
            FOCUS.gamma_multiply(if hovered { 0.24 } else { 0.16 }),
            Stroke::new(1_f32, FOCUS.gamma_multiply(if hovered { 0.75 } else { 0.55 })),
            FOCUS,
        )
    } else if hovered {
        (BTN_HOVER, Stroke::new(1_f32, rgb(0x5c5f66)), INK)
    } else {
        (BTN_BG, BUTTON_BORDER, MUTED)
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11., fg);
    res
}

pub(super) fn paint_drawer_button(ui: &mut Ui, label: &str, accent: bool, wave: bool) -> Response {
    let font = FontId::monospace(11.);
    let text_w = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), INK).size().x;
    let icon_w = if wave { 17. } else { 0. };
    let w = (text_w + icon_w + 14.).ceil();
    let (rect, res) = ui.allocate_exact_size(vec2(w, 22.), Sense::click());
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hovered = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = if accent {
        (
            FOCUS.gamma_multiply(if hovered { 0.18 } else { 0.10 }),
            Stroke::new(1_f32, FOCUS.gamma_multiply(if hovered { 0.65 } else { 0.42 })),
            FOCUS,
        )
    } else if hovered {
        (BTN_HOVER, Stroke::new(1_f32, rgb(0x5c5f66)), Color32::WHITE)
    } else {
        (BTN_BG, BUTTON_BORDER, INK)
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    let mut x = rect.left() + 7.;
    if wave {
        paint_wave_icon(p, pos2(x + 6., rect.center().y), fg);
        x += 17.;
    }
    text(p, pos2(x, rect.center().y), Align2::LEFT_CENTER, label, 11., fg);
    res
}

pub(super) fn paint_group_header(ui: &mut Ui, title: &str, count: usize, open: Option<bool>) -> bool {
    ui.add_space(5.);
    let w = ui.available_width();
    let (rect, res) =
        ui.allocate_exact_size(vec2(w, 20.), if open.is_some() { Sense::click() } else { Sense::hover() });
    let prefix = match open {
        Some(true) => "− ",
        Some(false) => "+ ",
        None => "",
    };
    let full = format!("{prefix}{title}");
    if open.is_some() {
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &full));
    }
    let res = if open.is_some() { res.on_hover_cursor(CursorIcon::PointingHand) } else { res };
    let color = if open.is_some() && (res.hovered() || res.has_focus()) { MUTED } else { DIM };
    let p = ui.painter();
    let font = FontId::monospace(10.5);
    let count_str = count.to_string();
    let count_w = p.layout_no_wrap(count_str.clone(), font.clone(), DIM).size().x;
    let max_title_w = (rect.width() - count_w - 16.).max(20.);
    let shown = fit_label(p, &full, &font, max_title_w);
    text(p, pos2(rect.left() + 4., rect.center().y), Align2::LEFT_CENTER, &shown, 10.5, color);
    text(p, pos2(rect.right() - 4., rect.center().y), Align2::RIGHT_CENTER, &count_str, 10.5, DIM);
    res.clicked()
}
