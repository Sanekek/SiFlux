//! Takes the answer of an AI that is not connected to SiFlux.
use super::{icon::Icon, question::below};
use crate::{
    App,
    theme::{INK, MUTED, dialog_button, dialog_footer, dialog_header, field_hover, text},
};
use eframe::egui::*;

const WIDTH: f32 = 510.;

#[derive(Default)]
pub struct PasteReply {
    pub reply: String,
    error: String,
}

impl App {
    pub(super) fn paste_reply_dialog(&mut self, ui: &mut Ui, paste: &mut PasteReply) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, WIDTH, 39.);
        Icon::Copy.paint(ui.painter(), header.left_center() + vec2(14., -9.));
        text(ui.painter(), header.left_center() + vec2(40., 0.), Align2::LEFT_CENTER, "Paste AI reply", 13., INK);
        Frame::NONE.inner_margin(14).show(ui, |ui| self.paste_reply_body(ui, paste)).inner
    }

    fn paste_reply_body(&mut self, ui: &mut Ui, paste: &mut PasteReply) -> bool {
        ui.set_width(WIDTH - 28.);
        let field = ScrollArea::vertical().max_height(280.).show(ui, |ui| {
            let edit = TextEdit::multiline(&mut paste.reply)
                .char_limit(1_000_000)
                .code_editor()
                .hint_text("{\"summary\": …, \"files\": […], …}")
                .desired_width(f32::INFINITY)
                .desired_rows(9);
            let field = ui.add(edit);
            field_hover(ui.painter(), field.rect, &field);
            if ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
            field
        });
        if field.inner.changed() {
            paste.error.clear();
        }
        if paste.error.is_empty() {
            below(ui, "The reply as JSON. It can change files and wiring.", false);
        } else {
            below(ui, &paste.error, true);
        }
        ui.add_space(14.);
        let (apply, cancel) = dialog_footer(ui, |ui| {
            let apply = ui.add_enabled_ui(!paste.reply.trim().is_empty(), |ui| {
                dialog_button(ui, "Apply", 73., true, INK).clicked()
            });
            (apply.inner, dialog_button(ui, "Cancel", 73., false, MUTED).clicked())
        });
        if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        if !apply {
            return true;
        }
        if self.monitor.busy() || self.agent.busy() || !self.finish_fields() {
            paste.error = "Wait until the build, run or chat request is done.".into();
            return true;
        }
        paste.error.clear();
        let applied =
            self.project.review(&paste.reply, self.canvas.free).and_then(|(next, edit)| self.accept(next, &edit));
        match applied {
            Ok(()) => self.say_changed("The pasted reply"),
            Err(e) => paste.error = e.to_string(),
        }
        !paste.error.is_empty()
    }
}
