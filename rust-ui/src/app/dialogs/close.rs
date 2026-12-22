//! Quit confirmation with an optional save.
use super::Dialog;
use crate::{
    App,
    theme::{INK, MUTED, dialog_button, rgb},
};
use eframe::egui::*;

impl App {
    pub(super) fn close_dialog(&mut self, ui: &mut Ui, ctx: &Context, error: &mut Option<String>) -> bool {
        let dirty = self.dirty();
        let busy = self.monitor.busy() || self.agent.busy();
        let offer_save = dirty || !self.saved;
        ui.set_width(if offer_save || busy || error.is_some() { 402. } else { 260. });
        ui.spacing_mut().item_spacing = vec2(8., 8.);
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(vec2(19., 18.), Sense::hover());
            let at = |x, y| icon.min + vec2(x, y);
            let p = ui.painter();
            let stroke = Stroke::new(1.4_f32, MUTED);
            if offer_save {
                p.add(Shape::closed_line(
                    vec![at(2., 2.), at(13., 2.), at(16., 5.), at(16., 16.), at(2., 16.)],
                    stroke,
                ));
                p.add(Shape::line(vec![at(6., 2.), at(6., 7.), at(12., 7.), at(12., 2.)], stroke));
                p.add(Shape::line(vec![at(5., 16.), at(5., 10.), at(13., 10.), at(13., 16.)], stroke));
            } else {
                p.add(Shape::line(vec![at(9., 2.), at(2., 2.), at(2., 16.), at(9., 16.)], stroke));
                p.line_segment([at(6., 9.), at(16., 9.)], stroke);
                p.add(Shape::line(vec![at(12., 5.), at(16., 9.), at(12., 13.)], stroke));
            }
            let title = if offer_save { "Save changes before quitting?" } else { "Quit SiFlux?" };
            ui.label(RichText::new(title).size(14.).color(INK));
        });
        if offer_save || busy || error.is_some() {
            Frame::NONE.inner_margin(Margin { left: 27, ..Default::default() }).show(ui, |ui| {
                if offer_save {
                    let status = if dirty { "has unsaved changes." } else { "hasn't been saved yet." };
                    ui.add(
                        Label::new(RichText::new(format!("{} {status}", self.project.main())).color(MUTED)).wrap(),
                    );
                }
                if busy {
                    ui.colored_label(Color32::LIGHT_RED, "Active operations will be cancelled.");
                }
                if let Some(message) = error.as_deref() {
                    ui.add(Label::new(RichText::new(message).size(12.5).color(Color32::LIGHT_RED)).wrap());
                }
            });
        }
        ui.add_space(11.);
        let (save, quit, cancel) = ui
            .horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let save = offer_save && dialog_button(ui, "Save and quit", 125., true, INK).clicked();
                    let quit = if offer_save {
                        dialog_button(ui, "Don’t save", 102., false, rgb(0xd8b3ae)).on_hover_text(if dirty {
                            "Quit and keep a recovery draft"
                        } else {
                            "Quit without saving"
                        })
                    } else {
                        dialog_button(ui, "Quit", 73., true, INK)
                    }
                    .clicked();
                    let cancel = dialog_button(ui, "Cancel", 73., false, MUTED)
                        .on_hover_text("Return to SiFlux (Esc)")
                        .clicked();
                    (save, quit, cancel)
                })
                .inner
            })
            .inner;
        let result = if cancel {
            return false;
        } else if quit {
            self.book.recoverable(dirty.then_some(&self.project))
        } else if save {
            if !self.finish_fields() {
                self.notice = "Fix the invalid value before saving".into();
                *error = Some(self.notice.clone());
                return true;
            }
            if !self.saved {
                self.dialog = Some(Dialog::Save(self.project.name.clone(), true));
                return false;
            }
            self.save(None)
        } else {
            return !ctx.input(|i| i.key_pressed(Key::Escape));
        };
        if let Err(e) = result {
            self.notice = e.to_string();
            *error = Some(self.notice.clone());
            return true;
        }
        self.closing = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
        false
    }
}
