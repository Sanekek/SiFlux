//! Reusable widgets and slash-command metadata for the assistant sidebar.
use super::*;

/// The widest that the name of the allowed board gets.
pub(super) const BOARD_WIDTH: f32 = 110.;

/// Says which mode the messages below use, where the user changed it.
pub(super) fn mode_line(ui: &mut Ui, chat_only: bool) {
    let label = if chat_only {
        "Chat only from here. The project and earlier Agent messages are not sent."
    } else {
        "Agent from here. Messages include the project."
    };
    ui.add_space(10.);
    ui.separator();
    ui.add(Label::new(RichText::new(label).size(12.).color(MUTED)).wrap());
}

/// Collapsible reasoning/thinking section shown live above a streaming reply (and kept on
/// completed replies when `keep_thinking` is enabled in Preferences). Returns whether toggled.
pub(super) fn thinking_box(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    text: &str,
    active: bool,
    seconds: Option<u64>,
    open: bool,
) -> bool {
    let mut toggled = false;
    ui.add_space(4.);
    let border = if active { rgb(0x284744) } else { rgb(0x2b2e34) };
    let frame = Frame::new()
        .inner_margin(Margin::ZERO)
        .corner_radius(3)
        .fill(rgb(0x15171b))
        .stroke(Stroke::new(1_f32, border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            let (header_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
            let title = if active {
                "Thinking".to_owned()
            } else if let Some(secs) = seconds.filter(|&s| s > 0) {
                format!("Thought for {secs}s")
            } else {
                "Thought".to_owned()
            };
            let res = ui
                .interact(header_rect, ui.id().with(("thinking-header", &id_salt)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            if res.hovered() || res.has_focus() {
                ui.painter().rect_filled(
                    header_rect.shrink(1.),
                    CornerRadius { nw: 2, ne: 2, sw: if open { 0 } else { 2 }, se: if open { 0 } else { 2 } },
                    rgb(0x1c1f24),
                );
            }
            res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, open, &title));
            toggled = res.on_hover_text(if open { "Collapse thinking" } else { "Expand thinking" }).clicked();
            let mut x = header_rect.left() + 13.;
            let cy = header_rect.center().y;
            paint_fold(ui.painter(), pos2(x, cy), open, if active { TEAL } else { MUTED });
            x += 11.;
            if active {
                let spin_rect = Rect::from_center_size(pos2(x + 5.5, cy), vec2(11., 11.));
                ui.put(spin_rect, Spinner::new().size(11.).color(TEAL));
                x += 17.;
            }
            let p = ui.painter();
            let title_color = if active { TEAL } else { MUTED };
            let title_galley = p.layout_no_wrap(title, FontId::monospace(11.5), title_color);
            p.galley(pos2(x, cy - title_galley.size().y * 0.5), title_galley.clone(), title_color);
            x += title_galley.size().x + 6.;
            if active && let Some(secs) = seconds {
                let secs_galley = p.layout_no_wrap(format!("· {secs}s"), FontId::monospace(11.5), MUTED);
                p.galley(pos2(x, cy - secs_galley.size().y * 0.5), secs_galley, MUTED);
            }
            if open {
                ui.painter().hline(
                    (header_rect.left() + 1.)..=(header_rect.right() - 1.),
                    header_rect.bottom(),
                    Stroke::new(1_f32, rgb(0x23262c)),
                );
                Frame::new().inner_margin(Margin { left: 10, right: 8, top: 6, bottom: 6 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt(id_salt)
                        .max_height(if active { 200. } else { 300. })
                        .stick_to_bottom(active)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                Label::new(RichText::new(text).size(12.).color(rgb(0x9ea2ab)))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                });
            }
        });
    if active {
        let rect = frame.response.rect;
        let bar = Rect::from_min_max(rect.min, pos2(rect.left() + 2., rect.bottom()));
        ui.painter().rect_filled(bar, 1., TEAL);
    }
    toggled
}

/// Compact live progress row shown below streamed thinking/reply while the turn is still running.
pub(super) fn streaming_status(ui: &mut Ui, stage: &str, time: Duration, updates: &[String]) {
    ui.add_space(6.);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        ui.add(Spinner::new().size(11.).color(TEAL));
        ui.label(RichText::new(stage).size(11.5).color(TEAL));
        ui.label(RichText::new(format!("· {}s", time.as_secs())).size(11.5).color(MUTED));
    });
    for update in updates {
        ui.add_space(2.);
        crate::markdown::show(ui, update, 12.);
    }
}

/// What happens right now, for how long, and what about, with a bar if the percentage is known.
pub(super) fn activity_box(
    ui: &mut Ui,
    stage: &str,
    time: Duration,
    scope: &str,
    updates: &[String],
    percent: Option<u8>,
) {
    ui.add_space(8.);
    let frame = Frame::new()
        .inner_margin(Margin { left: 11, right: 8, top: 6, bottom: 6 })
        .corner_radius(2)
        .fill(rgb(0x151b1c))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.add(Spinner::new().size(12.).color(TEAL));
                ui.label(RichText::new(stage).size(12.).color(TEAL));
                ui.label(RichText::new(format!("· {}s", time.as_secs())).size(11.5).color(MUTED));
            });
            ui.add_space(2.);
            ui.add(Label::new(RichText::new(scope).size(11.5).color(MUTED)).wrap());
            if let Some(percent) = percent {
                ui.add_space(4.);
                let (track, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.), Sense::hover());
                let mut done = track;
                done.set_width(track.width() * f32::from(percent.min(100)) / 100.);
                ui.painter().rect_filled(track, 1., rgb(0x2b3335));
                ui.painter().rect_filled(done, 1., TEAL);
                ui.add_space(2.);
            }
            for update in updates {
                ui.add_space(2.);
                crate::markdown::show(ui, update, 12.);
            }
        });
    let rect = frame.response.rect;
    let bar = Rect::from_min_max(rect.min, pos2(rect.left() + 2., rect.bottom()));
    ui.painter().rect_filled(bar, 1., TEAL);
}

pub(super) fn build_line(ui: &mut Ui, build: &Build) {
    let (label, detail, color) = match build {
        Build::Waiting => ("Not built yet", "", MUTED),
        Build::Built(detail) => ("✔ Built", detail.as_str(), GREEN),
        Build::Failed(detail) => ("✖ Build failed", detail.as_str(), rgb(0xf0b4b6)),
    };
    let text = if detail.is_empty() { label.to_owned() } else { format!("{label} · {detail}") };
    ui.add_space(4.);
    ui.add(Label::new(RichText::new(text).size(12.).color(color)).wrap());
}

#[derive(Clone, Copy)]
pub(super) struct SlashCommand {
    pub(super) name: &'static str,
    pub(super) summary: &'static str,
}

const SLASH_COMMANDS: &[SlashCommand] = &[
    SlashCommand { name: "usage", summary: "Show account usage and limits" },
    SlashCommand { name: "new", summary: "Start a new chat" },
    SlashCommand { name: "agent", summary: "Switch to Agent mode" },
    SlashCommand { name: "chat", summary: "Switch to Chat-only mode" },
    SlashCommand { name: "auto", summary: "Build and simulate by itself, or not" },
    SlashCommand { name: "undo", summary: "Undo last assistant edit" },
    SlashCommand { name: "diff", summary: "Toggle changes diff" },
    SlashCommand { name: "rules", summary: "Open AGENTS.md" },
];

pub(super) fn matching_slash_commands(draft: &str) -> Vec<SlashCommand> {
    let Some(query) = draft.strip_prefix('/') else {
        return Vec::new();
    };
    let query = query.to_ascii_lowercase();
    let prefix: Vec<_> =
        SLASH_COMMANDS.iter().copied().filter(|cmd| query.is_empty() || cmd.name.starts_with(&query)).collect();
    if !prefix.is_empty() {
        return prefix;
    }
    SLASH_COMMANDS
        .iter()
        .copied()
        .filter(|cmd| cmd.name.contains(&query) || cmd.summary.to_ascii_lowercase().contains(&query))
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum ChipStyle {
    Neutral,
    Sim,
    Board,
}

/// Small quiet pill inside the composer's top context strip.
pub(super) fn context_chip(ui: &mut Ui, label: &str, style: ChipStyle) -> Response {
    let font = FontId::monospace(11.);
    let (fg, fill, stroke) = match style {
        ChipStyle::Sim => (SIM, rgb(0x1b202e), Stroke::new(1_f32, rgb(0x354160))),
        ChipStyle::Board => (TEAL, rgb(0x172725), Stroke::new(1_f32, rgb(0x2c5850))),
        ChipStyle::Neutral => (rgb(0xc5c8ce), rgb(0x202227), Stroke::new(1_f32, rgb(0x2d3036))),
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let size = vec2((galley.size().x + 10.).ceil(), 18.);
    let (rect, res) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(rect, 2., fill, stroke, StrokeKind::Inside);
    ui.painter().galley(pos2(rect.left() + 5., rect.center().y - galley.size().y * 0.5), galley, INK);
    res
}

pub(super) fn short_board_name(name: &str) -> &str {
    name.strip_prefix("Arduino ").unwrap_or(name)
}

/// Draws one compact rounded image thumbnail. Returns `(clicked, remove_clicked)`.
pub(super) fn image_thumbnail(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    side: f32,
    texture: Option<&TextureHandle>,
    attachment: &Attachment,
    removable: bool,
) -> (bool, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    let res = ui
        .interact(rect, ui.id().with(("img-thumb", &id_salt)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hovered = res.hovered() || res.has_focus();
    ui.painter().rect_filled(rect, 3., rgb(0x1f2126));
    if let Some(tex) = texture {
        let inner = rect.shrink(1.);
        let [tw, th] = tex.size();
        let (tw, th) = (tw.max(1) as f32, th.max(1) as f32);
        let scale = (inner.width() / tw).min(inner.height() / th);
        let size = vec2(tw * scale, th * scale);
        let draw = Rect::from_center_size(inner.center(), size);
        ui.painter().image(tex.id(), draw, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), Color32::WHITE);
    } else {
        ui.put(Rect::from_center_size(rect.center(), vec2(14., 14.)), Spinner::new().size(14.).color(MUTED));
    }
    let stroke = if hovered { Stroke::new(1_f32, SIM) } else { Stroke::new(1_f32, rgb(0x34373e)) };
    ui.painter().rect_stroke(rect, 3., stroke, StrokeKind::Inside);

    let mut removed = false;
    if removable {
        let x_rect = Rect::from_min_size(pos2(rect.right() - 15., rect.top() + 1.), vec2(14., 14.));
        let x_res = ui
            .interact(x_rect, ui.id().with(("img-remove", &id_salt)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let x_hot = x_res.hovered() || x_res.has_focus();
        ui.painter().rect_filled(x_rect, 2., if x_hot { rgb(0x8e333c) } else { Color32::from_black_alpha(185) });
        text(
            ui.painter(),
            x_rect.center(),
            Align2::CENTER_CENTER,
            "×",
            11.,
            if x_hot { Color32::WHITE } else { INK },
        );
        if x_res.on_hover_text("Remove image").clicked() {
            removed = true;
        }
    }
    let tip =
        format!("{} ({} × {})\nClick to inspect", attachment.display_name(), attachment.width, attachment.height);
    let clicked = !removed && res.on_hover_text(tip).clicked();
    (clicked, removed)
}

/// Full-resolution image preview overlay rendered over the window.
pub(super) fn image_preview_overlay(ctx: &Context, preview: &crate::assistant::images::Preview) -> bool {
    let mut close = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let screen = ctx.content_rect();
    Area::new(Id::new("chat-image-preview"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .default_size(screen.size())
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            let scrim = ui.allocate_rect(screen, Sense::click());
            ui.painter().rect_filled(screen, 0., Color32::from_black_alpha(190));

            let max_w = (screen.width() - 64.).max(260.);
            let max_h = (screen.height() - 64.).max(200.);
            let header_h = 36.;
            let (body_w, body_h) = match &preview.texture {
                Some(tex) => {
                    let [tw, th] = tex.size();
                    let (tw, th) = (tw.max(1) as f32, th.max(1) as f32);
                    let scale = (max_w / tw).min((max_h - header_h) / th).min(1.);
                    ((tw * scale).max(240.), (th * scale).max(160.))
                }
                None => (360., 220.),
            };
            let card_rect = Rect::from_center_size(screen.center(), vec2(body_w + 16., body_h + header_h + 16.));
            if scrim.clicked() && !ctx.pointer_latest_pos().is_some_and(|pos| card_rect.contains(pos)) {
                close = true;
            }
            ui.painter().rect(card_rect, 5., rgb(0x181a1d), Stroke::new(1_f32, rgb(0x3a3d45)), StrokeKind::Inside);
            let header_rect = Rect::from_min_size(card_rect.min, vec2(card_rect.width(), header_h));
            ui.painter().hline(
                (card_rect.left() + 1.)..=(card_rect.right() - 1.),
                header_rect.bottom(),
                Stroke::new(1_f32, rgb(0x282b31)),
            );
            let mut hbar = pane(ui, header_rect.shrink2(vec2(10., 4.)), "img-preview-header");
            hbar.horizontal_centered(|ui| {
                ui.label(
                    RichText::new(preview.attachment.display_name())
                        .font(FontId::new(12.5, bold_family()))
                        .color(INK),
                );
                ui.label(
                    RichText::new(format!("{} × {}", preview.attachment.width, preview.attachment.height))
                        .size(11.5)
                        .color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let btn = chat_footer_button_id(
                        ui,
                        Id::new(("chat", "preview-close")),
                        "×",
                        ChatBtnStyle::Quiet,
                        true,
                        24.,
                        None,
                        false,
                        None,
                    );
                    if btn.on_hover_text("Close preview (Esc)").clicked() {
                        close = true;
                    }
                });
            });

            let img_area = Rect::from_min_max(
                pos2(card_rect.left() + 8., header_rect.bottom() + 8.),
                card_rect.max - vec2(8., 8.),
            );
            if let Some(tex) = &preview.texture {
                let [tw, th] = tex.size();
                let (tw, th) = (tw.max(1) as f32, th.max(1) as f32);
                let scale = (img_area.width() / tw).min(img_area.height() / th).min(1.);
                let draw = Rect::from_center_size(img_area.center(), vec2(tw * scale, th * scale));
                ui.painter().image(tex.id(), draw, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), Color32::WHITE);
            } else if let Some(err) = &preview.error {
                let mut ep = pane(ui, img_area, "img-preview-err");
                ep.centered_and_justified(|ui| {
                    ui.label(RichText::new(err).size(12.5).color(rgb(0xf0b4b6)));
                });
            } else {
                ui.put(
                    Rect::from_center_size(img_area.center(), vec2(24., 24.)),
                    Spinner::new().size(24.).color(TEAL),
                );
            }
        });
    close
}

/// The changes of one reply: a header that unfolds the diff, and what changed in each file.
/// `actions` adds buttons to the header. Returns whether the header was clicked.
pub(super) fn changes_box(ui: &mut Ui, edit: Option<&Edit>, open: bool, actions: impl FnOnce(&mut Ui)) -> bool {
    let mut toggled = false;
    ui.add_space(8.);
    Frame::new()
        .inner_margin(Margin::ZERO)
        .corner_radius(3)
        .fill(rgb(0x181a1d))
        .stroke(Stroke::new(1_f32, rgb(0x2d3035)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            Frame::new().inner_margin(Margin::symmetric(8, 5)).fill(rgb(0x1e2024)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4., 4.);
                    if edit.is_some() {
                        let (place, arrow) = ui.allocate_exact_size(vec2(13., 22.), Sense::click());
                        paint_fold(ui.painter(), place.center(), open, MUTED);
                        toggled |= arrow.on_hover_cursor(CursorIcon::PointingHand).clicked()
                            | chat_footer_button(ui, "Changes", ChatBtnStyle::Ghost, true, 22., None, false, None)
                                .clicked();
                    } else {
                        ui.strong("Applied changes");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), actions);
                });
            });
            if let Some(edit) = edit
                && !edit.files.is_empty()
            {
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1_f32, rgb(0x25272b)));
                Frame::new().inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.;
                    for (name, added, removed) in &edit.files {
                        let (row_rect, res) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 20.), Sense::click());
                        let res = res.on_hover_cursor(CursorIcon::PointingHand);
                        if res.hovered() {
                            ui.painter().rect_filled(row_rect, 2., rgb(0x202227));
                        }
                        if res.clicked() {
                            toggled = true;
                        }
                        let p = ui.painter();
                        let mut right = row_rect.right() - 2.;
                        for (sign, count, color) in [("−", removed, rgb(0xf0b4b6)), ("+", added, rgb(0xb1e5c2))]
                        {
                            if *count > 0 {
                                let galley =
                                    p.layout_no_wrap(format!("{sign}{count}"), FontId::monospace(11.5), color);
                                right -= galley.size().x;
                                p.galley(pos2(right, row_rect.center().y - galley.size().y * 0.5), galley, color);
                                right -= 6.;
                            }
                        }
                        let left = row_rect.left() + 2.;
                        let font = FontId::monospace(12.);
                        let shown = fit_label(p, name, &font, (right - left).max(16.));
                        let galley = p.layout_no_wrap(shown, font, INK);
                        p.galley(pos2(left, row_rect.center().y - galley.size().y * 0.5), galley, INK);
                    }
                });
            }
            if let Some(edit) = edit.filter(|_| open) {
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1_f32, rgb(0x25272b)));
                Frame::new().inner_margin(Margin::symmetric(4, 4)).fill(FIELD).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    show_diff(ui, &edit.diff);
                });
            }
        });
    toggled
}
