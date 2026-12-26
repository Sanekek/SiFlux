//! Questions about libraries.
use super::{
    icon::Icon,
    question::{list, question},
};
use crate::{
    App,
    libraries::Finding,
    theme::{INK, MUTED, dialog_button, dialog_footer, rgb},
};
use eframe::egui::*;

/// The buttons of such a question. Returns whether the user agreed, once they decided.
fn decide(ui: &mut Ui, action: &str, color: Color32) -> Option<bool> {
    ui.add_space(8.);
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    dialog_footer(ui, |ui| {
        let agreed = dialog_button(ui, action, 106., true, color).clicked();
        let cancel = dialog_button(ui, "Cancel", 73., false, MUTED).clicked();
        (agreed || cancel || escape).then_some(agreed && !cancel && !escape)
    })
}

/// Something about a library needs a look. Returns whether to add it, once the user decided.
pub(super) fn unusual(ui: &mut Ui, title: &str, findings: &[Finding]) -> Option<bool> {
    ui.set_width(430.);
    question(ui, Icon::Warning, title, |_| {});
    list(ui, findings, |ui, finding| {
        ui.spacing_mut().item_spacing.y = 2.;
        ui.add(Label::new(RichText::new(&finding.what).color(INK)).wrap());
        ui.add(Label::new(RichText::new(finding.means).size(12.).color(MUTED)).wrap());
    });
    decide(ui, "Add anyway", INK)
}

impl App {
    /// `changes` are the files that differ from the original, and how much.
    pub(super) fn revert_dialog(&mut self, ui: &mut Ui, dir: &str, changes: &[(String, String)]) -> bool {
        ui.set_width(430.);
        let name = self.project.library(dir).map_or(dir, |library| &library.name);
        question(ui, Icon::Revert, &format!("Undo all your changes to {name}?"), |_| {});
        list(ui, changes, |ui, (path, amount)| {
            let row = vec2(ui.available_width(), 17.);
            ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(amount).size(12.).color(MUTED));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(path).color(INK)).truncate());
                });
            });
        });
        let answer = decide(ui, "Revert all", rgb(0xd8b3ae));
        if answer == Some(true) {
            self.revert_library(dir);
        }
        answer.is_none()
    }
}
