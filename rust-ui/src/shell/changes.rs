//! The bar above code and wiring that says what an assistant changed there.
use super::*;

const HEIGHT: f32 = 36.;

#[derive(Clone, Copy)]
pub struct Button {
    pub label: &'static str,
    pub tip: &'static str,
    pub enabled: bool,
}

pub const KEEP: &str = "Keep all";

/// The buttons for all changes at once, in the code and the wiring.
pub fn decisions(can_undo: bool) -> [Button; 2] {
    [
        Button { label: KEEP, tip: "Accept all changes in the code and the wiring", enabled: true },
        Button {
            label: "Undo all",
            tip: "Take all changes in the code and the wiring back. What you changed yourself stays.",
            enabled: can_undo,
        },
    ]
}

/// Buttons go from the left to the right end. Returns the room below and the label of the pressed one.
/// `warning` is a title, what is behind it and its color.
pub fn bar(
    ui: &mut Ui,
    area: Rect,
    label: &str,
    warning: Option<(String, String, Color32)>,
    buttons: &[Button],
) -> (Rect, Option<&'static str>) {
    let (bar, rest) = area.split_top_bottom_at_y(area.top() + HEIGHT);
    ui.painter().rect_filled(bar, 0., rgb(0x1b2420));
    ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, SEP);
    let font = FontId::monospace(12.5);
    let mut right = bar.right() - 10.;
    let mut pressed = None;
    for button in buttons.iter().rev() {
        let width = ui.painter().layout_no_wrap(button.label.into(), font.clone(), INK).size().x + 20.;
        let rect = Rect::from_min_size(pos2(right - width, bar.top() + 5.), vec2(width, 26.));
        right = rect.left() - 5.;
        let widget = eframe::egui::Button::new(RichText::new(button.label).size(12.5));
        let shown = ui.add_enabled_ui(button.enabled, |ui| ui.put(rect, widget)).inner;
        if shown.on_hover_text(button.tip).clicked() {
            pressed = Some(button.label);
        }
    }
    let mut room = Rect::from_min_max(bar.min + vec2(12., 0.), pos2(right - 4., bar.bottom()));
    if let Some((title, details, color)) = warning {
        // The more important one of both if there is little room.
        let title = fit_label(ui.painter(), &title, &font, room.width());
        let shown = ui.painter().text(room.left_center(), Align2::LEFT_CENTER, title, font.clone(), color);
        ui.interact(shown, ui.id().with("problems"), Sense::hover()).on_hover_text(details);
        room.min.x = shown.right() + 14.;
    }
    if room.width() > 30. {
        let line = fit_label(ui.painter(), label, &font, room.width());
        let shown = ui.painter().text(room.left_center(), Align2::LEFT_CENTER, &line, font, INK);
        if line != label {
            ui.interact(shown, ui.id().with("changes"), Sense::hover()).on_hover_text(label);
        }
    }
    (rest, pressed)
}
