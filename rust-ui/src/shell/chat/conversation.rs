//! Conversation message stream, slash commands, build cards and upload cards.
use super::*;

impl App {
    pub(super) fn execute_slash_command(&mut self, raw: &str, ctx: &Context) -> bool {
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
}
