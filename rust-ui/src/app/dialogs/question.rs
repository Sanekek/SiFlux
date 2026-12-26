//! What windows that ask something have in common.
use super::icon::Icon;
use crate::theme::{FIELD, INK, MUTED, SEP, dialog_button, dialog_footer, fit_label, rgb};
use eframe::egui::*;

/// The title with its icon, and below it what there is to know.
pub(super) fn question(ui: &mut Ui, icon: Icon, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing = vec2(8., 8.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(19., 18.), Sense::hover());
        icon.paint(ui.painter(), rect.min);
        let title = fit_label(ui.painter(), title, &FontId::monospace(14.), ui.available_width());
        ui.label(RichText::new(title).size(14.).color(INK));
    });
    Frame::NONE.inner_margin(Margin { left: 27, ..Default::default() }).show(ui, body);
}

/// Rows in a frame. Many of them scroll.
pub(super) fn list<T>(ui: &mut Ui, items: &[T], mut show: impl FnMut(&mut Ui, &T)) {
    Frame::NONE.fill(FIELD).stroke(SEP).corner_radius(3).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical().max_height(220.).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (row, item) in items.iter().enumerate() {
                if row > 0 {
                    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), SEP);
                }
                Frame::NONE.inner_margin(Margin::symmetric(11, 6)).show(ui, |ui| show(ui, item));
            }
        });
    });
}

/// One paragraph of a question.
pub(super) fn note(ui: &mut Ui, text: impl Into<RichText>) {
    ui.add(Label::new(text.into().color(MUTED)).wrap());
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
