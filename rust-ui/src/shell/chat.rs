//! Assistant sidebar: header bar, provider menu, queued prompts and module entry points.
//!
//! Submodules: `widgets`, `conversation`, `composer` and `footer`.
mod composer;
mod conversation;
mod footer;
mod widgets;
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
use widgets::*;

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

impl App {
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
                                    let text = if cfg!(target_os = "linux") {
                                        format!("Not installed at {path}")
                                    } else {
                                        "Official CLI not found".to_owned()
                                    };
                                    res.on_disabled_hover_text(text)
                                }
                                Some(path) => {
                                    let text = if cfg!(target_os = "linux") {
                                        format!("Installed at {path}")
                                    } else {
                                        "Official CLI installed".to_owned()
                                    };
                                    res.on_hover_text(text)
                                }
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
        self.panes.thoughts_open.retain(|index| self.agent.thoughts.contains_key(&index));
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

        self.chat_composer(
            ui,
            panel,
            stream_rect,
            composer_rect,
            header_rect.bottom(),
            queue_rect.top(),
            attach_h,
            focus_prompt,
            refocus_prompt,
        );
    }
}
