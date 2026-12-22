//! Assistant sidebar: conversation, composer and provider menus.
use super::*;
use crate::project::{Edit, store::chats::Build};

pub(super) fn agent_icon(p: &Painter, center: Pos2) {
    let mint = rgb(0x83dfc4);
    let stroke = Stroke::new(1.3_f32, mint);
    p.line_segment([center - vec2(0., 7.), center - vec2(0., 4.)], stroke);
    p.circle_filled(center - vec2(0., 7.), 1.4, mint);
    let face = Rect::from_center_size(center + vec2(0., 1.), vec2(13., 10.));
    p.rect_stroke(face, 3., stroke, StrokeKind::Inside);
    for side in [-1., 1.] {
        p.circle_filled(face.center() + vec2(side * 2.5, 0.), 1.2, mint);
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

/// The changes of one reply: a header that unfolds the diff, and what changed in each file.
/// `actions` adds buttons to the header. Returns whether the header was clicked.
fn changes_box(ui: &mut Ui, edit: Option<&Edit>, open: bool, actions: impl FnOnce(&mut Ui)) -> bool {
    let mut toggled = false;
    ui.add_space(8.);
    Frame::new().inner_margin(Margin::ZERO).corner_radius(3).fill(PANEL).stroke(SEP).show(ui, |ui| {
        ui.set_width(ui.available_width());
        Frame::new().inner_margin(Margin::symmetric(8, 6)).fill(rgb(0x202124)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if edit.is_some() {
                    for label in [if open { "▾" } else { "▸" }, "Changes"] {
                        toggled |=
                            chat_button(ui, label, ChatBtnStyle::Quiet, true, 26., None, false, None).clicked();
                    }
                } else {
                    ui.strong("Applied changes");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), actions);
            });
            ui.spacing_mut().interact_size.y = 16.;
            for (name, added, removed) in edit.iter().flat_map(|edit| &edit.files) {
                ui.horizontal(|ui| {
                    ui.add_space(9.);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (sign, count, color) in [("−", removed, rgb(0xf0b4b6)), ("+", added, rgb(0xb1e5c2))]
                        {
                            if *count > 0 {
                                ui.label(RichText::new(format!("{sign}{count}")).size(12.).color(color));
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(Label::new(RichText::new(name).size(12.).color(INK)).truncate());
                        });
                    });
                });
            }
        });
        if let Some(edit) = edit.filter(|_| open) {
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), SEP);
            Frame::new().inner_margin(Margin::symmetric(4, 4)).fill(FIELD).show(ui, |ui| {
                ui.set_width(ui.available_width());
                show_diff(ui, &edit.diff);
            });
        }
    });
    toggled
}

impl App {
    pub(super) fn open_api_key_dialog(&mut self, provider: crate::assistant::provider::Provider) {
        self.dialog = Some(Dialog::ApiKey {
            provider,
            key: Default::default(),
            remember: self.agent.keys.remembered(provider),
            error: String::new(),
        });
    }
    pub(super) fn provider_meta(&self, provider: crate::assistant::provider::Provider) -> (&'static str, Color32) {
        if provider.client().is_some() {
            if self.agent.missing.contains(&provider) {
                ("Not installed", rgb(0x6c6e74))
            } else {
                ("Installed", MUTED)
            }
        } else if provider.needs_key() {
            if self.agent.keys.get(provider).is_some() {
                if self.agent.keys.remembered(provider) { ("Key saved", GREEN) } else { ("Session key", GREEN) }
            } else {
                ("Needs key", AMBER)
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
    pub(super) fn conversation(&mut self, ui: &mut Ui) {
        ui.set_width(ui.available_width());
        if self.agent.messages.is_empty() && self.agent.status.is_empty() {
            ui.add_space(14.);
            ui.strong(if self.agent.chat_only { "Ask about Arduino" } else { "What should we change?" });
            ui.add_space(4.);
            let hint = if self.agent.chat_only {
                "Ask a question without sharing project files."
            } else {
                "Describe a task. Edits apply to the sketch in place with one-click Undo."
            };
            ui.add(Label::new(RichText::new(hint).size(12.).color(MUTED)).wrap());
            if let Some(setup) = self.agent.setup_hint() {
                ui.add_space(10.);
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
                                    self.open_api_key_dialog(provider);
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
                for (label, prompt) in CORE_STARTERS.iter().copied().chain(std::iter::once(fun)) {
                    let width = ui.available_width();
                    let (rect, res) = ui.allocate_exact_size(vec2(width, 32.), Sense::click());
                    let res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(prompt);
                    let hovered = res.hovered() || res.has_focus();
                    let stroke = if hovered { Stroke::new(1_f32, TEAL) } else { SEP };
                    let fill = if hovered { rgb(0x222428) } else { PANEL };
                    let fg = if hovered { Color32::WHITE } else { INK };
                    let p = ui.painter();
                    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
                    let arrow_fg = if hovered { TEAL } else { rgb(0x6c6e74) };
                    text(p, pos2(rect.right() - 9., rect.center().y), Align2::RIGHT_CENTER, "↵", 13., arrow_fg);
                    let text_rect = Rect::from_min_max(
                        pos2(rect.left() + 9., rect.top()),
                        pos2(rect.right() - 26., rect.bottom()),
                    );
                    let font = FontId::monospace(13.);
                    let shown = fit_label(p, label, &font, text_rect.width().max(12.));
                    let galley = p.layout_no_wrap(shown, font, fg);
                    p.with_clip_rect(text_rect.intersect(ui.clip_rect())).galley(
                        pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5),
                        galley,
                        fg,
                    );
                    if res.clicked() {
                        self.panes.draft = prompt.into();
                    }
                    ui.add_space(4.);
                }
            }
        }
        let last = self.agent.messages.len().saturating_sub(1);
        let mut toggled = None;
        let mut mode = None;
        for (index, (role, body)) in self.agent.messages.iter().enumerate() {
            if role == "You" {
                let chat_only = self.agent.chat_questions.contains(&index);
                if mode.replace(chat_only).is_some_and(|before| before != chat_only) {
                    mode_line(ui, chat_only);
                }
            }
            chat_message(ui, role, body);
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
            ui.add_space(10.);
            let frame = Frame::new()
                .inner_margin(Margin { left: 10, right: 8, top: 7, bottom: 7 })
                .corner_radius(3)
                .fill(rgb(0x181a1d))
                .stroke(SEP)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(activity.scope).size(11.5).color(MUTED)).wrap());
                    for update in activity.updates {
                        ui.add_space(3.);
                        crate::markdown::show(ui, &update, 12.);
                    }
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Spinner::new().size(13.).color(TEAL));
                        ui.colored_label(TEAL, activity.stage);
                        ui.colored_label(MUTED, format!("· {}s", activity.started.elapsed().as_secs()));
                    });
                });
            let bar = Rect::from_min_max(
                frame.response.rect.min,
                pos2(frame.response.rect.left() + 2., frame.response.rect.bottom()),
            );
            ui.painter().rect_filled(bar, 1., TEAL);
        }
        if !self.agent.status.is_empty() {
            ui.add_space(8.);
            let status = self.agent.status.as_str();
            let quiet = matches!(status, "Undone" | "Stopped" | "waiting" | "No reply was saved")
                || status.starts_with("Started with")
                || status.starts_with("Applied")
                || status.starts_with("Review");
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
                    if self.agent.pending.is_none()
                        && !self.agent.busy()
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
        let can_circuit_diff = self.agent.pending.is_none() && self.last_wiring.is_some() && !self.agent.busy();
        let can_undo = self.agent.pending.is_none()
            && !self.agent.busy()
            && self.undo_review.as_ref().is_some_and(|(_, after)| after == &self.project);
        if edit.is_some() || can_circuit_diff || can_undo {
            let (mut undo, mut circuit) = (false, false);
            let idle = !self.monitor.busy();
            let button =
                |ui: &mut Ui, label| chat_button(ui, label, ChatBtnStyle::Default, idle, 26., None, false, None);
            let open = self.panes.changes_open == Some(last);
            if changes_box(ui, edit, open, |ui| {
                undo = can_undo && button(ui, "Undo changes").clicked();
                circuit = can_circuit_diff
                    && button(ui, "Circuit diff").on_hover_text("View the last applied wiring changes").clicked();
            }) {
                toggled = Some(last);
            }
            if undo && let Some((old, _)) = self.undo_review.take() {
                let result = self.install(old);
                self.report(result);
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
        let mut trust_action: Option<bool> = None;
        if self.agent.pending.is_none()
            && let Some((base, board, simulate)) = &self.agent.build
        {
            if *base != self.project || *board != self.board {
                self.agent.build = None;
                self.agent.status = "Snapshot changed. Build request expired.".into();
            } else {
                let label = if *simulate { "Trust & simulate" } else { "Trust & build" };
                let title = format!("{} · {}", base.name, self.board_name());
                let turbo = self.agent.turbo;
                let monitor_busy = self.monitor.busy();
                ui.add_space(8.);
                Frame::new()
                    .inner_margin(Margin::ZERO)
                    .corner_radius(3)
                    .fill(PANEL)
                    .stroke(Stroke::new(1_f32, rgb(0x46577d)))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        Frame::new().inner_margin(Margin::symmetric(8, 6)).fill(rgb(0x1d212b)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.colored_label(SIM, RichText::new(title).strong());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new("No sandbox").size(11.).color(MUTED));
                                });
                            });
                        });
                        Frame::new().inner_margin(Margin::symmetric(8, 7)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                Label::new(
                                    RichText::new("Review all files. Only run trusted code and tools.")
                                        .size(12.)
                                        .color(MUTED),
                                )
                                .wrap(),
                            );
                            if turbo {
                                ui.add_space(3.);
                                ui.add(
                                    Label::new(
                                        RichText::new(
                                            "Turbo sends the project and first compiler error location for one repair if compilation fails.",
                                        )
                                        .size(11.5)
                                        .color(AMBER),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.add_space(4.);
                            ui.collapsing("Snapshot", |ui| {
                                for (name, source) in base.firmware() {
                                    ui.colored_label(TEAL, name);
                                    ui.add(Label::new(RichText::new(source).monospace()).wrap());
                                }
                                if *simulate && let Some(graph) = &base.graph {
                                    ui.add(Label::new(format!("{graph:#}")).wrap());
                                }
                            });
                            ui.add_space(6.);
                            ui.horizontal(|ui| {
                                if chat_button(ui, label, ChatBtnStyle::Primary, !monitor_busy, 28., None, false, None)
                                    .clicked()
                                {
                                    trust_action = Some(true);
                                }
                                if chat_button(ui, "Skip", ChatBtnStyle::Quiet, true, 28., None, false, None).clicked() {
                                    trust_action = Some(false);
                                }
                            });
                        });
                    });
            }
        }
        match trust_action {
            Some(true) => {
                if let Err(e) = self.trust_agent_build(ui.ctx().clone()) {
                    self.agent.status = e.to_string();
                }
            }
            Some(false) => self.agent.build = None,
            None => {}
        }
        if mode.is_some_and(|before| before != self.agent.chat_only) {
            mode_line(ui, self.agent.chat_only);
        }
        ui.add_space(8.);
    }
    pub(super) fn chat(&mut self, ui: &mut Ui) {
        let panel = ui.max_rect();
        ui.set_min_size(panel.size());
        self.agent.ensure_models(ui.ctx());

        // Top header bar (single crisp 44px workbench rail matching app scale)
        let header_rect = Rect::from_min_size(panel.min, vec2(panel.width(), 44.));
        ui.painter().rect_filled(header_rect, 0., PANEL);
        ui.painter().hline(panel.x_range(), header_rect.bottom(), SEP);
        let mut header = pane(ui, header_rect.shrink2(vec2(10., 7.)), "chat-header");
        let mut refreshed = false;
        // Codex usage bars need the room of the longer label.
        let narrow = panel.width() < if self.agent.provider.has_limits() { 390. } else { 310. };
        header.horizontal_centered(|ui| {
            let mut provider = self.agent.provider;
            let title = format!("{}▾", provider.label());
            let button = chat_button(
                ui,
                &title,
                ChatBtnStyle::Default,
                self.agent.ready(),
                28.,
                Some(ChatIcon::Provider(provider)),
                false,
                None,
            )
            .on_hover_text("Choose assistant backend");
            if button.clicked() {
                self.agent.detect_clients();
            }
            Popup::menu(&button).width(284.).show(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                use crate::assistant::provider::{Provider, ProviderGroup};
                let offered =
                    |group: ProviderGroup| Provider::ALL.iter().filter(move |p| p.group() == group && p.offered());
                let groups = ProviderGroup::ALL.iter().filter(|&&group| offered(group).next().is_some());
                for (g_idx, &group) in groups.enumerate() {
                    if g_idx > 0 {
                        ui.add_space(4.);
                        ui.separator();
                    }
                    ui.label(RichText::new(group.label()).size(12.).color(MUTED));
                    for &choice in offered(group) {
                        let found = !self.agent.missing.contains(&choice);
                        let (meta, meta_color) = self.provider_meta(choice);
                        let selected = provider == choice;
                        let mut res = chat_menu_row(
                            ui,
                            choice.label(),
                            Some((meta, meta_color)),
                            Some(choice),
                            selected,
                            found,
                            false,
                        );
                        res = match choice.client() {
                            Some(path) if !found => res.on_disabled_hover_text(format!("Not installed at {path}")),
                            Some(path) => res.on_hover_text(format!("Installed at {path}")),
                            None => res,
                        };
                        if res.clicked() {
                            provider = choice;
                        }
                    }
                }
            });
            if provider != self.agent.provider {
                self.agent.select(provider);
                self.panes.reset_draft();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if narrow { "+" } else { "+ New" };
                if chat_button(
                    ui,
                    label,
                    ChatBtnStyle::Default,
                    self.agent.pending.is_none(),
                    28.,
                    None,
                    false,
                    None,
                )
                .on_hover_text("New chat")
                .clicked()
                {
                    self.agent.reset();
                    self.panes.reset_draft();
                }
                self.chat_history(ui);
                if self.agent.provider.has_limits() {
                    refreshed = self.agent.limits.show(ui);
                }
                let provider = self.agent.provider;
                if provider.needs_key() {
                    let (label, hint, style) = match (self.agent.key(), self.agent.keys.remembered(provider)) {
                        (None, _) => ("API key", "Add an API key", ChatBtnStyle::Amber),
                        (Some(_), true) => (
                            "Key ✔",
                            "Key saved on this computer. Click to change or remove.",
                            ChatBtnStyle::Default,
                        ),
                        (Some(_), false) => (
                            "Key ✔",
                            "Key kept for this session. Click to change or remove.",
                            ChatBtnStyle::Default,
                        ),
                    };
                    if chat_button(ui, label, style, self.agent.ready(), 28., None, false, None)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        self.open_api_key_dialog(provider);
                    }
                }
            });
        });

        // Unified docked composer at the bottom (native 13pt / 28px controls, zero clipping)
        let composer_height = (panel.height() - 150.).clamp(150., 172.);
        let composer_rect = Rect::from_min_max(panel.left_bottom() - vec2(0., composer_height), panel.max);
        ui.painter().rect_filled(composer_rect, 0., PANEL);
        ui.painter().hline(panel.x_range(), composer_rect.top(), SEP);

        // Conversation stream occupies the recessed PAPER region between header and composer
        let stream_rect = Rect::from_min_max(
            pos2(panel.left(), header_rect.bottom() + 1.),
            pos2(panel.right(), composer_rect.top()),
        );
        ui.painter().rect_filled(stream_rect, 0., PAPER);
        let mut history = pane(ui, stream_rect.shrink2(vec2(10., 2.)), "conversation");
        if self.panes.changes_open.is_some_and(|index| !self.agent.edits.contains_key(&index)) {
            self.panes.close_changes();
        }
        ScrollArea::vertical()
            .stick_to_bottom(self.panes.changes_open.is_none())
            .auto_shrink([false, false])
            .show(&mut history, |ui| {
                self.conversation(ui);
            });

        // Composer inner layout: [top strip: Agent|Chat left, Turbo + AGENTS.md right] [input box + controls]
        let inner = composer_rect.shrink2(vec2(10., 8.));
        let strip_rect = Rect::from_min_size(inner.min, vec2(inner.width(), 30.));
        let mut strip = pane(ui, strip_rect, "chat-settings");
        strip.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            let enabled = self.agent.ready();
            let mut chat = self.agent.chat_only;
            let scope_tip = (!chat).then(|| {
                let names =
                    self.project.listed_files().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
                format!(
                    "Sent to {}\nIncludes unsaved files and chat history. Check for sensitive data before sending.\n{names}",
                    self.agent.provider.destination()
                )
            });
            Frame::new().inner_margin(Margin::same(1)).corner_radius(2).fill(FIELD).stroke(SEP).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 1.;
                for (text_label, is_chat) in [("Agent", false), ("Chat", true)] {
                    let active = chat == is_chat;
                    let w = (ui
                        .painter()
                        .layout_no_wrap(text_label.to_owned(), FontId::monospace(13.), INK)
                        .size()
                        .x
                        + 14.)
                        .ceil();
                    let (rect, mut res) = ui.allocate_exact_size(
                        vec2(w, 24.),
                        if enabled { Sense::click() } else { Sense::hover() },
                    );
                    if enabled {
                        res = res.on_hover_cursor(CursorIcon::PointingHand);
                    }
                    if !is_chat
                        && let Some(tip) = &scope_tip
                    {
                        res = res.on_hover_text(tip);
                    } else if is_chat {
                        res = res.on_hover_text("Chat only without sharing project files. The conversation stays.");
                    }
                    let hovered = enabled && (res.hovered() || res.has_focus());
                    let fill = if active {
                        rgb(0x2f3137)
                    } else if hovered {
                        rgb(0x232529)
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
                        ui.painter().rect_filled(rect, 1., fill);
                    }
                    text(ui.painter(), rect.center(), Align2::CENTER_CENTER, text_label, 13., fg);
                    if res.clicked() {
                        chat = is_chat;
                    }
                }
            });
            self.agent.set_chat_only(chat);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                if !chat {
                    if panel.width() >= 290.
                        && self.project.files.contains_key("AGENTS.md")
                        && chat_button(ui, "AGENTS.md", ChatBtnStyle::Default, enabled, 28., None, false, None)
                            .on_hover_text("Open project instructions")
                            .clicked()
                    {
                        self.active = "AGENTS.md".into();
                        self.wiring = false;
                        self.panes.section = 2;
                    }
                    let hint = "Auto-apply wiring and repair failed approved builds. Devices stay off.";
                    let (turbo_label, turbo_style) = if self.agent.turbo {
                        ("Turbo ON", ChatBtnStyle::Amber)
                    } else {
                        ("Turbo", ChatBtnStyle::Default)
                    };
                    if chat_button(
                        ui,
                        turbo_label,
                        turbo_style,
                        enabled,
                        28.,
                        Some(ChatIcon::Turbo),
                        false,
                        None,
                    )
                    .on_hover_text(hint)
                    .clicked()
                    {
                        self.agent.turbo = !self.agent.turbo;
                    }
                }
            });
        });

        // Recessed prompt input box + bottom control bar inside one framed unit
        let box_rect = Rect::from_min_max(pos2(inner.left(), strip_rect.bottom() + 6.), inner.max);
        let input_rect = Rect::from_min_max(box_rect.min + vec2(8., 6.), box_rect.max - vec2(8., 38.));
        let mut input = pane(ui, input_rect, "draft");
        let id = input.id().with("prompt");
        let focused = input.memory(|m| m.has_focus(id));
        let box_stroke = if focused { Stroke::new(1_f32, TEAL) } else { BUTTON_BORDER };
        ui.painter().rect(box_rect, 2., FIELD, box_stroke, StrokeKind::Inside);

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
        ScrollArea::vertical().show(&mut input, |ui| {
            ui.add(
                TextEdit::multiline(&mut self.panes.draft)
                    .id(id)
                    .hint_text(format!("Ask {}…", self.agent.provider.label()))
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            );
        });
        if refreshed {
            input.memory_mut(|m| m.request_focus(id));
        }

        let mut controls = pane(
            ui,
            Rect::from_min_max(box_rect.left_bottom() + vec2(6., -35.), box_rect.max - vec2(6., 4.)),
            "chat-controls",
        );
        let busy = self.agent.busy() || self.agent.verifying;
        let can_send = self.agent.ready() && !self.panes.draft.trim().is_empty();
        let mut send = enter;
        controls.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            let efforts = self.agent.provider.efforts();
            let models = self.agent.choices();
            // The menu keeps its layout for models without levels; those offer the default only.
            let has_effort = efforts.len() > 1;
            let current_effort_raw = efforts.get(self.agent.effort).copied().unwrap_or("Default");
            let current_effort_disp = crate::assistant::provider::Provider::display_effort(current_effort_raw);
            let font13 = FontId::monospace(13.);
            let send_text = if busy { "Stop" } else { "Send" };
            let send_w =
                (ui.painter().layout_no_wrap(send_text.to_owned(), font13.clone(), INK).size().x + 36.).ceil();
            let model_max_w = (ui.available_width() - send_w - 8.).max(80.);

            if models.is_empty() {
                let note = if self.agent.catalog.loading() {
                    "Detecting…"
                } else if self.agent.provider.needs_key() && self.agent.key().is_none() {
                    "Add API key"
                } else {
                    "No models"
                };
                let retry = note == "No models" && self.agent.ready();
                if chat_button(ui, note, ChatBtnStyle::Default, retry, 28., None, false, Some(model_max_w))
                    .on_hover_text("Check for models again")
                    .clicked()
                {
                    self.agent.refresh_models(ui.ctx());
                }
            } else {
                let current = models.get(self.agent.model);
                let current_raw = current.map_or("", |m| m.id.as_str());
                let current_display = current.map(|m| m.display()).unwrap_or_default();
                let btn_label = if has_effort && self.agent.effort > 0 {
                    format!("{current_display} · {current_effort_disp}")
                } else {
                    current_display.clone()
                };
                let mut tip = if has_effort {
                    format!("Model: {current_display} ({current_raw})\nThinking Level: {current_effort_disp}")
                } else if current_display == current_raw {
                    current_raw.to_owned()
                } else {
                    format!("{current_display} ({current_raw})")
                };
                if let Some(error) = &self.agent.catalog.error {
                    tip += &format!("\nShowing the built-in list. {error}");
                }
                let model_btn = chat_button(
                    ui,
                    &btn_label,
                    ChatBtnStyle::Default,
                    self.agent.ready(),
                    28.,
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
                let popup_w = if has_effort { 436. } else { 286. };
                let left_w = if has_effort { 246. } else { 270. };
                let right_w = 166.;
                let show_search = models.len() > 4 || self.agent.provider.builtin().is_empty();
                Popup::from_toggle_button_response(&model_btn)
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
                        let list_h = (matched_count as f32 * 30.).clamp(30., 260.);
                        let search_h = if show_search { 37. } else { 0. };
                        let right_h = if has_effort { 36. + efforts.len() as f32 * 30. } else { 0. };
                        let col_h = (search_h + list_h).max(right_h);

                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            // Left column: searchable model list filling its full slot.
                            ui.allocate_ui_with_layout(vec2(left_w, col_h), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(left_w);
                                ui.spacing_mut().item_spacing.y = 3.;
                                if show_search {
                                    let search_id = ui.id().with("model-filter");
                                    let (srect, _) = ui.allocate_exact_size(vec2(left_w, 30.), Sense::hover());
                                    let focused = ui.memory(|m| m.has_focus(search_id));
                                    paint_search_icon(
                                        ui.painter(),
                                        pos2(srect.left() + 10., srect.center().y),
                                        if focused { TEAL } else { MUTED },
                                    );
                                    let field_rect = Rect::from_min_max(
                                        pos2(srect.left() + 24., srect.top() + 3.),
                                        pos2(srect.right() - 4., srect.bottom() - 4.),
                                    );
                                    let resp = pane(ui, field_rect, "model-search-pane").add(
                                        TextEdit::singleline(&mut self.panes.model_search)
                                            .id(search_id)
                                            .hint_text(RichText::new("Search models…").color(MUTED))
                                            .frame(false)
                                            .desired_width(field_rect.width()),
                                    );
                                    if model_btn.clicked() {
                                        resp.request_focus();
                                    }
                                    let line_color = if focused { SIM } else { BORDER };
                                    ui.painter().hline(
                                        srect.x_range(),
                                        srect.bottom() - 1.,
                                        Stroke::new(if focused { 1.5_f32 } else { 1_f32 }, line_color),
                                    );
                                    ui.add_space(4.);
                                }
                                let mut any = false;
                                let avail_list_h = (col_h - search_h).max(list_h);
                                let mut draw_list = |ui: &mut Ui| {
                                    ui.set_width(left_w);
                                    ui.spacing_mut().item_spacing.y = 2.;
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
                                            if !has_effort {
                                                Popup::close_id(ui.ctx(), pop_id);
                                            }
                                        }
                                    }
                                    if !any {
                                        ui.label(RichText::new("No matching models").size(12.).color(MUTED));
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

                            // Right column: Thinking Level (when supported by this provider)
                            if has_effort {
                                let sep_x = ui.cursor().left() + 1.;
                                let top = ui.cursor().top();
                                ui.painter().vline(sep_x, top..=(top + col_h), SEP);
                                ui.add_space(4.);
                                ui.allocate_ui_with_layout(
                                    vec2(right_w, col_h),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(right_w);
                                        ui.spacing_mut().item_spacing.y = 2.;
                                        let (hrect, _) =
                                            ui.allocate_exact_size(vec2(right_w, 30.), Sense::hover());
                                        text(
                                            ui.painter(),
                                            pos2(hrect.left() + 6., hrect.center().y),
                                            Align2::LEFT_CENTER,
                                            "Thinking Level",
                                            12.,
                                            MUTED,
                                        );
                                        ui.painter().hline(hrect.x_range(), hrect.bottom() - 1., SEP);
                                        ui.add_space(4.);
                                        for (idx, &effort) in efforts.iter().enumerate() {
                                            if !models.get(self.agent.model).is_none_or(|m| m.accepts(effort)) {
                                                continue;
                                            }
                                            let selected = self.agent.effort == idx;
                                            let label =
                                                crate::assistant::provider::Provider::display_effort(effort);
                                            if chat_menu_row(ui, label, None, None, selected, true, true).clicked()
                                            {
                                                self.agent.effort = idx;
                                            }
                                        }
                                    },
                                );
                            }
                        });
                    });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    if chat_button(ui, "Stop", ChatBtnStyle::Danger, true, 28., Some(ChatIcon::Stop), false, None)
                        .clicked()
                    {
                        if self.agent.verifying {
                            self.cancel_run();
                        } else {
                            self.agent.cancel();
                        }
                    }
                } else {
                    let style = if can_send { ChatBtnStyle::Primary } else { ChatBtnStyle::Default };
                    send |= chat_button(ui, "Send", style, can_send, 28., Some(ChatIcon::Send), false, None)
                        .on_hover_text("Enter sends · Shift+Enter adds a line")
                        .clicked();
                }
            });
        });
        if send && can_send {
            let text = std::mem::take(&mut self.panes.draft);
            if let Err(e) = self.send_agent(&text, ui.ctx().clone()) {
                self.panes.draft = text;
                self.agent.status = e.to_string();
            }
        }
    }
}
