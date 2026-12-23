//! Create or rename a project file.
use crate::{
    App,
    theme::{self, INK, MUTED, dialog_button, dialog_header, rgb, text},
};
use eframe::egui::*;

impl App {
    pub(super) fn file_name_dialog(
        &mut self,
        ui: &mut Ui,
        original: Option<&str>,
        name: &mut String,
        error: &mut String,
        focus: &mut bool,
    ) -> bool {
        let rename = original.is_some();
        ui.set_width(408.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, ui.available_width(), 39.);
        let p = ui.painter();
        let at = |x: f32, y| header.left_center() + vec2(14. + x, y);
        let stroke = Stroke::new(1.35_f32, MUTED);
        p.add(Shape::closed_line(
            vec![at(2., -7.5), at(9., -7.5), at(14., -2.5), at(14., 7.5), at(2., 7.5)],
            stroke,
        ));
        p.add(Shape::line(vec![at(9., -7.5), at(9., -2.5), at(14., -2.5)], stroke));
        p.line_segment([at(5., 2.), at(11., 2.)], stroke);
        if rename {
            p.line_segment([at(5., 5.), at(11., 5.)], stroke);
        } else {
            p.line_segment([at(8., -1.), at(8., 5.)], stroke);
        }
        text(p, at(26., 0.), Align2::LEFT_CENTER, if rename { "Rename file" } else { "New file" }, 13., INK);

        Frame::NONE
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(380.);
                let background = ui.painter().add(Shape::Noop);
                let field = ui.add(
                    TextEdit::singleline(name)
                        .frame(false)
                        .hint_text("File name")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 10))
                        .char_limit(256),
                );
                theme::field_hover(ui.painter(), field.rect, &field);
                if std::mem::take(focus) {
                    field.request_focus();
                }
                if field.changed() {
                    error.clear();
                }
                let border = if !error.is_empty() {
                    rgb(0xcf7976)
                } else if field.has_focus() {
                    rgb(0x86898f)
                } else {
                    rgb(0x67696e)
                };
                ui.painter().set(
                    background,
                    epaint::RectShape::new(
                        field.rect,
                        2.,
                        theme::FIELD,
                        Stroke::new(1_f32, border),
                        StrokeKind::Inside,
                    ),
                );
                if !error.is_empty() {
                    ui.add_space(7.);
                    ui.add(Label::new(RichText::new(error.as_str()).size(12.).color(rgb(0xff9794))).wrap());
                }
                ui.add_space(12.);
                let (submit, cancel) = ui
                    .horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let action = if rename { "Rename" } else { "Create" };
                            let submit = dialog_button(ui, action, 73., true, INK).clicked();
                            let cancel = dialog_button(ui, "Cancel", 73., false, MUTED).clicked();
                            (submit, cancel)
                        })
                        .inner
                    })
                    .inner;
                if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
                    return false;
                }
                if !(submit || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    return true;
                }
                let result = if name.is_empty() {
                    Err("Enter a file name.".into())
                } else {
                    self.project.with_file_name(original, name)
                };
                match result {
                    Err(e) => {
                        *error = e.to_string();
                        field.request_focus();
                        true
                    }
                    Ok(new) => {
                        self.panes.clear_selection();
                        self.project = new;
                        self.edited_here();
                        if let Some(old) = original {
                            self.clear_cut(old);
                            self.editor.rename(old, name);
                            for tab in &mut self.panes.tabs {
                                if tab == old {
                                    tab.clone_from(name);
                                }
                            }
                            if self.active == old {
                                self.active.clone_from(name);
                            }
                        } else {
                            self.active.clone_from(name);
                            self.wiring = false;
                        }
                        false
                    }
                }
            })
            .inner
    }
}
