//! What SiFlux is, who owns it and its license.
use super::Dialog;
use crate::{
    App, licenses,
    theme::{self, INK, MUTED, dialog_button, dialog_close, dialog_header},
};
use eframe::egui::*;

const WIDTH: f32 = 420.;
const SOURCE: &str = "https://github.com/Sanekek/SiFlux";
/// The GPL asks for all of this.
const NOTICE: &str = concat!(
    "© ",
    env!("SIFLUX_COPYRIGHT_YEARS"),
    " Shtaruolis Oleksandr\nFree software, GNU GPL 3 or later. No warranty."
);

impl App {
    pub(super) fn about_dialog(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 0.;
        let header = dialog_header(ui, WIDTH, 39.);
        theme::text(
            ui.painter(),
            header.left_center() + vec2(14., 0.),
            Align2::LEFT_CENTER,
            "About SiFlux",
            13.,
            INK,
        );
        let closed = dialog_close(ui, header, "Close").clicked();
        Frame::NONE.inner_margin(Margin { left: 14, right: 14, top: 16, bottom: 18 }).show(ui, |ui| {
            ui.set_width(WIDTH - 28.);
            ui.spacing_mut().item_spacing = vec2(8., 12.);
            let mut name = text::LayoutJob::default();
            name.append("SiFlux", 0., TextFormat::simple(FontId::monospace(19.), INK));
            name.append(env!("CARGO_PKG_VERSION"), 10., TextFormat::simple(FontId::monospace(13.), MUTED));
            ui.label(name);
            ui.label(RichText::new(NOTICE).size(13.).line_height(Some(20.)).color(MUTED));
        });
        let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), Sense::hover());
        ui.painter().hline(line.x_range(), line.center().y, theme::SEP);
        Frame::NONE.inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
            ui.set_width(WIDTH - 28.);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                if dialog_button(ui, "Licenses", 84., false, INK).clicked() {
                    self.dialog = Some(Dialog::Licenses(licenses::Window::new()));
                }
                if dialog_button(ui, "GitHub", 72., false, INK).on_hover_text(SOURCE).clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(SOURCE));
                }
            });
        });
        !closed && self.dialog.is_none() && !ui.input(|i| i.key_pressed(Key::Escape))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_notice_embeds_valid_copyright_years() {
        let years = env!("SIFLUX_COPYRIGHT_YEARS");
        assert!(years == "2026" || years.starts_with("2026–"), "unexpected copyright years: {years}");
        if let Some(end) = years.strip_prefix("2026–") {
            let year: u32 = end.parse().expect("end year must be numeric");
            assert!(year >= 2027, "expected end year >= 2027, got {year}");
        }
        assert!(NOTICE.starts_with(&format!("© {years} Shtaruolis Oleksandr\n")));
        assert!(NOTICE.contains("GNU GPL 3 or later"));
    }
}
