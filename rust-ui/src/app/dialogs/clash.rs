//! Another program changed what the user changed too.
use super::{
    icon::Icon,
    question::{list, note, question},
};
use crate::{
    App,
    app::session::Clash,
    theme::{INK, MUTED, dialog_button, dialog_footer},
};
use eframe::egui::*;

impl App {
    pub(super) fn clash_dialog(&mut self, ui: &mut Ui, clash: &Clash) -> bool {
        ui.set_width(430.);
        question(ui, Icon::Warning, "These files changed here and on disk", |_| {});
        list(ui, &clash.names, |ui, name| {
            ui.add(Label::new(RichText::new(name).color(INK)).truncate());
        });
        note(ui, RichText::new("Changes to other files on disk are loaded either way.").size(12.));
        ui.add_space(8.);
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        let (mine, disk, cancel) = dialog_footer(ui, |ui| {
            let mine = dialog_button(ui, "Keep mine", 96., true, INK);
            let disk = dialog_button(ui, "Use disk version", 146., false, MUTED);
            (
                mine.on_hover_text("Saving then replaces what is on disk").clicked(),
                disk.on_hover_text("Your changes to these files are undone").clicked(),
                dialog_button(ui, "Cancel", 73., false, MUTED).on_hover_text("Decide later (Esc)").clicked(),
            )
        });
        if mine || disk {
            match (self.settle(clash, disk), &clash.save) {
                (Ok(()), Some(after)) => self.after_save(ui.ctx(), after.clone()),
                (result, _) => self.report(result),
            }
        }
        !(mine || disk || cancel || escape)
    }
}
