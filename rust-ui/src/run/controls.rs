//! Quiet buttons and menus for the bars around the serial output and the plot.
use crate::theme::*;
use eframe::egui::*;

pub(super) const FAINT: Color32 = rgb(0x7d8087);
pub(super) const MARK: Color32 = rgb(0xabc7e6);
pub(super) const BUTTON: Color32 = rgb(0x292a2d);
/// Text of controls and names.
pub(super) const TEXT: f32 = 12.5;

/// A button that stays quiet until the pointer is over it.
pub(super) fn quiet(ui: &mut Ui, name: &str, width: f32, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 26.), Sense::click());
    if on || response.hovered() || response.has_focus() {
        let border = if response.has_focus() { Stroke::new(1.5_f32, MARK) } else { BUTTON_BORDER };
        ui.painter().rect(rect, 2., BUTTON, border, StrokeKind::Inside);
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, on, name));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// The arrow of a button that opens a menu.
pub(super) fn arrow(p: &Painter, center: Pos2, color: Color32) {
    let points = [vec2(-4., -2.), vec2(0., 2.), vec2(4., -2.)].map(|d| center + d).to_vec();
    p.add(Shape::line(points, Stroke::new(1.6_f32, color)));
}

/// A row of a menu.
pub(super) fn row(ui: &mut Ui, label: &str, key: &str, color: Color32) -> bool {
    let response = quiet(ui, label, ui.available_width(), false);
    let rect = response.rect.shrink2(vec2(9., 0.));
    text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, label, TEXT, color);
    text(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, key, TEXT, FAINT);
    response.clicked()
}

pub(super) fn menu(button: &Response, align: RectAlign, width: f32, content: impl FnOnce(&mut Ui)) {
    let frame = Frame::NONE.fill(HEADER).stroke(BUTTON_BORDER).corner_radius(3).inner_margin(5).shadow(Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(0x99),
    });
    Popup::menu(button)
        .align(align)
        .frame(frame)
        .width(width)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(width - 10.);
            ui.spacing_mut().item_spacing.y = 0.;
            content(ui);
        });
}
