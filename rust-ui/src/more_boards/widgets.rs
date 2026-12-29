//! Reusable row, card, heading and button widgets for the More boards dialog.
use super::*;

/// The boards that SiFlux has without adding anything.
pub(super) fn built_in(offer: &Offer) -> Option<Family> {
    match (offer.packager.as_str(), offer.architecture.as_str()) {
        ("arduino", "avr") => Some(Family::Avr),
        ("esp32", "esp32") => Some(Family::Esp32),
        ("esp8266", "esp8266") => Some(Family::Esp8266),
        _ => None,
    }
}

pub(super) fn titled_header(ui: &mut Ui, closable: bool) -> bool {
    let header = dialog_header(ui, WIDTH, 40.);
    paint_plus(ui.painter(), header.left_center() + vec2(ICON_X, 0.), 11., MUTED);
    text(ui.painter(), header.left_center() + vec2(TEXT_X, 0.), Align2::LEFT_CENTER, "More boards", 13., INK);
    closable && dialog_close(ui, header, "Close (Esc)").clicked()
}

pub(super) fn blocked(ui: &mut Ui, app: &mut App, why: &str) -> bool {
    let closed = titled_header(ui, true);
    let mut keep = !closed && !ui.input(|i| i.key_pressed(Key::Escape));
    Frame::NONE.inner_margin(16).show(ui, |ui| {
        ui.set_width(WIDTH - 32.);
        ui.add(Label::new(RichText::new(why).size(12.5).color(MUTED)).wrap());
    });
    let top = ui.cursor().top();
    let frame = Frame::NONE
        .fill(FIELD)
        .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
        .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(WIDTH - 28., 25.), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                if quiet_button(ui, "Compiler setup", 126., true, true).clicked() {
                    app.dialog = Some(Dialog::Setup(Box::new(setup::Status::new(&app.book))));
                    keep = false;
                }
                keep &= !quiet_button(ui, "Close", 62., true, false).clicked();
            });
        });
    ui.painter().hline(frame.response.rect.x_range(), top + 0.5, Stroke::new(1_f32, rgb(0x2b2d31)));
    keep
}

pub(super) fn platform_heading(ui: &mut Ui, name: &str, pill: &str, pill_bg: Color32, pill_fg: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let pill_w =
            (ui.painter().layout_no_wrap(pill.into(), FontId::monospace(10.), pill_fg).size().x + 12.).ceil();
        let font = FontId::monospace(13.5);
        let max_name_w = (ui.available_width() - pill_w - 8.).max(60.);
        let shown = fit_label(ui.painter(), name, &font, max_name_w);
        let elided = shown != name;
        let name_res = ui.label(RichText::new(shown).size(13.5).color(Color32::WHITE));
        if elided {
            name_res.on_hover_text(name);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(pill_w, 18.), Sense::hover());
            ui.painter().rect_filled(rect, 2., pill_bg);
            text(ui.painter(), rect.center(), Align2::CENTER_CENTER, pill, 10., pill_fg);
        });
    });
}

pub(super) fn boards_card<'a>(ui: &mut Ui, names: impl Iterator<Item = &'a str>) {
    let names: Vec<_> = names.collect();
    if names.is_empty() {
        return;
    }
    Frame::NONE
        .fill(PAPER)
        .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            ui.label(RichText::new(format!("Boards · {}", names.len())).size(11.).color(rgb(0x7c7f86)));
            let max_w = ui.available_width();
            let font = FontId::monospace(11.);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5., 5.);
                for name in names {
                    let shown = fit_label(ui.painter(), name, &font, (max_w - 14.).max(20.));
                    let elided = shown != name;
                    let galley = ui.painter().layout_no_wrap(shown, font.clone(), rgb(0xcfd1d5));
                    let chip_size = vec2((galley.size().x + 14.).ceil().min(max_w), (galley.size().y + 6.).ceil());
                    let (rect, res) = ui.allocate_exact_size(chip_size, Sense::hover());
                    let p = ui.painter();
                    p.rect(rect, 2., rgb(0x1c1e22), Stroke::new(1_f32, rgb(0x2a2c32)), StrokeKind::Inside);
                    p.galley(
                        pos2(rect.left() + 7., rect.center().y - galley.size().y / 2.),
                        galley,
                        rgb(0xcfd1d5),
                    );
                    if elided {
                        res.on_hover_text(name);
                    }
                }
            });
        });
}

pub(super) fn platform_row(ui: &mut Ui, row: &Row, selected: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, &row.name));
    if !ui.is_rect_visible(r) {
        return response;
    }
    let p = ui.painter();
    if selected || response.hovered() || response.has_focus() {
        p.rect_filled(r, 0., if selected { HOT } else { rgb(0x222429) });
    }
    if response.has_focus() {
        p.rect_stroke(r, 0., BUTTON_BORDER, StrokeKind::Inside);
    }

    let dot_at = pos2(r.left() + 19., r.top() + 15.5);
    match (&row.installed, row.old) {
        (Some(Installed { platform: Some(_), .. }), _) => {
            p.circle_filled(dot_at, 3., GREEN);
        }
        (Some(_), _) => {
            p.circle_filled(dot_at, 3., AMBER);
        }
        (None, true) => {
            p.circle_filled(dot_at, 3., rgb(0x5b5e66));
        }
        (None, false) => {
            p.circle_stroke(dot_at, 2.8, Stroke::new(1.2_f32, rgb(0x5f636b)));
        }
    }

    let name_font = FontId::monospace(12.5);
    let shown_name = fit_label(p, &row.name, &name_font, (r.width() - 44.).max(20.));
    p.text(
        pos2(r.left() + 30., r.top() + 15.5),
        Align2::LEFT_CENTER,
        shown_name,
        name_font,
        if selected { Color32::WHITE } else { INK },
    );

    let (state_label, state_color) = match (&row.installed, row.old) {
        (Some(Installed { platform: Some(_), .. }), _) => ("Added", GREEN),
        (Some(_), _) => ("Needs attention", AMBER),
        (None, true) => ("Old", if selected { rgb(0xa9bee0) } else { rgb(0x7c7f86) }),
        _ => ("", DETAIL),
    };
    let state_w = if state_label.is_empty() {
        0.
    } else {
        p.layout_no_wrap(state_label.into(), FontId::monospace(10.5), state_color).size().x + 10.
    };
    let maker_font = FontId::monospace(10.5);
    let maker_color = if selected { rgb(0xa9bee0) } else { rgb(0x7c7f86) };
    let shown_maker = fit_label(p, &row.maker, &maker_font, (r.width() - 44. - state_w).max(20.));
    p.text(pos2(r.left() + 30., r.top() + 32.), Align2::LEFT_CENTER, shown_maker, maker_font, maker_color);
    if !state_label.is_empty() {
        text(p, pos2(r.right() - 14., r.top() + 32.), Align2::RIGHT_CENTER, state_label, 10.5, state_color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub(super) fn amber_card(ui: &mut Ui, message: &str) {
    Frame::NONE
        .fill(Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 20))
        .stroke(Stroke::new(1_f32, Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 56)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(message).size(11.5).color(AMBER)).wrap());
        });
}

pub(super) fn source_link(ui: &mut Ui, label: &str, max_width: f32) -> Response {
    let font = FontId::monospace(11.);
    let shown = fit_label(ui.painter(), label, &font, max_width);
    let galley = ui.painter().layout_no_wrap(shown, font, Color32::PLACEHOLDER);
    let size = galley.size();
    let (rect, res) = ui.allocate_exact_size(vec2(size.x, 18.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let fg = if hot { Color32::WHITE } else { SIM };
    let p = ui.painter();
    p.galley(pos2(rect.left(), rect.center().y - size.y / 2.), galley, fg);
    if hot {
        let y = rect.center().y + size.y / 2. + 1.;
        p.hline(rect.x_range(), y, Stroke::new(1_f32, fg));
    }
    res.on_hover_cursor(CursorIcon::PointingHand)
}

pub(super) fn quiet_button(ui: &mut Ui, label: &str, width: f32, enabled: bool, primary: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut res) = ui.allocate_exact_size(vec2(width, 25.), sense);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let active = enabled && res.is_pointer_button_down_on();
    let (fill, stroke, fg) = if !enabled {
        (rgb(0x1b1d20), Stroke::new(1_f32, rgb(0x2b2d32)), rgb(0x5d6068))
    } else if primary {
        if active {
            (rgb(0x2d3036), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
        } else if hot {
            (rgb(0x33363c), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
        } else {
            (rgb(0x282a2f), Stroke::new(1_f32, rgb(0x45474c)), INK)
        }
    } else if active {
        (rgb(0x26282d), Stroke::new(1_f32, rgb(0x4a4c52)), INK)
    } else if hot {
        (rgb(0x27292e), Stroke::new(1_f32, rgb(0x45474d)), INK)
    } else {
        (rgb(0x1d1f23), Stroke::new(1_f32, rgb(0x2e3035)), rgb(0x9b9fa6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, fg);
    res
}

pub(super) fn danger_ghost_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let w = (ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.5), MUTED).size().x + 20.).ceil();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut res) = ui.allocate_exact_size(vec2(w, 25.), sense);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let p = ui.painter();
    if hot {
        p.rect(rect, 2., rgb(0x321f23), Stroke::new(1_f32, rgb(0x62353c)), StrokeKind::Inside);
    }
    let fg = if !enabled {
        rgb(0x5d6068)
    } else if hot {
        rgb(0xf0b4b6)
    } else {
        rgb(0x9b9fa6)
    };
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, fg);
    res
}

pub(super) fn danger_confirm_button(ui: &mut Ui, label: &str, width: f32) -> Response {
    let (rect, res) = ui.allocate_exact_size(vec2(width, 25.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = if hot {
        (rgb(0x4a272d), Stroke::new(1_f32, rgb(0xc9525a)), Color32::WHITE)
    } else {
        (rgb(0x3a2024), Stroke::new(1_f32, rgb(0x6c353d)), rgb(0xf0b4b6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, fg);
    res.on_hover_cursor(CursorIcon::PointingHand)
}
