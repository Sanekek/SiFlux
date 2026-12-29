//! Composer footer bar: mode switch, model/effort picker, queue, auto and send controls.
use super::*;

impl App {
    pub(super) fn chat_footer(
        &mut self,
        ui: &mut Ui,
        panel: Rect,
        footer_rect: Rect,
        enabled: bool,
        enter: bool,
        has_slash: bool,
    ) -> (bool, bool, bool, bool) {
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
        let mut queue = enter && can_queue && !has_slash;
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
        (send, queue, can_send, can_queue)
    }
}
