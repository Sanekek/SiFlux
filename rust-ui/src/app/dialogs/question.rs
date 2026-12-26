//! What windows that ask something have in common.
use super::icon::Icon;
use crate::theme::{FIELD, INK, MUTED, SEP, dialog_button, dialog_footer, field_hover, fit_label, rgb};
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

/// A text field that shows whether its text was wrong. Typing clears that.
pub(super) fn field(ui: &mut Ui, edit: TextEdit, focus: bool, error: &mut String) -> Response {
    let background = ui.painter().add(Shape::Noop);
    let edit = edit.frame(false).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 10));
    let field = ui.add(edit);
    field_hover(ui.painter(), field.rect, &field);
    if focus {
        field.request_focus();
    }
    if field.changed() {
        error.clear();
    }
    let border = rgb(match () {
        () if !error.is_empty() => 0xcf7976,
        () if field.has_focus() => 0x86898f,
        () => 0x67696e,
    });
    let stroke = Stroke::new(1_f32, border);
    ui.painter().set(background, epaint::RectShape::new(field.rect, 2., FIELD, stroke, StrokeKind::Inside));
    field
}

/// The small line below a field.
pub(super) fn below(ui: &mut Ui, line: &str, error: bool) -> Response {
    let color = rgb(if error { 0xff9794 } else { 0x8b9098 });
    ui.add_space(7.);
    let label = Label::new(RichText::new(line).size(12.).color(color));
    ui.add(if error { label.wrap() } else { label.truncate() })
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
