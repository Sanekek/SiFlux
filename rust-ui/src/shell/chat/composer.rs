//! Composer card: drag-and-drop, context chips, attachments, input, slash menu and overlays.
use super::*;

impl App {
    #[expect(clippy::too_many_arguments)]
    pub(super) fn chat_composer(
        &mut self,
        ui: &mut Ui,
        panel: Rect,
        stream_rect: Rect,
        composer_rect: Rect,
        header_bottom: f32,
        queue_top: f32,
        attach_h: f32,
        focus_prompt: bool,
        refocus_prompt: bool,
    ) {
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

        if attach_h > 0. {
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
            let menu_anchor = if self.agent.queued.is_empty() { card_rect.top() } else { queue_top };
            let menu_y = (menu_anchor - 6. - menu_h).max(header_bottom + 4.);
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

        let (send, queue, can_send, can_queue) =
            self.chat_footer(ui, panel, footer_rect, enabled, enter, slash_run.is_some());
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
