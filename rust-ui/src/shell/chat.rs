//! Assistant sidebar: conversation, composer and provider menus.
//!
//! Sections: helpers and widgets (`agent_icon`, `thinking_box`, `activity_box`, `SlashCommand`,
//! `context_chip`, `image_thumbnail`, `image_preview_overlay`, `changes_box`); `App` slash
//! commands and conversation (`execute_slash_command`, `conversation`, `build_card`,
//! `upload_card`); sidebar and composer (`chat`).
use super::*;
use crate::{
    app::dialogs::ApiKey,
    assistant::{
        SIFLUX,
        images::{Attachment, ImageInput, MAX_PER_PROMPT},
        keys::State,
        provider::{LEVELS, Provider},
        runs::{Action, NEXT_MESSAGE, reach},
        uploads::Asker,
    },
    project::{Edit, folder, store::chats::Build},
};
use std::time::Duration;

pub(super) fn agent_icon(p: &Painter, center: Pos2) {
    let color = rgb(0x93a8bf);
    let stroke = Stroke::new(1.3_f32, color);
    p.line_segment([center - vec2(0., 7.), center - vec2(0., 4.)], stroke);
    p.circle_filled(center - vec2(0., 7.), 1.4, color);
    let face = Rect::from_center_size(center + vec2(0., 1.), vec2(13., 10.));
    p.rect_stroke(face, 3., stroke, StrokeKind::Inside);
    for side in [-1., 1.] {
        p.circle_filled(face.center() + vec2(side * 2.5, 0.), 1.2, color);
        let ear = face.center() + vec2(side * 7.5, 0.);
        p.line_segment([ear - vec2(0., 1.5), ear + vec2(0., 1.5)], stroke);
    }
}

pub(super) const CORE_STARTERS: &[(&str, &str)] = &[
    ("Explain this sketch", "Explain this sketch and any connected wiring, pin by pin."),
    (
        "Find bugs & wiring issues",
        "Review this sketch and wiring for bugs, pin conflicts, missing pull-ups or resistors, and board mismatches.",
    ),
    (
        "Add Serial debug logging",
        "Add concise Serial debug logging for key state changes and readings without breaking timing.",
    ),
    ("Replace delay() with millis()", "Refactor blocking delay() calls into non-blocking millis() timing."),
];

pub(super) const FUN_STARTERS: &[(&str, &str)] = &[
    (
        "Make a reaction-time game",
        "Build a reaction-time game using the built-in LED and Serial monitor: light the LED after a random pause, measure how fast I press Enter in Serial, and print the score in ms plus best time.",
    ),
    (
        "Build a Morse code blinker",
        "Build a Morse code blinker using Serial monitor and the built-in LED: read a line of text over Serial and blink it out in Morse code with clear dot/dash timing.",
    ),
    (
        "Make a number-guessing game",
        "Build a Serial number-guessing game: pick a secret number, give warmer/colder hints over Serial monitor, and celebrate a win with a pattern on the built-in LED.",
    ),
    (
        "Create a breathing LED controller",
        "Build a breathing LED effect on the built-in LED with Serial monitor commands (+, -, p) to adjust speed or pause.",
    ),
    (
        "Make a Simon-says memory game",
        "Build a Simon-says memory game using the built-in LED and Serial monitor: flash a growing sequence of patterns/codes and check my typed sequence over Serial.",
    ),
];

/// The widest that the name of the allowed board gets.
const BOARD_WIDTH: f32 = 110.;

/// Says which mode the messages below use, where the user changed it.
fn mode_line(ui: &mut Ui, chat_only: bool) {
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
fn thinking_box(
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
fn streaming_status(ui: &mut Ui, stage: &str, time: Duration, updates: &[String]) {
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
fn activity_box(ui: &mut Ui, stage: &str, time: Duration, scope: &str, updates: &[String], percent: Option<u8>) {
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

fn build_line(ui: &mut Ui, build: &Build) {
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
struct SlashCommand {
    name: &'static str,
    summary: &'static str,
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

fn matching_slash_commands(draft: &str) -> Vec<SlashCommand> {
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
enum ChipStyle {
    Neutral,
    Sim,
    Board,
}

/// Small quiet pill inside the composer's top context strip.
fn context_chip(ui: &mut Ui, label: &str, style: ChipStyle) -> Response {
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

fn short_board_name(name: &str) -> &str {
    name.strip_prefix("Arduino ").unwrap_or(name)
}

/// Draws one compact rounded image thumbnail. Returns `(clicked, remove_clicked)`.
fn image_thumbnail(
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
fn image_preview_overlay(ctx: &Context, preview: &crate::assistant::images::Preview) -> bool {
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
fn changes_box(ui: &mut Ui, edit: Option<&Edit>, open: bool, actions: impl FnOnce(&mut Ui)) -> bool {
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

impl App {
    fn execute_slash_command(&mut self, raw: &str, ctx: &Context) -> bool {
        let trimmed = raw.trim();
        let Some(body) = trimmed.strip_prefix('/') else {
            return false;
        };
        let mut parts = body.split_whitespace();
        let cmd = parts.next().unwrap_or_default().to_ascii_lowercase();
        let arg = parts.next().unwrap_or_default().to_ascii_lowercase();
        match cmd.as_str() {
            "usage" => {
                self.agent.usage.open(self.agent.provider, self.agent.keys.get(self.agent.provider), ctx);
            }
            "new" if self.agent.uploads.busy() => {
                self.agent.status = "Wait until the upload ends, or stop it.".into();
            }
            "new" => {
                self.agent.reset();
                self.panes.close_thoughts();
                self.panes.reset_draft();
            }
            "agent" => {
                if self.agent.ready() {
                    self.agent.set_chat_only(false);
                } else {
                    self.agent.status = "Finish the current request first.".into();
                }
            }
            "chat" => {
                if self.agent.ready() {
                    self.agent.set_chat_only(true);
                } else {
                    self.agent.status = "Finish the current request first.".into();
                }
            }
            "auto" => {
                if !self.agent.ready() {
                    self.agent.status = "Finish the current request first.".into();
                } else if self.agent.chat_only {
                    self.agent.status = "Switch to Agent mode to use Auto.".into();
                } else {
                    match arg.as_str() {
                        "" => self.agent.auto.on = !self.agent.auto.on,
                        "on" => self.agent.auto.on = true,
                        "off" => self.agent.auto.on = false,
                        _ => self.agent.status = "Use /auto, /auto on, or /auto off.".into(),
                    }
                }
            }
            "undo" => {
                if !self.agent.busy() && !self.monitor.busy() && self.can_undo_edit() {
                    self.undo_edit();
                    self.agent.build = None;
                    self.agent.status = "Undone".into();
                    if self.agent.forget_edit() {
                        self.save_chat();
                    }
                } else {
                    self.agent.status = "Nothing to undo.".into();
                }
            }
            "diff" => {
                let last = self.agent.messages.len().saturating_sub(1);
                if self.agent.latest_edit().is_some() {
                    self.panes.changes_open = (self.panes.changes_open != Some(last)).then_some(last);
                    ctx.request_repaint();
                } else if self.last_wiring.is_some() && !self.agent.busy() {
                    self.dialog = Some(Dialog::CircuitDiff);
                } else {
                    self.agent.status = "No changes to show.".into();
                }
            }
            "rules" => {
                if self.project.files.contains_key("AGENTS.md") {
                    self.active = "AGENTS.md".into();
                    self.wiring = false;
                    self.panes.section = FILES;
                } else {
                    self.agent.status = "No AGENTS.md in this project.".into();
                }
            }
            "" => {
                self.agent.status = "Type / to see available commands.".into();
            }
            _ => {
                self.agent.status = format!("Unknown command /{cmd}. Type / to see available commands.");
            }
        }
        true
    }
    pub(crate) fn open_api_key_dialog(&mut self, provider: Provider, ctx: &Context) {
        self.agent.keys.check(provider, ctx);
        self.dialog = Some(Dialog::ApiKey(ApiKey::new(provider, self.agent.keys.remembered(provider))));
    }
    pub(super) fn provider_meta(&self, provider: Provider) -> (&'static str, Color32) {
        if provider.client().is_some() {
            if self.agent.missing.contains(&provider) {
                ("Not installed", rgb(0x6c6e74))
            } else {
                ("Installed", MUTED)
            }
        } else if provider.needs_key() {
            match self.agent.keys.state(provider) {
                State::Remembered | State::Waiting => ("Key saved", GREEN),
                State::Session => ("Session key", GREEN),
                State::Failed(_) => ("Key unavailable", AMBER),
                State::Missing => ("Needs key", AMBER),
            }
        } else if provider == self.agent.provider
            && self.agent.catalog.checked()
            && self.agent.choices().is_empty()
        {
            ("No models", AMBER)
        } else {
            ("Local", MUTED)
        }
    }
    pub(super) fn conversation(&mut self, ui: &mut Ui, stream_height: f32) -> bool {
        let mut focus_prompt = false;
        ui.set_width(ui.available_width());
        let empty = self.agent.messages.is_empty() && self.agent.status.is_empty();
        if empty {
            let has_setup = self.agent.setup_hint().is_some();
            let height_id = Id::new(("chat-empty-h", self.agent.chat_only, has_setup));
            let fallback = if self.agent.chat_only { 52. } else { 240. } + if has_setup { 120. } else { 0. };
            let measured = ui.ctx().data(|d| d.get_temp::<f32>(height_id)).unwrap_or(fallback);
            ui.add_space(((stream_height - measured) * 0.42).max(16.));
            let body = Frame::new().inner_margin(Margin::symmetric(8, 0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(if self.agent.chat_only { "Ask questions" } else { "What should we change?" })
                        .font(FontId::new(13., bold_family()))
                        .color(rgb(0x9a9da5)),
                );
                if self.agent.chat_only {
                    ui.add_space(4.);
                    ui.add(
                        Label::new(RichText::new("Project files are not shared.").size(12.).color(rgb(0x6e7178)))
                            .wrap(),
                    );
                }
                if let Some(setup) = self.agent.setup_hint() {
                    ui.add_space(12.);
                    let provider = self.agent.provider;
                    let needs_key = provider.needs_key() && self.agent.key().is_none();
                    Frame::new()
                        .inner_margin(Margin::symmetric(9, 8))
                        .corner_radius(3)
                        .fill(rgb(0x211e1a))
                        .stroke(Stroke::new(1_f32, rgb(0x66553e)))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(Label::new(RichText::new(setup).size(12.).color(INK)).wrap());
                            ui.add_space(6.);
                            ui.horizontal_wrapped(|ui| {
                                if needs_key {
                                    let failed = matches!(self.agent.keys.state(provider), State::Failed(_));
                                    if failed
                                        && chat_button(
                                            ui,
                                            "Try again",
                                            ChatBtnStyle::Default,
                                            self.agent.ready(),
                                            28.,
                                            Some(ChatIcon::Refresh),
                                            false,
                                            None,
                                        )
                                        .clicked()
                                    {
                                        self.agent.keys.retry(provider, ui.ctx());
                                    }
                                    if chat_button(
                                        ui,
                                        "Add API key…",
                                        ChatBtnStyle::Amber,
                                        self.agent.ready(),
                                        28.,
                                        None,
                                        false,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        self.open_api_key_dialog(provider, ui.ctx());
                                    }
                                } else if provider.builtin().is_empty()
                                    && chat_button(
                                        ui,
                                        "Detect models",
                                        ChatBtnStyle::Default,
                                        !self.agent.catalog.loading() && self.agent.ready(),
                                        28.,
                                        Some(ChatIcon::Refresh),
                                        false,
                                        None,
                                    )
                                    .clicked()
                                {
                                    self.agent.refresh_models(ui.ctx());
                                }
                            });
                        });
                }
                if !self.agent.chat_only {
                    ui.add_space(12.);
                    let fun = FUN_STARTERS[self.panes.fun_starter % FUN_STARTERS.len()];
                    let starters: Vec<_> = CORE_STARTERS.iter().copied().chain(std::iter::once(fun)).collect();
                    let hairline = Stroke::new(1_f32, rgb(0x1b1d21));
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        for (idx, (label, prompt)) in starters.iter().enumerate() {
                            let width = ui.available_width();
                            let (rect, res) = ui.allocate_exact_size(vec2(width, 38.), Sense::click());
                            let res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(*prompt);
                            let hovered = res.hovered() || res.has_focus();
                            let p = ui.painter();
                            p.hline(rect.x_range(), rect.top(), hairline);
                            if idx + 1 == starters.len() {
                                p.hline(rect.x_range(), rect.bottom(), hairline);
                            }
                            if hovered {
                                p.rect_filled(rect.shrink2(vec2(0., 1.)), 2., rgb(0x1a1c20));
                            }
                            let fg = if hovered { INK } else { rgb(0x7c7f87) };
                            let arrow_fg = if hovered { SIM } else { rgb(0x46484f) };
                            text(
                                p,
                                pos2(rect.right() - 8., rect.center().y),
                                Align2::RIGHT_CENTER,
                                "↵",
                                13.,
                                arrow_fg,
                            );
                            let text_rect = Rect::from_min_max(
                                pos2(rect.left() + 8., rect.top()),
                                pos2(rect.right() - 24., rect.bottom()),
                            );
                            let font = FontId::monospace(12.5);
                            let shown = fit_label(p, label, &font, text_rect.width().max(12.));
                            let galley = p.layout_no_wrap(shown, font, fg);
                            p.with_clip_rect(text_rect.intersect(ui.clip_rect())).galley(
                                pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5),
                                galley,
                                fg,
                            );
                            if res.clicked() {
                                self.panes.draft = (*prompt).into();
                                focus_prompt = true;
                            }
                        }
                    });
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(height_id, body.response.rect.height()));
        }
        let last = self.agent.messages.len().saturating_sub(1);
        let mut toggled = None;
        let mut toggled_thought = None;
        let mut preview_att: Option<Attachment> = None;
        let mut mode = None;
        let folder = self.chats.folder().to_owned();
        let total_messages = self.agent.messages.len();
        for index in 0..total_messages {
            let (role, body) = (self.agent.messages[index].0.clone(), self.agent.messages[index].1.clone());
            if role == "You" {
                let chat_only = self.agent.chat_questions.contains(&index);
                if mode.replace(chat_only).is_some_and(|before| before != chat_only) {
                    mode_line(ui, chat_only);
                }
            }
            if role == SIFLUX {
                ui.add_space(8.);
                ui.add(Label::new(RichText::new(&body).size(12.).color(MUTED)).wrap())
                    .on_hover_text("SiFlux sent this result to the assistant");
                continue;
            }
            if role != "You"
                && let Some(thought) = self.agent.thoughts.get(&index)
            {
                ui.add_space(10.);
                chat_message_header(ui, &role, Some(&body));
                let open = self.panes.thoughts_open.contains(&index);
                if thinking_box(ui, ("thought", index), &thought.text, false, thought.seconds, open) {
                    toggled_thought = Some(index);
                }
                ui.add_space(4.);
                crate::markdown::show(ui, &body, 13.);
            } else if role != "You" || !body.trim().is_empty() {
                chat_message(ui, &role, &body);
            } else {
                ui.add_space(10.);
            }
            if role == "You"
                && let Some(atts) = self.agent.attachments.get(&index).cloned()
                && !atts.is_empty()
            {
                ui.add_space(4.);
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 6.);
                        for (a_idx, att) in atts.iter().enumerate() {
                            let tex = self.agent.images.thumbnail(att, &self.book, &folder, ui.ctx()).cloned();
                            let (clicked, _) =
                                image_thumbnail(ui, ("msg", index, a_idx), 56., tex.as_ref(), att, false);
                            if clicked {
                                preview_att = Some(att.clone());
                            }
                        }
                    });
                });
            }
            if let Some(Some(note)) = self.agent.notes.get(&index) {
                ui.add_space(4.);
                let tip = if note.contains("not scanned") {
                    "Text secrets are replaced with stars; attached images are sent as pixels."
                } else {
                    "The assistant only sees stars there."
                };
                let note = Label::new(RichText::new(note).size(12.).color(MUTED)).wrap();
                ui.add(note).on_hover_text(tip);
            }
            if let Some(commands) = self.agent.commands.get(&index) {
                crate::theme::suggested_commands(ui, commands);
            }
            match self.agent.edits.get(&index) {
                // The latest change and its build come last, below the status.
                Some(Some(edit)) if index != last => {
                    if changes_box(ui, Some(edit), self.panes.changes_open == Some(index), |_| {}) {
                        toggled = Some(index);
                    }
                }
                Some(None) => {
                    ui.add_space(4.);
                    ui.label(RichText::new("Changed the project").size(12.).color(MUTED));
                }
                _ => {}
            }
            if index != last
                && let Some(build) = self.agent.builds.get(&index)
            {
                build_line(ui, build);
            }
        }
        if let Some(activity) = self.agent.activity() {
            let has_thinking = !activity.thinking.is_empty();
            let has_reply = !activity.reply.is_empty();
            if has_thinking || has_reply {
                ui.add_space(10.);
                chat_message_header(ui, self.agent.provider.label(), None);
                let stopping = matches!(activity.stage, "Stopping" | "Steering");
                let active_thinking = has_thinking && activity.thinking_active && !stopping;
                if has_thinking {
                    let open = self.panes.live_thinking_open.unwrap_or(active_thinking);
                    let secs = activity.thinking_elapsed().map(|d| d.as_secs());
                    if thinking_box(ui, "live-thinking", &activity.thinking, active_thinking, secs, open) {
                        self.panes.live_thinking_open = Some(!open);
                        ui.ctx().request_repaint();
                    }
                }
                if has_reply {
                    ui.add_space(4.);
                    crate::markdown::show(ui, &activity.reply, 13.);
                }
                if !active_thinking || !activity.updates.is_empty() {
                    streaming_status(ui, activity.stage, activity.started.elapsed(), &activity.updates);
                }
            } else {
                activity_box(
                    ui,
                    activity.stage,
                    activity.started.elapsed(),
                    &activity.scope,
                    &activity.updates,
                    None,
                );
            }
        } else if self.agent.verifying() {
            let stage = if self.agent.steering_run {
                "Steering"
            } else if self.monitor.sample.ready {
                "Simulating"
            } else {
                "Building"
            };
            let auto = &self.agent.auto;
            let limit = auto.limit.map(|limit| format!(" of {limit}")).unwrap_or_default();
            let scope = format!("Try {}{limit}", auto.used);
            activity_box(ui, stage, self.monitor.build_elapsed().unwrap_or_default(), &scope, &[], None);
        } else if self.agent.uploads.asker() == Some(Asker::Chat)
            && let Some((stage, time, scope, percent)) = self.upload_activity()
        {
            activity_box(ui, stage, time, &scope, &[], percent);
        }
        if !self.agent.status.is_empty() {
            ui.add_space(8.);
            let status = self.agent.status.as_str();
            let quiet = matches!(status, "Undone" | "Stopped" | "waiting" | "No reply was saved")
                || status.ends_with(NEXT_MESSAGE)
                || status.starts_with("Started with")
                || status.ends_with("unsaved");
            let (fill, stroke, text_color) = if quiet {
                (PANEL, SEP, MUTED)
            } else {
                (rgb(0x24191b), Stroke::new(1_f32, rgb(0x6e353d)), rgb(0xf0b4b6))
            };
            Frame::new().inner_margin(Margin::symmetric(9, 7)).corner_radius(3).fill(fill).stroke(stroke).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(status).size(12.).color(text_color)).wrap());
                    if !self.agent.busy()
                        && let Some((role, body)) = self.agent.messages.last()
                        && role == "You"
                    {
                        ui.add_space(5.);
                        if chat_button(ui, "Restore prompt", ChatBtnStyle::Default, true, 26., None, false, None)
                            .clicked()
                        {
                            self.panes.draft = body.clone();
                        }
                    }
                },
            );
        }
        let edit = self.agent.latest_edit();
        let can_circuit_diff = self.last_wiring.is_some() && !self.agent.busy();
        let can_undo = !self.agent.busy() && self.can_undo_edit();
        if edit.is_some() || can_circuit_diff || can_undo {
            let (mut undo, mut circuit) = (false, false);
            let idle = !self.monitor.busy();
            let button = |ui: &mut Ui, label| {
                chat_footer_button(ui, label, ChatBtnStyle::Dim, idle, 22., None, false, None)
            };
            let open = self.panes.changes_open == Some(last);
            if changes_box(ui, edit, open, |ui| {
                undo = can_undo && button(ui, "Undo changes").clicked();
                circuit = can_circuit_diff
                    && button(ui, "Circuit diff").on_hover_text("View the last applied wiring changes").clicked();
            }) {
                toggled = Some(last);
            }
            if undo {
                self.undo_edit();
                self.agent.build = None;
                self.agent.status = "Undone".into();
                if self.agent.forget_edit() {
                    self.save_chat();
                }
            }
            if circuit {
                self.dialog = Some(Dialog::CircuitDiff);
            }
        }
        if let Some(build) = self.agent.builds.get(&last) {
            build_line(ui, build);
        }
        if let Some(index) = toggled {
            self.panes.changes_open = (self.panes.changes_open != Some(index)).then_some(index);
            ui.ctx().request_repaint();
        }
        if let Some(att) = preview_att {
            self.agent.images.open_preview(att, &self.book, &folder, ui.ctx());
        }
        if let Some(index) = toggled_thought {
            if !self.panes.thoughts_open.remove(&index) {
                self.panes.thoughts_open.insert(index);
            }
            ui.ctx().request_repaint();
        }
        self.build_card(ui);
        if mode.is_some_and(|before| before != self.agent.chat_only) {
            mode_line(ui, self.agent.chat_only);
        }
        if !empty {
            ui.add_space(8.);
        }
        focus_prompt
    }
    /// The build or simulation that the assistant asks for, while it can't start by itself.
    fn build_card(&mut self, ui: &mut Ui) {
        let Some((base, board, wish)) = &self.agent.build else { return };
        if *base != self.project || *board != self.board() {
            // The next reply asks again if it still matters.
            self.agent.build = None;
            return;
        }
        let trusted = self.trusts();
        // The assistant may go on by itself with a new try, but the user decides about the board.
        let more = self.agent.auto.on && !self.agent.auto.may_go_on();
        if *wish == Action::Upload && trusted && !more && self.ready_to_upload() {
            self.upload_card(ui);
            return;
        }
        let simulate = self.simulates(*wish);
        let what = if simulate { "simulate" } else { "build" };
        let auto = &self.agent.auto;
        let (title, note, label) = if !trusted {
            let note = if auto.on {
                "The assistant can then build and simulate it by itself, see the results and fix what is wrong."
            } else {
                "Building runs code of this project on your computer."
            };
            (format!("Trust {}?", base.name), note, format!("Trust and {what}"))
        } else if auto.on && auto.stuck() {
            ("The assistant is stuck".into(), "It got the same result 3 times.", "Go on".into())
        } else if auto.on && !auto.may_go_on() {
            let tries = if auto.used == 1 { "1 try".into() } else { format!("{} tries", auto.used) };
            (format!("{tries} used"), "The assistant wants to go on.", "Go on".into())
        } else {
            let label = if simulate { "Simulate" } else { "Build" };
            (format!("Ready to {what}"), "", label.into())
        };
        let mut start = None;
        ui.add_space(8.);
        Frame::new()
            .inner_margin(Margin::symmetric(10, 9))
            .corner_radius(3)
            .fill(PANEL)
            .stroke(Stroke::new(1_f32, rgb(0x46577d)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(RichText::new(title).color(INK)).wrap());
                if !note.is_empty() {
                    ui.add_space(3.);
                    ui.add(Label::new(RichText::new(note).size(12.).color(MUTED)).wrap());
                }
                if !trusted {
                    let (reach, unlimited) = reach();
                    ui.add_space(3.);
                    let color = if unlimited { AMBER } else { MUTED };
                    ui.add(Label::new(RichText::new(reach).size(12.).color(color)).wrap());
                }
                ui.add_space(7.);
                ui.horizontal(|ui| {
                    let free = !self.monitor.busy();
                    if chat_button(ui, &label, ChatBtnStyle::Primary, free, 28., None, false, None).clicked() {
                        start = Some(true);
                    }
                    if chat_button(ui, "Skip", ChatBtnStyle::Quiet, true, 28., None, false, None).clicked() {
                        start = Some(false);
                    }
                });
            });
        match start {
            Some(true) => {
                if let Err(e) = self.start_agent_build(ui.ctx()) {
                    self.agent.status = e.to_string();
                }
            }
            Some(false) => self.agent.build = None,
            None => {}
        }
    }

    /// Asks before the assistant puts a program on the board.
    fn upload_card(&mut self, ui: &mut Ui) {
        let name = self.board().name;
        let gone = self.agent.uploads.unplugged;
        // With this preference the user sees the details each time, and without Auto they start each upload.
        let complete = self.proven_fully();
        let each = self.confirm_hardware || !self.agent.auto.on || !complete;
        let (title, note) = match (gone, each) {
            (true, _) => (format!("{name} was unplugged"), ""),
            (false, true) if !complete => {
                (format!("Upload to {name}?"), "Not every state of the circuit could be checked.")
            }
            (false, true) => (format!("Upload to {name}?"), ""),
            (false, false) => (format!("Upload to {name}?"), "Allow lasts until you unplug it."),
        };
        let [allow, once] = self.upload_hints("the assistant");
        let buttons: &[_] = match (gone, each) {
            (_, true) => &[("Upload", ChatBtnStyle::Primary, &once, false)],
            (true, false) => &[("Allow again", ChatBtnStyle::Primary, &allow, true)],
            (false, false) => {
                &[("Allow", ChatBtnStyle::Primary, &allow, true), ("Once", ChatBtnStyle::Default, &once, false)]
            }
        };
        let free =
            !self.monitor.busy() && !self.upload_busy() && !self.agent.uploads.busy() && self.dialog.is_none();
        let mut keep = None;
        let mut skip = false;
        ui.add_space(8.);
        Frame::new()
            .inner_margin(Margin::symmetric(10, 9))
            .corner_radius(3)
            .fill(PANEL)
            .stroke(Stroke::new(1_f32, rgb(0x46577d)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(RichText::new(title).color(INK)).wrap());
                if !note.is_empty() {
                    ui.add_space(3.);
                    ui.add(Label::new(RichText::new(note).size(12.).color(MUTED)).wrap());
                }
                ui.add_space(7.);
                ui.horizontal(|ui| {
                    for &(label, style, tip, keeps) in buttons {
                        let button = chat_button(ui, label, style, free, 28., None, false, None);
                        if button.on_hover_text(tip).clicked() {
                            keep = Some(keeps);
                        }
                    }
                    skip = chat_button(ui, "Skip", ChatBtnStyle::Quiet, true, 28., None, false, None).clicked();
                });
            });
        if let Some(keep) = keep {
            if let Err(e) = self.allow_upload(ui.ctx(), keep) {
                self.agent.status = e.to_string();
            }
        } else if skip {
            self.agent.build = None;
            self.agent.uploads.unplugged = false;
        }
    }

    pub(super) fn chat(&mut self, ui: &mut Ui) {
        let panel = ui.max_rect();
        ui.set_min_size(panel.size());
        self.agent.ensure_models(ui.ctx());
        let mut refocus_prompt = false;
        if self.agent.usage.is_open()
            && !self.panes.slash_menu_open()
            && !Popup::is_any_open(ui.ctx())
            && ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.agent.usage.close();
            refocus_prompt = true;
        }

        // Quiet 40px top bar matching the compact workbench scale.
        let header_rect = Rect::from_min_size(panel.min, vec2(panel.width(), 40.));
        ui.painter().rect_filled(header_rect, 0., PANEL);
        ui.painter().hline(panel.x_range(), header_rect.bottom(), Stroke::new(1_f32, rgb(0x26282c)));
        let mut header = pane(ui, header_rect.shrink2(vec2(8., 6.)), "chat-header");
        // API key buttons need the room of the longer "+ New" label.
        let narrow = panel.width() < if self.agent.provider.needs_key() { 345. } else { 300. };
        header.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let mut provider = self.agent.provider;
            let new_w = if narrow { 28. } else { 58. };
            let extra_right = if provider.needs_key() {
                if self.agent.key().is_none() {
                    if narrow { 60. } else { 76. }
                } else if narrow {
                    48.
                } else {
                    60.
                }
            } else {
                0.
            };
            let provider_max_w = (ui.available_width() - new_w - 30. - extra_right - 8.).max(64.);
            let button = chat_button(
                ui,
                provider.label(),
                ChatBtnStyle::Ghost,
                self.agent.ready(),
                28.,
                Some(ChatIcon::Provider(provider)),
                true,
                Some(provider_max_w),
            )
            .on_hover_text("Choose assistant backend");
            if button.clicked() {
                self.agent.detect_clients();
            }
            Popup::menu(&button).frame(chat_popup_frame(ui.style())).width(284.).show(|ui| {
                edge_rows(ui, |ui| {
                    use crate::assistant::provider::ProviderGroup;
                    let offered = |group: ProviderGroup| {
                        Provider::ALL.iter().filter(move |p| p.group() == group && p.offered())
                    };
                    let groups = ProviderGroup::ALL.iter().filter(|&&group| offered(group).next().is_some());
                    for (g_idx, &group) in groups.enumerate() {
                        if g_idx > 0 {
                            separator(ui);
                        }
                        chat_heading(ui, group.label());
                        for &choice in offered(group) {
                            let found = !self.agent.missing.contains(&choice);
                            let (meta, meta_color) = self.provider_meta(choice);
                            let selected = provider == choice;
                            let mut res = chat_menu_row(
                                ui,
                                choice.label(),
                                Some((meta, meta_color)),
                                Some(ChatIcon::Provider(choice)),
                                selected,
                                found,
                                false,
                            );
                            res = match choice.client() {
                                Some(path) if !found => {
                                    res.on_disabled_hover_text(format!("Not installed at {path}"))
                                }
                                Some(path) => res.on_hover_text(format!("Installed at {path}")),
                                None => res,
                            };
                            if res.clicked() {
                                provider = choice;
                            }
                        }
                    }
                    // Not a provider: the conversation happens in the other app.
                    separator(ui);
                    chat_heading(ui, "EXTERNAL APPS");
                    let (status, color) = self.external_apps_status();
                    let (label, meta) = ("Claude Desktop, Cursor…", Some((status.as_str(), color)));
                    if chat_menu_row(ui, label, meta, Some(ChatIcon::Plug), false, true, false)
                        .on_hover_text("Chat in another app that reads this project and proposes changes")
                        .clicked()
                    {
                        self.dialog = Some(Dialog::ExternalApps(Default::default()));
                    }
                })
            });
            // An upload stays in the chat that shows it.
            if provider != self.agent.provider && !self.agent.uploads.busy() {
                self.agent.select(provider);
                self.panes.close_thoughts();
                self.panes.reset_draft();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                let label = if narrow { "+" } else { "+ New" };
                let free = !self.agent.uploads.busy();
                if chat_button(ui, label, ChatBtnStyle::Quiet, free, 28., None, false, None)
                    .on_hover_text("New chat")
                    .clicked()
                {
                    self.agent.reset();
                    self.panes.close_thoughts();
                    self.panes.reset_draft();
                }
                self.chat_history(ui);
                let provider = self.agent.provider;
                if provider.needs_key() {
                    let quiet = ChatBtnStyle::Quiet;
                    let (label, hint, style) = match self.agent.keys.state(provider) {
                        State::Missing => ("API key", "Add an API key", ChatBtnStyle::Amber),
                        State::Failed(_) => ("API key", "Your saved key is not available.", ChatBtnStyle::Amber),
                        State::Waiting => ("API key", "The password store opens your key.", quiet),
                        State::Remembered => {
                            ("Key ✔", "Key saved in your password store. Click to change or remove.", quiet)
                        }
                        State::Session => {
                            ("Key ✔", "Key kept for this session. Click to change or remove.", quiet)
                        }
                    };
                    let key_btn = if narrow {
                        chat_footer_button(ui, label, style, self.agent.ready(), 26., None, false, None)
                    } else {
                        chat_button(ui, label, style, self.agent.ready(), 28., None, false, None)
                    };
                    if key_btn.on_hover_text(hint).clicked() {
                        self.open_api_key_dialog(provider, ui.ctx());
                    }
                }
            });
        });

        // Unified floating composer card resting cleanly on the recessed PAPER canvas.
        let body_rect = Rect::from_min_max(pos2(panel.left(), header_rect.bottom() + 1.), panel.max);
        ui.painter().rect_filled(body_rect, 0., PAPER);

        let queued_h =
            if self.agent.queued.is_empty() { 0. } else { self.agent.queued.len().min(3) as f32 * 26. + 10. };
        let has_attach_strip = !self.agent.images.pending.is_empty() || self.agent.images.loading > 0;
        let attach_h = if has_attach_strip { 56. } else { 0. };
        let composer_height = (panel.height() - 150.).clamp(132. + attach_h, 146. + attach_h);
        let composer_rect = Rect::from_min_max(panel.left_bottom() - vec2(0., composer_height), panel.max);
        let queue_rect = Rect::from_min_max(
            pos2(panel.left() + 10., (composer_rect.top() - queued_h).max(body_rect.top())),
            pos2(panel.right() - 10., composer_rect.top() - if queued_h > 0. { 2. } else { 0. }),
        );

        let stream_rect = Rect::from_min_max(body_rect.min, pos2(panel.right(), queue_rect.top()));
        let mut history = pane(ui, stream_rect.shrink2(vec2(10., 2.)), "conversation");
        if self.panes.changes_open.is_some_and(|index| !self.agent.edits.contains_key(&index)) {
            self.panes.close_changes();
        }
        self.panes.thoughts_open.retain(|index| self.agent.thoughts.contains_key(index));
        let stream_h = history.available_height();
        let mut focus_prompt = false;
        ScrollArea::vertical()
            .stick_to_bottom(self.panes.changes_open.is_none() && self.panes.thoughts_open.is_empty())
            .auto_shrink([false, false])
            .show(&mut history, |ui| {
                focus_prompt = self.conversation(ui, stream_h);
            });

        // Pending steering / queued follow-up prompts shown cleanly above the composer card.
        if !self.agent.queued.is_empty() && queue_rect.height() >= 20. {
            ui.painter().rect(
                queue_rect,
                4.,
                rgb(0x181a1d),
                Stroke::new(1_f32, rgb(0x2b2d32)),
                StrokeKind::Inside,
            );
            let mut qpane = pane(ui, queue_rect.shrink2(vec2(6., 4.)), "queued-prompts");
            let mut send_now = false;
            let mut steer_now = false;
            let mut edit_idx = None;
            let mut drop_idx = None;
            let ready = self.agent.ready();
            let paused = self.agent.queued_paused || (ready && self.agent.build.is_some());
            let can_steer_now = self.can_steer_now();
            let compact_steer = panel.width() < 320.;
            ScrollArea::vertical().id_salt("queued-prompts-scroll").auto_shrink([false, false]).show(
                &mut qpane,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 2.;
                    for (idx, item) in self.agent.queued.iter().enumerate() {
                        let (row_rect, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
                        let mut row = pane(ui, row_rect, &format!("queued-row-{idx}"));
                        row.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.;
                            let (badge, color) = if paused {
                                ("Paused", AMBER)
                            } else if idx == 0 {
                                ("Steer", TEAL)
                            } else {
                                ("Queued", SIM)
                            };
                            ui.label(RichText::new(badge).size(10.5).color(color));
                            let mut right_w = 74.;
                            if idx == 0 && paused && ready {
                                right_w += 42.;
                            } else if idx == 0 && !ready {
                                right_w += if compact_steer { 38. } else { 72. };
                            }
                            let preview_w = (ui.available_width() - right_w).max(24.);
                            let one_line = item.split_whitespace().collect::<Vec<_>>().join(" ");
                            let font = FontId::monospace(11.5);
                            let fitted = fit_label(ui.painter(), &one_line, &font, preview_w);
                            let (trect, tres) = ui.allocate_exact_size(vec2(preview_w, 20.), Sense::hover());
                            text(
                                ui.painter(),
                                pos2(trect.left(), trect.center().y),
                                Align2::LEFT_CENTER,
                                &fitted,
                                11.5,
                                INK,
                            );
                            tres.on_hover_text(item);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 2.;
                                let del =
                                    chat_footer_button(ui, "×", ChatBtnStyle::Quiet, true, 20., None, false, None);
                                if del.on_hover_text("Remove follow-up").clicked() {
                                    drop_idx = Some(idx);
                                }
                                let edit = chat_footer_button(
                                    ui,
                                    "Edit",
                                    ChatBtnStyle::Quiet,
                                    true,
                                    20.,
                                    None,
                                    false,
                                    None,
                                );
                                if edit.on_hover_text("Move back to prompt box").clicked() {
                                    edit_idx = Some(idx);
                                }
                                if idx == 0 && paused && ready {
                                    let go = chat_footer_button(
                                        ui,
                                        "Send",
                                        ChatBtnStyle::Blue,
                                        true,
                                        20.,
                                        None,
                                        false,
                                        None,
                                    );
                                    if go.on_hover_text("Send follow-up now").clicked() {
                                        send_now = true;
                                    }
                                } else if idx == 0 && !ready {
                                    let label = if compact_steer { "Now" } else { "Steer now" };
                                    let btn = chat_footer_button_id(
                                        ui,
                                        Id::new(("chat", "steer-now")),
                                        label,
                                        ChatBtnStyle::Dim,
                                        can_steer_now,
                                        20.,
                                        None,
                                        false,
                                        None,
                                    );
                                    let steer_tip = if can_steer_now {
                                        "Interrupt current step and steer immediately"
                                    } else if self.agent.uploads.sending() {
                                        "Wait until the upload finishes"
                                    } else if self.dialog.is_some() {
                                        "Close the open dialog first"
                                    } else {
                                        "Cannot steer right now"
                                    };
                                    if btn.on_hover_text(steer_tip).clicked() {
                                        steer_now = true;
                                    }
                                }
                            });
                        });
                    }
                },
            );
            if let Some(idx) = drop_idx {
                self.agent.remove_queued(idx);
            } else if let Some(idx) = edit_idx {
                if let Some(text) = self.agent.remove_queued(idx) {
                    let prev = std::mem::replace(&mut self.panes.draft, text);
                    if !prev.trim().is_empty() {
                        self.agent.queued.insert(idx, prev);
                        self.agent.sync_steer();
                    }
                    focus_prompt = true;
                }
            } else if steer_now {
                self.steer_now(ui.ctx());
            } else if send_now {
                self.dispatch_queued(ui.ctx());
            }
        }

        // Handle files dragged-and-dropped onto the chat panel.
        let (hovering_files, dropped_files) = ui.ctx().input(|i| {
            let over_panel = i.pointer.hover_pos().is_none_or(|pos| panel.contains(pos));
            (
                !i.raw.hovered_files.is_empty() && over_panel,
                if over_panel { i.raw.dropped_files.clone() } else { Vec::new() },
            )
        });
        if !dropped_files.is_empty() {
            if !self.agent.ready() {
                self.agent.status = "Finish the current request first.".into();
            } else if let Some(reason) = self.agent.image_disabled_reason() {
                self.agent.status = reason;
            } else {
                let mut inputs = Vec::new();
                for file in dropped_files {
                    if let Some(bytes) = file.bytes {
                        let name = (!file.name.is_empty()).then_some(file.name);
                        inputs.push(ImageInput::Bytes { bytes: bytes.to_vec(), name });
                    } else if let Some(path) = file.path {
                        inputs.push(ImageInput::Path(path));
                    }
                }
                if !inputs.is_empty()
                    && let Some(err) = self.agent.images.attach(inputs, ui.ctx())
                {
                    self.agent.status = err;
                }
            }
        }

        // Unified card: [context strip] [optional attachment strip] [prompt textarea] [Agent|Chat · model · Auto · Attach · Send]
        let card_rect = Rect::from_min_max(
            pos2(composer_rect.left() + 10., composer_rect.top() + 4.),
            pos2(composer_rect.right() - 10., composer_rect.bottom() - 10.),
        );
        let ctx_rect = Rect::from_min_size(card_rect.min, vec2(card_rect.width(), 26.));
        let attach_rect =
            Rect::from_min_size(pos2(card_rect.left(), ctx_rect.bottom()), vec2(card_rect.width(), attach_h));
        let footer_rect = Rect::from_min_max(
            pos2(card_rect.left() + 5., card_rect.bottom() - 33.),
            pos2(card_rect.right() - 5., card_rect.bottom() - 3.),
        );
        let input_rect = Rect::from_min_max(
            pos2(card_rect.left() + 9., attach_rect.bottom() + 5.),
            pos2(card_rect.right() - 9., footer_rect.top() - 2.),
        );
        let mut input = pane(ui, input_rect, "draft");
        let id = input.id().with("prompt");
        if focus_prompt || refocus_prompt {
            input.memory_mut(|m| m.request_focus(id));
            ui.ctx().request_repaint();
        }
        let focused = input.memory(|m| m.has_focus(id));
        let card_stroke = if hovering_files {
            Stroke::new(1.5_f32, SIM)
        } else if focused {
            Stroke::new(1_f32, rgb(0x4a5b82))
        } else {
            Stroke::new(1_f32, rgb(0x33353b))
        };
        ui.painter().rect(card_rect, 4., rgb(0x181a1d), card_stroke, StrokeKind::Inside);

        // Top integrated context strip inside the card.
        ui.painter().rect_filled(
            ctx_rect.shrink2(vec2(1., 1.)),
            CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            rgb(0x15171a),
        );
        ui.painter().hline(
            (card_rect.left() + 1.)..=(card_rect.right() - 1.),
            ctx_rect.bottom(),
            Stroke::new(1_f32, rgb(0x232529)),
        );
        let enabled = self.agent.ready();
        let shared_names = (!self.agent.chat_only)
            .then(|| self.project.shared_files().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", "));
        let mut ctx_bar = pane(ui, ctx_rect.shrink2(vec2(7., 3.)), "chat-context");
        let attach_reason = self.agent.image_disabled_reason();
        let at_limit = self.agent.images.pending.len() + self.agent.images.loading >= MAX_PER_PROMPT;
        let can_attach = self.agent.ready() && attach_reason.is_none() && !at_limit;
        let attach_tip = if let Some(reason) = attach_reason {
            reason
        } else if at_limit {
            format!("Up to {MAX_PER_PROMPT} images per message")
        } else {
            "Attach images (PNG, JPEG, BMP) · or paste / drag & drop".into()
        };
        let mut open_attach = false;
        ctx_bar.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if self.agent.chat_only {
                ui.label(RichText::new("Chat only · files not sent").size(11.).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let attach_btn = chat_footer_button_id(
                        ui,
                        Id::new(("chat", "attach-image")),
                        "",
                        ChatBtnStyle::Quiet,
                        can_attach,
                        20.,
                        Some(ChatIcon::Image),
                        false,
                        None,
                    );
                    attach_btn.widget_info(|| WidgetInfo::labeled(WidgetType::Button, can_attach, "Attach image"));
                    if attach_btn.on_hover_text(attach_tip.clone()).clicked() {
                        open_attach = true;
                    }
                });
            } else {
                let board_label = self.board_name();
                let board_short = short_board_name(&board_label);
                let has_agents = self.project.files.contains_key("AGENTS.md") && panel.width() >= 260.;
                let right_reserve = 26. + if has_agents { 68. } else { 0. };
                let has_graph = self.project.graph.is_some();
                let wiring_reserve = if has_graph { 48. } else { 0. };
                let board_max = (ui.available_width() - right_reserve - 16.).clamp(48., 112.);
                let board_shown = fit_label(ui.painter(), board_short, &FontId::monospace(11.), board_max);
                let board_style = if self.on_board { ChipStyle::Board } else { ChipStyle::Sim };
                let board_mode = if self.on_board { "Hardware" } else { "Simulator" };
                context_chip(ui, &board_shown, board_style)
                    .on_hover_text(format!("Board: {board_label} ({board_mode})"));
                let sketch = self.project.main();
                let extra = self
                    .project
                    .shared_files()
                    .filter(|(name, _)| name.as_str() != sketch && name.as_str() != "AGENTS.md")
                    .count();
                let file_chip = if extra > 0 { format!("{sketch} +{extra}") } else { sketch };
                let avail = ui.available_width() - right_reserve;
                let file_budget =
                    if has_graph && avail > wiring_reserve + 52. { avail - wiring_reserve } else { avail };
                if file_budget > 44. {
                    let shown =
                        fit_label(ui.painter(), &file_chip, &FontId::monospace(11.), (file_budget - 10.).max(24.));
                    let file_res = context_chip(ui, &shown, ChipStyle::Neutral);
                    if let Some(names) = &shared_names {
                        file_res.on_hover_text(format!("Shared files: {names}"));
                    }
                }
                if has_graph && ui.available_width() - right_reserve > 48. {
                    context_chip(ui, "wiring", ChipStyle::Neutral).on_hover_text("Circuit wiring included");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let attach_btn = chat_footer_button_id(
                        ui,
                        Id::new(("chat", "attach-image")),
                        "",
                        ChatBtnStyle::Quiet,
                        can_attach,
                        20.,
                        Some(ChatIcon::Image),
                        false,
                        None,
                    );
                    attach_btn.widget_info(|| WidgetInfo::labeled(WidgetType::Button, can_attach, "Attach image"));
                    if attach_btn.on_hover_text(attach_tip.clone()).clicked() {
                        open_attach = true;
                    }
                    if has_agents {
                        let font = FontId::monospace(11.);
                        let galley = ui.painter().layout_no_wrap("AGENTS.md".into(), font, MUTED);
                        let (rect, mut res) = ui.allocate_exact_size(
                            vec2((galley.size().x + 8.).ceil(), 19.),
                            if enabled { Sense::click() } else { Sense::hover() },
                        );
                        if enabled {
                            res = res.on_hover_cursor(CursorIcon::PointingHand);
                        }
                        let hovered = enabled && (res.hovered() || res.has_focus());
                        if hovered {
                            ui.painter().rect_filled(rect, 2., rgb(0x25272d));
                        }
                        let fg = if !enabled {
                            rgb(0x6c6e74)
                        } else if hovered {
                            Color32::WHITE
                        } else {
                            rgb(0x888b92)
                        };
                        text(ui.painter(), rect.center(), Align2::CENTER_CENTER, "AGENTS.md", 11., fg);
                        if res.on_hover_text("Open project instructions").clicked() {
                            self.active = "AGENTS.md".into();
                            self.wiring = false;
                            self.panes.section = FILES;
                        }
                    }
                });
            }
        });
        if open_attach {
            match folder::choose_images(ui.ctx().clone(), "Attach images") {
                Ok(req) => self.agent.images.chooser = Some(req),
                Err(e) => self.agent.status = format!("Could not open file chooser. {e}"),
            }
        }

        if has_attach_strip {
            ui.painter().hline(
                (card_rect.left() + 1.)..=(card_rect.right() - 1.),
                attach_rect.bottom(),
                Stroke::new(1_f32, rgb(0x232529)),
            );
            let mut strip = pane(ui, attach_rect.shrink2(vec2(8., 5.)), "chat-attachments");
            let mut remove_idx = None;
            let mut preview_att = None;
            let folder = self.chats.folder().to_owned();
            let vision_ok = self.agent.current_model_supports_images();
            let pending_metas: Vec<Attachment> =
                self.agent.images.pending.iter().map(|p| p.meta.clone()).collect();
            let loading = self.agent.images.loading;
            ScrollArea::horizontal().id_salt("composer-thumbs").auto_shrink([false, false]).show(
                &mut strip,
                |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        for (idx, meta) in pending_metas.iter().enumerate() {
                            let tex = self.agent.images.thumbnail(meta, &self.book, &folder, ui.ctx()).cloned();
                            let (clicked, removed) =
                                image_thumbnail(ui, ("pending", idx, &meta.hash), 44., tex.as_ref(), meta, true);
                            if removed {
                                remove_idx = Some(idx);
                            } else if clicked {
                                preview_att = Some(meta.clone());
                            }
                        }
                        for i in 0..loading {
                            let (r, _) = ui.allocate_exact_size(vec2(44., 44.), Sense::hover());
                            ui.painter().rect(
                                r,
                                3.,
                                rgb(0x1f2126),
                                Stroke::new(1_f32, rgb(0x34373e)),
                                StrokeKind::Inside,
                            );
                            ui.put(
                                Rect::from_center_size(r.center(), vec2(14., 14.)),
                                Spinner::new().size(14.).color(TEAL),
                            );
                            let _ = i;
                        }
                        if !vision_ok && !pending_metas.is_empty() {
                            ui.label(RichText::new("Model cannot read images").size(11.).color(AMBER));
                        }
                    });
                },
            );
            if let Some(idx) = remove_idx {
                self.agent.images.remove_pending(idx);
            } else if let Some(att) = preview_att {
                self.agent.images.open_preview(att, &self.book, &folder, ui.ctx());
            }
        }

        // Ctrl+V / Cmd+V in composer: egui-winit intercepts key-down for paste and only emits
        // Event::Paste when the clipboard holds text, dropping key-down silently for images while
        // still delivering key-up. Handle both key-down (tests/non-winit) and key-up (winit).
        if focused && enabled && !Popup::is_any_open(input.ctx()) {
            let (saw_down, saw_up, saw_text_paste) = input.input(|i| {
                let down = i.events.iter().any(|ev| {
                    matches!(ev, Event::Key { key: Key::V, pressed: true, modifiers, .. } if modifiers.command)
                });
                let up = i.events.iter().any(|ev| {
                    matches!(ev, Event::Key { key: Key::V, pressed: false, modifiers, .. } if modifiers.command)
                });
                let text_paste = i.events.iter().any(|ev| matches!(ev, Event::Paste(t) if !t.is_empty()));
                (down, up, text_paste)
            });
            if self.agent.images.should_paste_image(saw_down, saw_up, saw_text_paste)
                && self.agent.current_model_supports_images()
                && let Some(err) = self.agent.images.attach(vec![ImageInput::Clipboard], ui.ctx())
            {
                self.agent.status = err;
            }
        }

        if self.panes.slash_dismissed.as_deref().is_some_and(|d| d != self.panes.draft) {
            self.panes.slash_dismissed = None;
        }
        let slash_matches = if self.panes.slash_menu_open() && enabled && !Popup::is_any_open(input.ctx()) {
            matching_slash_commands(&self.panes.draft)
        } else {
            Vec::new()
        };
        if !slash_matches.is_empty() && self.panes.slash_index >= slash_matches.len() {
            self.panes.slash_index = 0;
        }
        let mut slash_run: Option<&'static str> = None;
        let mut slash_tab_complete = false;
        if focused && input.is_enabled() && !slash_matches.is_empty() {
            let count = slash_matches.len();
            input.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    self.panes.slash_index = (self.panes.slash_index + 1) % count;
                } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    self.panes.slash_index = (self.panes.slash_index + count - 1) % count;
                } else if i.consume_key(Modifiers::NONE, Key::Escape) {
                    self.panes.slash_dismissed = Some(self.panes.draft.clone());
                } else if i.consume_key(Modifiers::NONE, Key::Tab) {
                    slash_tab_complete = true;
                }
            });
            if slash_tab_complete {
                let picked = slash_matches[self.panes.slash_index].name;
                self.panes.draft = format!("/{picked}");
                self.panes.slash_index = 0;
            }
        }

        let enter = focused
            && input.is_enabled()
            && !Popup::is_any_open(input.ctx())
            && input.input_mut(|i| {
                // consume_key ignores extra Shift modifiers, which would eat newlines.
                let before = i.events.len();
                i.events.retain(|event| {
                    !matches!(event,
                        Event::Key { key: Key::Enter, pressed: true, modifiers, .. }
                            if modifiers.is_none()
                    )
                });
                i.events.len() != before
            });
        if enter && !slash_matches.is_empty() {
            slash_run = Some(slash_matches[self.panes.slash_index].name);
        }
        let hint_text = if enabled {
            format!("Ask {}…", self.agent.provider.label())
        } else {
            "Steer the assistant…".into()
        };
        let draft = ScrollArea::vertical().show(&mut input, |ui| {
            ui.add(
                TextEdit::multiline(&mut self.panes.draft)
                    .id(id)
                    .hint_text(hint_text)
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            )
        });
        if focus_prompt {
            input.memory_mut(|m| m.request_focus(id));
        }
        let hover_rect = Rect::from_min_max(
            pos2(card_rect.left() + 1., attach_rect.bottom() + 1.),
            pos2(card_rect.right() - 1., footer_rect.top()),
        );
        field_hover(ui.painter(), hover_rect, &draft.inner);

        // Floating `/` command autocomplete menu right above the composer card.
        if self.panes.slash_dismissed.as_deref().is_some_and(|d| d != self.panes.draft) {
            self.panes.slash_dismissed = None;
        }
        let slash_matches = if self.panes.slash_menu_open()
            && enabled
            && !Popup::is_any_open(input.ctx())
            && slash_run.is_none()
        {
            matching_slash_commands(&self.panes.draft)
        } else {
            Vec::new()
        };
        if !slash_matches.is_empty() && self.panes.slash_index >= slash_matches.len() {
            self.panes.slash_index = 0;
        }
        if !slash_matches.is_empty() {
            let menu_w = card_rect.width().max(220.);
            let menu_h = slash_matches.len() as f32 * 26. + 2.;
            let menu_anchor = if self.agent.queued.is_empty() { card_rect.top() } else { queue_rect.top() };
            let menu_y = (menu_anchor - 6. - menu_h).max(header_rect.bottom() + 4.);
            Area::new(Id::new("chat-slash-menu"))
                .order(Order::Foreground)
                .fixed_pos(pos2(card_rect.left(), menu_y))
                .show(ui.ctx(), |ui| {
                    let mut frame = chat_popup_frame(ui.style());
                    frame.shadow =
                        Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(110) };
                    frame.show(ui, |ui| {
                        ui.set_width(menu_w - 2.);
                        edge_rows(ui, |ui| {
                            for (idx, cmd) in slash_matches.iter().enumerate() {
                                let selected = idx == self.panes.slash_index;
                                let (rect, res) =
                                    ui.allocate_exact_size(vec2(ui.available_width(), 26.), Sense::click());
                                let res = res.on_hover_cursor(CursorIcon::PointingHand);
                                if res.hovered() {
                                    self.panes.slash_index = idx;
                                }
                                let hot = selected || res.hovered();
                                let p = ui.painter();
                                if hot {
                                    fill_row(ui, rect, CHAT_CHOSEN);
                                }
                                if selected {
                                    text(
                                        p,
                                        pos2(rect.left() + 8., rect.center().y),
                                        Align2::LEFT_CENTER,
                                        ">",
                                        11.5,
                                        SIM,
                                    );
                                }
                                let badge = match cmd.name {
                                    "auto" if !self.agent.chat_only => Some(if self.agent.auto.on {
                                        ("ON", AMBER)
                                    } else {
                                        ("OFF", rgb(0x6d7280))
                                    }),
                                    "agent" if !self.agent.chat_only => Some(("Active", SIM)),
                                    "chat" if self.agent.chat_only => Some(("Active", SIM)),
                                    _ => None,
                                };
                                let mut right = rect.right() - 10.;
                                if let Some((tag, color)) = badge {
                                    let galley = p.layout_no_wrap(tag.to_owned(), FontId::monospace(10.5), color);
                                    right -= galley.size().x;
                                    p.galley(pos2(right, rect.center().y - galley.size().y * 0.5), galley, color);
                                    right -= 8.;
                                }
                                let name_text = format!("/{}", cmd.name);
                                let name_color = if selected { SIM } else { Color32::WHITE };
                                let name_galley = p.layout_no_wrap(name_text, FontId::monospace(12.), name_color);
                                let name_x = rect.left() + 22.;
                                p.galley(
                                    pos2(name_x, rect.center().y - name_galley.size().y * 0.5),
                                    name_galley.clone(),
                                    name_color,
                                );
                                let desc_x = name_x + name_galley.size().x + 8.;
                                let desc_avail = (right - desc_x).max(0.);
                                if desc_avail > 20. {
                                    let desc_font = FontId::monospace(11.);
                                    let desc_shown = fit_label(p, cmd.summary, &desc_font, desc_avail);
                                    let desc_color = if selected { rgb(0x9ca4b8) } else { rgb(0x6d7280) };
                                    let desc_galley = p.layout_no_wrap(desc_shown, desc_font, desc_color);
                                    p.galley(
                                        pos2(desc_x, rect.center().y - desc_galley.size().y * 0.5),
                                        desc_galley,
                                        desc_color,
                                    );
                                }
                                if res.clicked() {
                                    slash_run = Some(cmd.name);
                                }
                            }
                        });
                    });
                });
        }

        let mut controls = pane(ui, footer_rect, "chat-controls");
        let busy = !self.agent.ready();
        let draft_non_empty = !self.panes.draft.trim().is_empty();
        let has_images = !self.agent.images.pending.is_empty();
        let images_ok = !has_images || self.agent.current_model_supports_images();
        let can_send =
            self.agent.ready() && self.agent.images.loading == 0 && images_ok && (draft_non_empty || has_images);
        let can_queue = busy && draft_non_empty && !self.panes.draft.trim_start().starts_with('/');
        if enter && busy && self.panes.draft.trim_start().starts_with('/') {
            self.agent.status = "Finish or stop the current request before running slash commands.".into();
        }
        let mut send = enter && !busy;
        let mut queue = enter && can_queue && slash_run.is_none();
        controls.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            let mut chat = self.agent.chat_only;
            Frame::new()
                .inner_margin(Margin::same(1))
                .corner_radius(3)
                .fill(FIELD)
                .stroke(Stroke::new(1_f32, rgb(0x2b2d32)))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 1.;
                    for (text_label, is_chat) in [("Agent", false), ("Chat", true)] {
                        let active = chat == is_chat;
                        let w = (ui
                            .painter()
                            .layout_no_wrap(text_label.to_owned(), FontId::monospace(11.), INK)
                            .size()
                            .x
                            + 8.)
                            .ceil();
                        let (rect, mut res) = ui.allocate_exact_size(
                            vec2(w, 20.),
                            if enabled { Sense::click() } else { Sense::hover() },
                        );
                        if enabled {
                            res = res.on_hover_cursor(CursorIcon::PointingHand);
                        }
                        if !is_chat {
                            res = res.on_hover_text("Includes project files and wiring");
                        } else {
                            res = res.on_hover_text("Chat only without sharing project files");
                        }
                        let hovered = enabled && (res.hovered() || res.has_focus());
                        let fill = if active {
                            rgb(0x2c2e34)
                        } else if hovered {
                            rgb(0x212328)
                        } else {
                            Color32::TRANSPARENT
                        };
                        let fg = if !enabled {
                            rgb(0x6c6e74)
                        } else if active || hovered {
                            Color32::WHITE
                        } else {
                            MUTED
                        };
                        if fill != Color32::TRANSPARENT {
                            ui.painter().rect_filled(rect, 2., fill);
                        }
                        text(ui.painter(), rect.center(), Align2::CENTER_CENTER, text_label, 11., fg);
                        if res.clicked() {
                            chat = is_chat;
                        }
                    }
                });
            self.agent.set_chat_only(chat);

            let models = self.agent.choices();
            let current = models.get(self.agent.model);
            let efforts =
                LEVELS.iter().copied().filter(|l| current.is_some_and(|m| m.accepts(l))).collect::<Vec<_>>();
            let has_effort = !efforts.is_empty();
            let level = current.and_then(|m| self.agent.level(m));
            let compact_auto = panel.width() < 305.;
            let auto_w = if chat {
                0.
            } else if compact_auto {
                27.
            } else {
                55.
            };
            // The board that the assistant may upload to.
            let allowed = (!chat && self.agent.uploads.allowed(Asker::Chat)).then(|| self.board().name);
            let allowed = allowed.map(|name| name.strip_prefix("Arduino ").unwrap_or(name));
            let board_w = allowed.map_or(0., |name| {
                if compact_auto {
                    return 27.;
                }
                let width = ui.painter().layout_no_wrap(name.to_owned(), FontId::monospace(11.5), INK).size().x;
                (width + 27.).min(BOARD_WIDTH) + 3.
            });
            let send_w = 27. + board_w + if can_queue { 27. } else { 0. };
            let model_max_w = (ui.available_width() - auto_w - send_w - 4.).max(64.);

            if models.is_empty() {
                let note = if self.agent.catalog.loading() {
                    "Detecting…"
                } else if self.agent.provider.needs_key() && self.agent.key().is_none() {
                    let waits = self.agent.keys.state(self.agent.provider) == State::Waiting;
                    if waits { "Opening key…" } else { "Add API key" }
                } else {
                    "No models"
                };
                let retry = note == "No models" && self.agent.ready();
                if chat_footer_button(ui, note, ChatBtnStyle::Quiet, retry, 24., None, false, Some(model_max_w))
                    .on_hover_text("Check for models again")
                    .clicked()
                {
                    self.agent.refresh_models(ui.ctx());
                }
            } else {
                let current_raw = current.map_or("", |m| m.id.as_str());
                let current_display = current.map(|m| m.display()).unwrap_or_default();
                // The client has not named its default yet.
                let unnamed = self.agent.provider.builtin().first().is_some_and(|m| m.id == current_raw);
                let btn_label = match level.map(Provider::display_effort) {
                    Some(level) => format!("{current_display} · {level}"),
                    None if unnamed && self.agent.catalog.loading() => "Detecting…".to_owned(),
                    None => current_display.clone(),
                };
                let mut tip = if let Some(level) = level.map(Provider::display_effort) {
                    format!("Model: {current_display} ({current_raw})\nThinking Level: {level}")
                } else if unnamed {
                    format!("{} chooses the model and thinking level", self.agent.provider.label())
                } else if current_display == current_raw {
                    current_raw.to_owned()
                } else {
                    format!("{current_display} ({current_raw})")
                };
                if let Some(error) = &self.agent.catalog.error {
                    tip += &format!("\nShowing the built-in list. {error}");
                }
                let model_btn = chat_footer_button(
                    ui,
                    &btn_label,
                    ChatBtnStyle::Quiet,
                    self.agent.ready(),
                    24.,
                    None,
                    true,
                    Some(model_max_w),
                )
                .on_hover_text(tip);
                let pop_id = Popup::default_response_id(&model_btn);
                if model_btn.clicked() {
                    self.panes.model_search.clear();
                    if !Popup::is_id_open(ui.ctx(), pop_id) {
                        self.agent.model_list_opened(ui.ctx());
                    }
                }
                let left_w = if has_effort { 252. } else { 282. };
                let right_w = 172.;
                let popup_w = left_w + if has_effort { right_w + 1. } else { 0. };
                let show_search = models.len() > 4 || self.agent.provider.builtin().is_empty();
                Popup::from_toggle_button_response(&model_btn)
                    .frame(chat_popup_frame(ui.style()))
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .width(popup_w)
                    .show(|ui| {
                        let query = self.panes.model_search.trim().to_ascii_lowercase();
                        let matched_count = models
                            .iter()
                            .filter(|model| {
                                query.is_empty()
                                    || model.id.to_ascii_lowercase().contains(&query)
                                    || model.display().to_ascii_lowercase().contains(&query)
                            })
                            .count();
                        let list_h = (matched_count as f32 * 28.).clamp(28., 252.);
                        let search_h = if show_search { 42. } else { 0. };
                        let right_h = if has_effort { 34. + efforts.len() as f32 * 28. } else { 0. };
                        let col_h = (search_h + list_h).max(right_h);

                        edge_rows(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                // Left column: searchable model list filling its full slot.
                                ui.allocate_ui_with_layout(vec2(left_w, col_h), Layout::top_down(Align::Min), |ui| {
                                    ui.set_width(left_w);
                                    ui.set_min_height(col_h);
                                    if show_search {
                                        let search_id = ui.id().with("model-filter");
                                        let (srect, _) = ui.allocate_exact_size(vec2(left_w, 42.), Sense::hover());
                                        let resp = search_line(
                                            ui,
                                            srect.shrink(6.),
                                            search_id,
                                            TextEdit::singleline(&mut self.panes.model_search),
                                            "Search models…",
                                        );
                                        if model_btn.clicked() {
                                            resp.request_focus();
                                        }
                                    }
                                    let mut any = false;
                                    let avail_list_h = (col_h - search_h).max(list_h);
                                    let mut draw_list = |ui: &mut Ui| {
                                        ui.set_width(left_w);
                                        for (idx, model) in models.iter().enumerate() {
                                            let (raw, display) = (&model.id, model.display());
                                            if !query.is_empty()
                                                && !raw.to_ascii_lowercase().contains(&query)
                                                && !display.to_ascii_lowercase().contains(&query)
                                            {
                                                continue;
                                            }
                                            any = true;
                                            let selected = idx == self.agent.model;
                                            let mut row =
                                                chat_menu_row(ui, &display, None, None, selected, true, true);
                                            if display != *raw {
                                                row = row.on_hover_text(raw);
                                            }
                                            if row.clicked() {
                                                self.agent.choose_model(idx);
                                                self.panes.model_search.clear();
                                                if self.agent.level(model).is_none() {
                                                    Popup::close_id(ui.ctx(), pop_id);
                                                }
                                            }
                                        }
                                        if !any {
                                            chat_heading(ui, "No matching models");
                                        }
                                    };
                                    if matched_count > 8 {
                                        ScrollArea::vertical()
                                            .id_salt("model-list")
                                            .max_height(avail_list_h)
                                            .auto_shrink([false, false])
                                            .show(ui, draw_list);
                                    } else {
                                        draw_list(ui);
                                    }
                                });

                                // Right column: Thinking Level (when supported by this model)
                                if has_effort {
                                    let (line, _) = ui.allocate_exact_size(vec2(1., col_h), Sense::hover());
                                    ui.painter().rect_filled(line, 0., rgb(0x303645));
                                    ui.allocate_ui_with_layout(
                                        vec2(right_w, col_h),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.set_width(right_w);
                                            let (hrect, _) =
                                                ui.allocate_exact_size(vec2(right_w, 34.), Sense::hover());
                                            text(
                                                ui.painter(),
                                                pos2(hrect.left() + 9., hrect.center().y),
                                                Align2::LEFT_CENTER,
                                                "Thinking Level",
                                                12.,
                                                MUTED,
                                            );
                                            ui.painter().hline(
                                                hrect.x_range(),
                                                hrect.bottom() - 1.,
                                                Stroke::new(1_f32, rgb(0x303645)),
                                            );
                                            for &effort in &efforts {
                                                let selected = level == Some(effort);
                                                let label = Provider::display_effort(effort);
                                                if chat_menu_row(ui, label, None, None, selected, true, true)
                                                    .clicked()
                                                {
                                                    self.agent.effort = Some(effort);
                                                }
                                            }
                                        },
                                    );
                                }
                            });
                            if let Some(error) = &self.agent.catalog.error {
                                let (line, _) = ui.allocate_exact_size(vec2(popup_w, 1.), Sense::hover());
                                ui.painter().rect_filled(line, 0., rgb(0x303645));
                                Frame::new().inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
                                    ui.set_width((popup_w - 20.).max(0.));
                                    ui.add(Label::new(RichText::new(error).size(11.5).color(AMBER)).wrap());
                                });
                            }
                        });
                    });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                let send_id = Id::new(("chat", "send"));
                let send_btn = if busy {
                    let res = chat_footer_button_id(
                        ui,
                        send_id,
                        "",
                        ChatBtnStyle::Danger,
                        true,
                        24.,
                        Some(ChatIcon::Stop),
                        false,
                        None,
                    );
                    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Stop"));
                    res.on_hover_text("Stop")
                } else {
                    let style = if can_send { ChatBtnStyle::Blue } else { ChatBtnStyle::Default };
                    let res = chat_footer_button_id(
                        ui,
                        send_id,
                        "",
                        style,
                        can_send,
                        24.,
                        Some(ChatIcon::Send),
                        false,
                        None,
                    );
                    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, can_send, "Send"));
                    res.on_hover_text("Send · Enter sends · Shift+Enter adds a line")
                };
                if send_btn.clicked() {
                    if busy {
                        self.agent.pause_queue();
                        if self.agent.verifying() {
                            self.cancel_run();
                        } else if self.agent.uploads.busy() {
                            self.stop_asked_upload();
                        } else {
                            self.agent.cancel();
                        }
                    } else {
                        send = true;
                    }
                }
                if can_queue {
                    let q_btn = chat_footer_button_id(
                        ui,
                        Id::new(("chat", "queue")),
                        "",
                        ChatBtnStyle::Blue,
                        true,
                        24.,
                        Some(ChatIcon::Send),
                        false,
                        None,
                    );
                    q_btn.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Steer at next step"));
                    if q_btn
                        .on_hover_text("Steer at next step · Enter adds · Shift+Enter adds a line")
                        .clicked()
                    {
                        queue = true;
                    }
                }
                if !chat {
                    let auto_label = if compact_auto { "" } else { "Auto" };
                    let auto_style = if self.agent.auto.on { ChatBtnStyle::Amber } else { ChatBtnStyle::Quiet };
                    let hint = if self.agent.auto.on {
                        let limit = self.agent.auto.limit.map(|limit| format!(", up to {limit} times for each message"));
                        format!(
                            "Auto is on. In projects that you trust, the assistant builds, simulates and fixes by itself{}.",
                            limit.unwrap_or_default()
                        )
                    } else {
                        "Auto is off. You start each build and simulation.".into()
                    };
                    let auto_btn = chat_footer_button_id(
                        ui,
                        Id::new(("chat", "auto")),
                        auto_label,
                        auto_style,
                        enabled,
                        24.,
                        Some(ChatIcon::Turbo),
                        false,
                        None,
                    );
                    auto_btn.widget_info(|| {
                        WidgetInfo::selected(WidgetType::Button, enabled, self.agent.auto.on, "Auto")
                    });
                    if auto_btn.on_hover_text(hint).clicked() {
                        self.agent.auto.on = !self.agent.auto.on;
                    }
                    if let Some(name) = allowed {
                        let button = chat_footer_button_id(
                            ui,
                            Id::new(("chat", "board")),
                            if compact_auto { "" } else { name },
                            ChatBtnStyle::Primary,
                            true,
                            24.,
                            Some(ChatIcon::Dot),
                            false,
                            Some(BOARD_WIDTH),
                        );
                        button.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, true, name));
                        let hint = format!("The assistant may upload to {}. Click to end this.", self.board().name);
                        if button.on_hover_text(hint).clicked() {
                            self.end_uploads(Some(Asker::Chat));
                        }
                    }
                }
            });
        });
        if let Some(cmd) = slash_run {
            self.panes.draft.clear();
            self.panes.slash_index = 0;
            self.panes.slash_dismissed = None;
            self.execute_slash_command(&format!("/{cmd}"), ui.ctx());
            ui.memory_mut(|m| m.request_focus(id));
        } else if queue && can_queue {
            let text = std::mem::take(&mut self.panes.draft);
            self.panes.slash_index = 0;
            self.panes.slash_dismissed = None;
            self.agent.queue(text);
            ui.memory_mut(|m| m.request_focus(id));
        } else if send && can_send {
            let text = std::mem::take(&mut self.panes.draft);
            self.panes.slash_index = 0;
            self.panes.slash_dismissed = None;
            if !self.execute_slash_command(&text, ui.ctx())
                && let Err(e) = self.send_agent(&text, ui.ctx().clone())
            {
                self.panes.draft = text;
                self.agent.status = e.to_string();
            }
        }

        let usage_model = self.agent.choices().get(self.agent.model).map(|m| m.display()).unwrap_or_default();
        if self.agent.usage.show(
            ui.ctx(),
            stream_rect,
            self.agent.provider,
            self.agent.keys.get(self.agent.provider),
            &usage_model,
            self.agent.messages.len(),
        ) {
            ui.memory_mut(|m| m.request_focus(id));
            ui.ctx().request_repaint();
        }
        if let Some(preview) = &self.agent.images.preview
            && image_preview_overlay(ui.ctx(), preview)
        {
            self.agent.images.close_preview();
            ui.memory_mut(|m| m.request_focus(id));
            ui.ctx().request_repaint();
        }
    }
}
