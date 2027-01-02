//! Modal dialog for checking, reviewing, and installing SiFlux updates (Fusion Option A1).
use crate::{
    App,
    device::ports::{action_button, modal_footer},
    theme::{self, AMBER, DETAIL, GREEN, INK, MUTED, PAPER, SIM, TEAL, dialog_close, dialog_header, rgb},
    update::{Channel, InstallKind, REPO, State},
};
use eframe::egui::*;

const WIDTH: f32 = 444.;
const AMBER_BRIGHT: Color32 = rgb(0xe6c37a);
const AMBER_FILL: Color32 = rgb(0x2a2419);
const AMBER_BORDER: Color32 = rgb(0x6b5835);

/// Joined 22px `[ Stable | Dev ]` segmented control. Turns warm yellow (`AMBER`) when `Dev` is active.
pub(super) fn channel_toggle(ui: &mut Ui, current: Channel, enabled: bool) -> Option<Channel> {
    let mut picked = None;
    let is_dev = current == Channel::Dev;
    let border = if is_dev { AMBER_BORDER } else { rgb(0x2e3035) };
    let total = vec2(118., 22.);
    let (rect, _) = ui.allocate_exact_size(total, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2., rgb(0x18191c));

    let mid = rect.center().x.round();
    let left_rect = Rect::from_min_max(rect.min, pos2(mid, rect.max.y));
    let right_rect = Rect::from_min_max(pos2(mid, rect.min.y), rect.max);

    for (ch, cell, corners) in [
        (Channel::Stable, left_rect, CornerRadius { nw: 2, sw: 2, ..Default::default() }),
        (Channel::Dev, right_rect, CornerRadius { ne: 2, se: 2, ..Default::default() }),
    ] {
        let id = ui.id().with(("update-channel", ch.label()));
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let res = ui.interact(cell, id, sense);
        res.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, enabled, current == ch, ch.label()));
        let active = current == ch;
        let hot = enabled && (res.hovered() || res.has_focus());
        let (fill, ink) = match (active, ch, hot) {
            (true, Channel::Stable, _) => (rgb(0x26324f), SIM),
            (true, Channel::Dev, _) => (AMBER_FILL, AMBER_BRIGHT),
            (false, _, true) => (rgb(0x222428), INK),
            (false, _, false) => (Color32::TRANSPARENT, rgb(0x7c7f86)),
        };
        if fill != Color32::TRANSPARENT {
            p.rect_filled(cell, corners, fill);
        }
        theme::text(p, cell.center(), Align2::CENTER_CENTER, ch.label(), 11.5, ink);
        let res = if enabled { res.on_hover_cursor(CursorIcon::PointingHand) } else { res };
        if enabled && res.clicked() && !active {
            picked = Some(ch);
        }
    }

    p.vline(mid, rect.y_range(), Stroke::new(1_f32, border));
    p.rect_stroke(rect, 2., Stroke::new(1_f32, border), StrokeKind::Inside);
    picked
}

/// Quiet external text link (not a button) with a tiny diagonal arrow.
fn external_link(ui: &mut Ui, label: &str, url: &str) -> bool {
    let font = FontId::monospace(11.5);
    let text_galley = ui.painter().layout_no_wrap(label.into(), font, Color32::PLACEHOLDER);
    let size = vec2(text_galley.size().x + 15., 20.);
    let (rect, res) = ui.allocate_exact_size(size, Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, label));
    let hot = res.hovered() || res.has_focus();
    let color = if hot { SIM } else { DETAIL };
    let p = ui.painter();
    let text_pos = pos2(rect.left(), rect.center().y - text_galley.size().y / 2.);
    let text_w = text_galley.size().x;
    p.galley(text_pos, text_galley, color);
    if hot {
        let y = rect.center().y + 7.5;
        p.hline(rect.left()..=rect.left() + text_w, y, Stroke::new(1_f32, color));
    }
    // Diagonal external-link arrow (↗).
    let base = pos2(rect.left() + text_w + 5., rect.center().y);
    let stroke = Stroke::new(1.15_f32, color);
    p.line_segment([base + vec2(0., 3.), base + vec2(6., -3.)], stroke);
    p.add(Shape::line(vec![base + vec2(1.5, -3.), base + vec2(6., -3.), base + vec2(6., 1.5)], stroke));
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(url).clicked()
}

fn package_label(kind: Option<&InstallKind>) -> &'static str {
    match kind {
        Some(InstallKind::AppImage(_)) => "AppImage",
        Some(InstallKind::SelfManaged(_)) => "Portable",
        Some(InstallKind::PackageManaged(_)) => "Package manager",
        None => "Unknown",
    }
}

fn draw_header(ui: &mut Ui, version: &str) -> bool {
    let header = dialog_header(ui, WIDTH, 40.);
    let p = ui.painter();
    let at = |x, y| header.min + vec2(x, y);
    let stroke = Stroke::new(1.35_f32, TEAL);
    p.line_segment([at(22., 13.5), at(22., 23.)], stroke);
    p.add(Shape::line(vec![at(18.5, 19.5), at(22., 23.), at(25.5, 19.5)], stroke));
    p.line_segment([at(17., 26.), at(27., 26.)], stroke);
    let title_rect = p.text(at(38., 20.), Align2::LEFT_CENTER, "Updates", FontId::monospace(13.5), INK);
    theme::text(
        p,
        pos2(title_rect.right() + 7., header.center().y),
        Align2::LEFT_CENTER,
        &format!("· {version}"),
        11.5,
        rgb(0x7c7f86),
    );
    dialog_close(ui, header, "Close").clicked()
}

impl App {
    pub(super) fn update_dialog(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let closed = draw_header(ui, &self.updater.build.version);

        self.updater.ensure_install_kind();
        let releases_url = format!("https://github.com/{REPO}/releases");
        let build = self.updater.build.clone();
        let channel = self.updater.channel;
        let can_self_update = self.updater.can_self_update();
        let pkg = package_label(self.updater.install_kind.as_ref());
        let state = self.updater.state.clone();
        let busy = self.updater.busy();
        let ready_to_restart = self.updater.ready_to_restart();
        let active_work = self.upload_busy() || self.monitor.busy();

        let mut close_now = false;
        let mut switch_channel = None;

        Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
            ui.set_width(WIDTH - 32.);
            ui.spacing_mut().item_spacing = vec2(8., 11.);

            // One crisp status line.
            match &state {
                State::Idle => {
                    ui.label(RichText::new("Not checked yet.").size(12.5).color(MUTED));
                }
                State::UpToDate => {
                    ui.label(
                        RichText::new(format!("Up to date on the {} channel.", channel.label()))
                            .size(12.5)
                            .color(INK),
                    );
                }
                State::Checking { .. } => {
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.y = 0.;
                        ui.horizontal(|ui| {
                            ui.add(Spinner::new().size(12.).color(TEAL));
                            ui.label(
                                RichText::new(format!("Checking {} channel on GitHub…", channel.label()))
                                    .size(12.5)
                                    .color(MUTED),
                            );
                        });
                    });
                }
                State::Available(rel) => {
                    let ver = rel.display_version();
                    let msg = if rel.prerelease {
                        format!("Dev build {ver} is ready to install.")
                    } else {
                        format!("SiFlux {ver} is ready to install.")
                    };
                    ui.label(RichText::new(msg).size(12.5).color(INK));
                }
                State::Installing { release, .. } => {
                    ui.label(
                        RichText::new(format!("Installing SiFlux {}…", release.display_version()))
                            .size(12.5)
                            .color(INK),
                    );
                }
                State::ReadyToRestart(rel) => {
                    ui.label(
                        RichText::new(format!(
                            "SiFlux {} is installed. Restart to finish updating.",
                            rel.display_version()
                        ))
                        .size(12.5)
                        .color(GREEN),
                    );
                }
                State::Error(msg) => {
                    ui.add(Label::new(RichText::new(msg).size(12.).color(AMBER)).wrap());
                }
            }

            // Native Fusion target_card (#131416, 1px #282a2f, 3px radius).
            Frame::new()
                .fill(PAPER)
                .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
                .corner_radius(3)
                .inner_margin(Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    Grid::new("updates-info-card").num_columns(2).spacing([14., 6.]).show(ui, |ui| {
                        ui.label(RichText::new("Installed").size(12.).color(DETAIL));
                        ui.label(RichText::new(format!("{} ({})", build.version, build.commit)).size(12.).color(INK));
                        ui.end_row();

                        if let State::Available(rel) | State::ReadyToRestart(rel) = &state {
                            ui.label(RichText::new("Available").size(12.).color(DETAIL));
                            let color = if rel.prerelease || channel == Channel::Dev { AMBER_BRIGHT } else { TEAL };
                            ui.label(RichText::new(rel.display_version()).size(12.).color(color));
                            ui.end_row();
                        }

                        ui.label(RichText::new("Channel").size(12.).color(DETAIL));
                        if let Some(ch) = channel_toggle(ui, channel, !busy && !ready_to_restart) {
                            switch_channel = Some(ch);
                        }
                        ui.end_row();

                        ui.label(RichText::new("Package").size(12.).color(DETAIL));
                        ui.label(RichText::new(pkg).size(12.).color(MUTED));
                        ui.end_row();
                    });
                });

            if channel == Channel::Dev {
                ui.label(
                    RichText::new("▲ Dev builds are pre-releases and may be unstable.").size(11.).color(AMBER),
                );
            }

            if let State::Available(rel) = &state {
                if !rel.body.trim().is_empty() {
                    Frame::new()
                        .fill(PAPER)
                        .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
                        .corner_radius(3)
                        .inner_margin(Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new("Release notes").size(11.5).color(INK));
                            ui.add_space(4.);
                            ScrollArea::vertical().max_height(150.).auto_shrink([false, true]).show(ui, |ui| {
                                ui.set_width(WIDTH - 60.);
                                crate::markdown::show(ui, &rel.body, 11.5);
                            });
                        });
                }
                if !can_self_update {
                    ui.add(
                        Label::new(
                            RichText::new(
                                "This copy is managed by a package manager. Update via your package manager or GitHub releases.",
                            )
                            .size(11.5)
                            .color(DETAIL),
                        )
                        .wrap(),
                    );
                }
            }

            if let State::Installing { stage, downloaded, total, .. } = &state {
                let fraction = match total {
                    Some(t) if *t > 0 => (*downloaded as f32 / *t as f32).clamp(0., 1.),
                    _ => 0.35,
                };
                let (bar, _) = ui.allocate_exact_size(vec2(WIDTH - 32., 4.), Sense::hover());
                ui.painter().rect_filled(bar, 2., rgb(0x232529));
                let fill_color = if channel == Channel::Dev { AMBER_BRIGHT } else { TEAL };
                let filled = Rect::from_min_size(bar.min, vec2(bar.width() * fraction, bar.height()));
                ui.painter().rect_filled(filled, 2., fill_color);
                ui.label(RichText::new(stage).size(11.5).color(DETAIL));
            }

            if ready_to_restart && active_work {
                ui.add(
                    Label::new(
                        RichText::new("Finish or stop the active upload or run before restarting.")
                            .size(11.5)
                            .color(AMBER),
                    )
                    .wrap(),
                );
            }
        });

        if let Some(ch) = switch_channel {
            let mut choices = self.choices();
            choices.update_channel = ch;
            let _ = self.save_choices(choices);
            self.updater.reset_for_channel_change(ui.ctx(), false);
            self.updater.start_check(ui.ctx(), true);
        }

        let target_url = match &state {
            State::Available(rel) if rel.html_url.starts_with("https://") => rel.html_url.as_str(),
            _ => releases_url.as_str(),
        };

        modal_footer(ui, WIDTH, |ui| {
            if external_link(ui, "GitHub releases", target_url) {
                ui.ctx().open_url(OpenUrl::new_tab(target_url));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                match &state {
                    State::Available(rel) => {
                        let can_download =
                            can_self_update && rel.asset_url.is_some() && rel.checksums_url.is_some();
                        if can_download {
                            if action_button(ui, "Install update", true, true).clicked() {
                                self.updater.start_install(ui.ctx(), rel.clone());
                            }
                        } else if action_button(ui, "Open release page", true, true).clicked() {
                            ui.ctx().open_url(OpenUrl::new_tab(target_url));
                        }
                        if action_button(ui, "Skip", false, true).clicked() {
                            self.updater.skipped_tag = Some(rel.skip_key());
                            let _ = self.save_preferences();
                            close_now = true;
                        }
                    }
                    State::Installing { .. } => {
                        if action_button(ui, "Cancel", false, true).clicked() {
                            self.updater.cancel();
                        }
                    }
                    State::ReadyToRestart(_) => {
                        if action_button(ui, "Restart now", true, !active_work).clicked() {
                            self.restart = true;
                            close_now = true;
                        }
                        if action_button(ui, "Later", false, true).clicked() {
                            close_now = true;
                        }
                    }
                    _ => {
                        if action_button(ui, "Check again", true, !busy).clicked() {
                            self.updater.start_check(ui.ctx(), true);
                        }
                    }
                }
            });
        });

        let esc = ui.input(|i| i.key_pressed(Key::Escape));
        if (closed || esc) && matches!(self.updater.state, State::Checking { .. }) {
            self.updater.cancel();
        }
        !closed && !close_now && !esc
    }
}
