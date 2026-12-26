//! What windows that ask something have in common.
use crate::theme::{INK, MUTED, dialog_button, dialog_footer, fit_label, rgb};
use eframe::egui::*;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Save,
    Quit,
}

/// The title with its icon, and below it what there is to know.
pub(super) fn question(ui: &mut Ui, icon: Icon, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing = vec2(8., 8.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(19., 18.), Sense::hover());
        let at = |x, y| rect.min + vec2(x, y);
        let p = ui.painter();
        let stroke = Stroke::new(1.4_f32, MUTED);
        match icon {
            Icon::Save => {
                p.add(Shape::closed_line(
                    vec![at(2., 2.), at(13., 2.), at(16., 5.), at(16., 16.), at(2., 16.)],
                    stroke,
                ));
                p.add(Shape::line(vec![at(6., 2.), at(6., 7.), at(12., 7.), at(12., 2.)], stroke));
                p.add(Shape::line(vec![at(5., 16.), at(5., 10.), at(13., 10.), at(13., 16.)], stroke));
            }
            Icon::Quit => {
                p.add(Shape::line(vec![at(9., 2.), at(2., 2.), at(2., 16.), at(9., 16.)], stroke));
                p.line_segment([at(6., 9.), at(16., 9.)], stroke);
                p.add(Shape::line(vec![at(12., 5.), at(16., 9.), at(12., 13.)], stroke));
            }
        }
        let title = fit_label(ui.painter(), title, &FontId::monospace(14.), ui.available_width());
        ui.label(RichText::new(title).size(14.).color(INK));
    });
    Frame::NONE.inner_margin(Margin { left: 27, ..Default::default() }).show(ui, body);
}

/// One paragraph of a question.
pub(super) fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.add(Label::new(RichText::new(text).color(MUTED)).wrap());
}

pub(super) fn failure(ui: &mut Ui, error: Option<&str>) {
    if let Some(error) = error {
        ui.add(Label::new(RichText::new(error).size(12.5).color(Color32::LIGHT_RED)).wrap());
    }
}

/// What to do with unsaved changes.
#[derive(PartialEq)]
pub(super) enum Answer {
    Save,
    Skip,
    Cancel,
}

/// The buttons for that. `skipped` says what happens to the changes that are not saved.
pub(super) fn save_buttons(ui: &mut Ui, save: &str, skipped: &str) -> Option<Answer> {
    ui.add_space(11.);
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    dialog_footer(ui, |ui| {
        let mut answer = escape.then_some(Answer::Cancel);
        if dialog_button(ui, save, 125., true, INK).clicked() {
            answer = Some(Answer::Save);
        }
        if dialog_button(ui, "Don’t save", 102., false, rgb(0xd8b3ae)).on_hover_text(skipped).clicked() {
            answer = Some(Answer::Skip);
        }
        if dialog_button(ui, "Cancel", 73., false, MUTED).on_hover_text("Return to SiFlux (Esc)").clicked() {
            answer = Some(Answer::Cancel);
        }
        answer
    })
}
