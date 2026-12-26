//! Another program changed what the user changed too.
use super::{
    icon::Icon,
    question::{note, question},
};
use crate::{
    App,
    app::session::Clash,
    theme::{FIELD, INK, MUTED, SEP, dialog_button, dialog_footer},
};
use eframe::egui::*;

impl App {
    pub(super) fn clash_dialog(&mut self, ui: &mut Ui, clash: &Clash) -> bool {
        ui.set_width(430.);
        question(ui, Icon::Warning, "These files changed here and on disk", |_| {});
        Frame::NONE.fill(FIELD).stroke(SEP).corner_radius(3).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            ScrollArea::vertical().max_height(208.).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (row, name) in clash.names.iter().enumerate() {
                    if row > 0 {
                        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), SEP);
                    }
                    Frame::NONE.inner_margin(Margin::symmetric(11, 6)).show(ui, |ui| {
                        ui.add(Label::new(RichText::new(name).color(INK)).truncate());
                    });
                }
            });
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
            let result = self.settle(clash, disk);
            self.report(result);
        }
        !(mine || disk || cancel || escape)
    }
}
