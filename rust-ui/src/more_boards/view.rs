//! Split master-detail dialog rendering for browsing, filtering and installing added boards.
use super::*;

impl Window {
    pub fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if self.working(ui, app) {
            return true;
        }
        let said = self.feedback.clone();
        self.poll(ui);
        // A job that just ended says so, although it loads the lists again.
        if self.feedback.is_empty() {
            self.feedback = said;
        }
        if let Some(why) = self.blocked.clone() {
            return blocked(ui, app, &why);
        }
        let escape = ui.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(ui.ctx());
        if escape && self.question == Question::None {
            return false;
        } else if escape {
            self.question = Question::None;
        }

        let (header_bar, search, closed, cleared, hide_count, mut reveal) = self.search_header(ui);
        if closed {
            return false;
        }
        let filter_changed = self.subbar(ui);
        if filter_changed || cleared {
            if filter_changed && link(&self.query).is_some() {
                self.query.clear();
            }
            self.search();
            search.request_focus();
            reveal = true;
        }
        if !hide_count {
            let count_text = self.count();
            if !count_text.is_empty() {
                let count_galley = ui.painter().layout_no_wrap(count_text, FontId::monospace(11.), rgb(0x7c7f86));
                let count_right = header_bar.right() - 46.;
                ui.painter().galley(
                    pos2(count_right - count_galley.size().x, header_bar.center().y - count_galley.size().y / 2.),
                    count_galley,
                    rgb(0x7c7f86),
                );
            }
        }

        let height = (ui.ctx().content_rect().height() - 180.).clamp(220., 380.);
        let (_, body) = ui.allocate_space(vec2(WIDTH, height));
        let (left, right) = body.split_left_right_at_x(body.left() + LIST);
        let p = ui.painter();
        p.rect_filled(left, 0., PANEL);
        p.rect_filled(right, 0., rgb(0x17181a));
        p.vline(right.left() + 0.5, body.y_range(), Stroke::new(1_f32, rgb(0x2b2d31)));

        self.list(&mut pane(ui, left, "platforms"), reveal && !ui.is_sizing_pass());
        self.details(&mut pane(ui, right, "platform"));
        self.footer(ui, app)
    }

    /// Search-first top bar: search/URL input, optional `Open link` button, and clear/close ×.
    fn search_header(&mut self, ui: &mut Ui) -> (Rect, Response, bool, bool, bool, bool) {
        let id = ui.make_persistent_id("more-boards-search");
        let typed = link(&self.query);
        let (mut open, mut step) = (false, 0);
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                step = i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
                open = typed.is_some() && i.consume_key(Modifiers::NONE, Key::Enter);
            });
        }

        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, HEADER_HEIGHT), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(bar, CornerRadius { nw: 3, ne: 3, ..Default::default() }, HEADER);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x2e3034)));

        let action_rect = Rect::from_center_size(pos2(bar.right() - 24., bar.center().y), Vec2::splat(24.));
        let has_query = !self.query.is_empty();
        let show_action = has_query || self.question == Question::None;
        let mut closed = false;
        let mut cleared = false;
        if show_action {
            let hint = if has_query { "Clear search" } else { "Close (Esc)" };
            let res = ui
                .interact(action_rect, id.with(if has_query { "clear" } else { "close" }), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(hint);
            res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
            let hot = res.hovered() || res.has_focus();
            if hot {
                p.rect_filled(action_rect, 2., rgb(0x2b2d31));
            }
            text(&p, action_rect.center(), Align2::CENTER_CENTER, "×", 15., if hot { INK } else { ICON });
            if res.clicked() {
                if has_query {
                    self.query.clear();
                    self.feedback.clear();
                    cleared = true;
                } else {
                    closed = true;
                }
            }
        }

        let right_reserve = if typed.is_some() {
            let btn_w = 82.;
            let btn_rect =
                Align2::RIGHT_CENTER.anchor_size(pos2(action_rect.left() - 8., bar.center().y), vec2(btn_w, 25.));
            let idle = self.loading.is_none();
            let mut btn_ui = pane(ui, btn_rect, "open-link-btn");
            open |= quiet_button(&mut btn_ui, "Open link", btn_w, idle, true).clicked();
            btn_w + 18.
        } else {
            p.layout_no_wrap(self.count(), FontId::monospace(11.), rgb(0x7c7f86)).size().x.max(76.) + 20.
        };

        let field_rect = Rect::from_min_max(
            pos2(bar.left() + TEXT_X, bar.top() + 7.),
            pos2((action_rect.left() - right_reserve).max(bar.left() + TEXT_X + 80.), bar.bottom() - 7.),
        );
        let edit = pane(ui, field_rect, "more-boards-input").add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .char_limit(1024)
                .font(FontId::monospace(13.))
                .hint_text(RichText::new("Search boards, or paste a link from their maker…").color(rgb(0x7c7f86)))
                .frame(false)
                .desired_width(field_rect.width())
                .min_size(field_rect.size())
                .vertical_align(Align::Center),
        );
        if self.focus {
            edit.request_focus();
            self.focus = ui.is_sizing_pass();
        }
        let mut reveal = edit.changed();
        if edit.changed() {
            self.feedback.clear();
            self.search();
        }

        let icon_hit = ui
            .interact(
                Rect::from_min_max(bar.min, pos2(bar.left() + TEXT_X, bar.bottom())),
                id.with("icon"),
                Sense::CLICK,
            )
            .on_hover_cursor(CursorIcon::Text);
        if icon_hit.clicked() {
            edit.request_focus();
        }
        paint_search_icon(
            &p,
            pos2(bar.left() + ICON_X, bar.center().y),
            if edit.has_focus() { SIM } else { ICON },
        );

        if step != 0 && !self.found.is_empty() {
            let next = self.row.saturating_add_signed(step).min(self.found.len() - 1);
            if next != self.row {
                self.select(next);
                reveal = true;
            }
        }
        let updated_typed = link(&self.query);
        if open
            && self.loading.is_none()
            && let Some(address) = updated_typed.clone()
        {
            self.filter = Filter::All;
            self.fetch(ui.ctx(), Some(address));
        }
        let hide_count = typed.is_some() || updated_typed.is_some();
        (bar, edit, closed, cleared, hide_count, reveal)
    }

    /// Quiet underline tabs (`All`, `Added`, `Links`) and right-aligned `Update lists` / `Get Arduino’s list`.
    fn subbar(&mut self, ui: &mut Ui) -> bool {
        let old = self.filter;
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, SUBBAR_HEIGHT), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar, 0., PANEL);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x292b2f)));

        let mut x = bar.left() + 16.;
        for (filter, label) in [(Filter::All, "All"), (Filter::Added, "Added"), (Filter::Links, "Links")] {
            let active = self.filter == filter;
            let text_w = p.layout_no_wrap(label.into(), FontId::monospace(11.5), INK).size().x;
            let rect = Rect::from_min_max(pos2(x, bar.top()), pos2(x + text_w, bar.bottom()));
            let hit = rect.expand2(vec2(4., 0.));
            let res = ui
                .interact(hit, ui.id().with(("more-boards-tab", label)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, active, label));
            if res.has_focus() {
                p.rect_stroke(hit.shrink2(vec2(0., 3.)), 2., BUTTON_BORDER, StrokeKind::Inside);
            }
            let color = if active {
                INK
            } else if res.hovered() || res.has_focus() {
                rgb(0xd0d2d6)
            } else {
                DETAIL
            };
            text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, color);
            if active {
                let line =
                    Rect::from_min_max(pos2(rect.left(), bar.bottom() - 2.), pos2(rect.right(), bar.bottom()));
                p.rect_filled(line, 0., SIM);
            }
            if res.clicked() {
                self.filter = filter;
            }
            x += text_w + 16.;
        }

        // With nothing to show on All, the button is in the empty list state.
        if self.lists.arduino.is_some() || !self.found.is_empty() || self.filter != Filter::All {
            let idle = self.loading.is_none();
            let label = match (idle, self.lists.arduino.is_some()) {
                (false, _) => "Updating…",
                (_, true) => "Update lists",
                (_, false) => "Get Arduino’s list",
            };
            let w = (p.layout_no_wrap(label.into(), FontId::monospace(11.), INK).size().x + 28.).ceil();
            let rect = Align2::RIGHT_CENTER.anchor_size(pos2(bar.right() - 10., bar.center().y), vec2(w, 22.));
            let sense = if idle { Sense::click() } else { Sense::hover() };
            let mut res = ui.interact(rect, ui.id().with("more-boards-update"), sense);
            res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, idle, label));
            if idle {
                res = res.on_hover_cursor(CursorIcon::PointingHand);
            }
            let hot = idle && (res.hovered() || res.has_focus());
            if hot {
                p.rect(rect, 2., rgb(0x25272b), Stroke::new(1_f32, BORDER), StrokeKind::Inside);
            }
            let fg = if !idle {
                rgb(0x6c6e74)
            } else if hot {
                INK
            } else {
                DETAIL
            };
            paint_chat_icon(p, pos2(rect.left() + 11., rect.center().y), ChatIcon::Refresh, fg);
            text(p, pos2(rect.left() + 21., rect.center().y), Align2::LEFT_CENTER, label, 11., fg);
            if res.clicked() {
                self.fetch(ui.ctx(), None);
            }
        }
        old != self.filter
    }

    fn list(&mut self, ui: &mut Ui, reveal: bool) {
        if let Some(job) = &self.loading
            && self.found.is_empty()
        {
            Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.spinner();
                    let received = job.received();
                    let text = if received > 0 {
                        format!("Getting the list… {} kB", received / 1000)
                    } else {
                        "Loading…".into()
                    };
                    ui.label(RichText::new(text).size(12.).color(DETAIL));
                });
            });
            return;
        }
        if self.found.is_empty() {
            let unread = link(&self.query).is_some();
            let hint = if unread {
                "Open the link to see its boards."
            } else if self.filter != Filter::All && self.query.trim().is_empty() {
                match self.filter {
                    Filter::Added => "No added board packages yet.",
                    Filter::Links => "No custom board links yet. Paste a maker link above.",
                    Filter::All => unreachable!(),
                }
            } else if self.lists.arduino.is_none() && self.query.trim().is_empty() {
                "Arduino keeps a list of its own boards and those of partners.\n\nMany other makers have a link for \
                 the Arduino IDE on their website. Paste it above."
            } else if self.lists.arduino.is_none() {
                "Nothing found. Arduino’s list may have it."
            } else {
                "Nothing found. The website of the maker may have a link for the Arduino IDE. Paste it above."
            };
            Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(RichText::new(hint).size(12.).color(DETAIL)).wrap());
                if !unread && self.filter == Filter::All && self.lists.arduino.is_none() {
                    ui.add_space(12.);
                    if quiet_button(ui, "Get Arduino’s list", 150., true, true).clicked() {
                        self.fetch(ui.ctx(), None);
                    }
                }
            });
            return;
        }
        let mut clicked = None;
        thin_scroll(ui);
        ScrollArea::vertical().id_salt("rows").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.add_space(4.);
            for (at, &index) in self.found.iter().enumerate() {
                let row = &self.rows[index];
                let response = platform_row(ui, row, at == self.row);
                if reveal && at == self.row {
                    response.scroll_to_me_animation(None, style::ScrollAnimation::none());
                }
                if response.clicked() {
                    clicked = Some(at);
                }
            }
            ui.add_space(4.);
        });
        if let Some(at) = clicked {
            self.feedback.clear();
            self.select(at);
        }
    }

    fn details(&mut self, ui: &mut Ui) {
        let Some(row) = self.selected() else {
            return;
        };
        let mut release = self.release;
        thin_scroll(ui);
        ScrollArea::vertical().id_salt("details").auto_shrink([false, true]).show(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8., 10.);
                if self.question == Question::Trust {
                    let host = Address::parse(&row.source).map(|a| a.host().header()).unwrap_or_default();
                    ui.label(RichText::new("Do you trust this link?").size(13.5).color(Color32::WHITE));
                    ui.add(Label::new(RichText::new(&row.source).size(11.).color(SIM)).wrap().selectable(true));
                    amber_card(
                        ui,
                        "Boards from a link bring their own programs. These run on this computer with all your \
                         rights whenever you build a sketch for such a board or the code helper reads one.",
                    );
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "SiFlux cannot check what they do. Only go on if you trust the people behind \
                                 {host}. SiFlux asks once for each link."
                            ))
                            .size(11.5)
                            .color(MUTED),
                        )
                        .wrap(),
                    );
                    return;
                }

                // Title + status pill + maker.
                let (pill_label, pill_bg, pill_fg) = match (&row.installed, row.old) {
                    (Some(Installed { platform: Some(_), .. }), _) => {
                        ("Added", Color32::from_rgba_unmultiplied(0x52, 0xdc, 0x99, 31), GREEN)
                    }
                    (Some(_), _) => {
                        ("Needs attention", Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 28), AMBER)
                    }
                    (None, true) => ("Old", Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 24), AMBER),
                    (None, false) => ("Available", rgb(0x23252a), DETAIL),
                };
                platform_heading(ui, &row.name, pill_label, pill_bg, pill_fg);
                ui.add_space(-6.);
                ui.add(Label::new(RichText::new(format!("by {}", row.maker)).size(11.5).color(DETAIL)).wrap());

                if self.question == Question::Remove {
                    amber_card(
                        ui,
                        "This removes the boards with their compilers. Your projects stay, and you can add the \
                         boards again.",
                    );
                    return;
                }
                if row.installed.as_ref().is_some_and(|installed| installed.platform.is_none()) {
                    amber_card(
                        ui,
                        "These files are damaged or from another version of SiFlux. Remove them, then add them again.",
                    );
                    return;
                }
                if row.offer.is_none() && row.installed.is_none() {
                    ui.add(Label::new(RichText::new(&row.source).size(11.).color(DETAIL)).wrap());
                    amber_card(ui, "SiFlux cannot read its copy of this list. Update the lists, or forget the link.");
                    return;
                }
                let Some(offer) = row.offer() else {
                    if let Some(version) = row.version() {
                        ui.label(RichText::new(format!("Version {version}")).size(11.5).color(DETAIL));
                    }
                    boards_card(
                        ui,
                        row.installed.iter().filter_map(|i| i.platform).flat_map(|p| p.boards()).map(|b| b.name),
                    );
                    return;
                };

                // Metadata card: Version first so Downloads/Status, warnings and boards reflect changes immediately.
                let mut size_error = None;
                Frame::NONE
                    .fill(PAPER)
                    .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
                    .corner_radius(3)
                    .inner_margin(Margin::symmetric(11, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 8.;

                        ui.spacing_mut().interact_size.y = 25.;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Version").size(11.).color(rgb(0x7c7f86)));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let combo_w = ui.available_width().min(196.);
                                ui.allocate_ui_with_layout(
                                    vec2(combo_w, 25.),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        let list = ComboBox::from_id_salt("version")
                                            .width(combo_w)
                                            .height(300.)
                                            .truncate()
                                            .selected_text(
                                                RichText::new(&offer.releases[release].version).size(11.5).color(INK),
                                            );
                                        drop_down(ui, list, |ui| {
                                            for (at, one) in offer.releases.iter().enumerate() {
                                                let installed = row.version() == Some(&one.version);
                                                let label = if installed {
                                                    format!("{} · installed", one.version)
                                                } else {
                                                    one.version.clone()
                                                };
                                                if option_row(ui, at == release, &label).clicked() {
                                                    release = at;
                                                }
                                            }
                                        });
                                    },
                                );
                            });
                        });

                        let chosen = &offer.releases[release];
                        let download_text = if row.version() != Some(&chosen.version) {
                            let choice = Choice {
                                source: row.source.clone(),
                                list: row.offer.as_ref().map(|(list, _)| list.clone()).unwrap_or_default(),
                                offer: offer.clone(),
                                release,
                            };
                            match choice.size(self.lists.arduino.as_deref()) {
                                Ok((..1_000_000, true)) => Some("less than 1 MB".into()),
                                Ok((bytes, true)) => Some(size(bytes)),
                                Ok((bytes, false)) => Some(format!("at least {}", size(bytes))),
                                Err(e) => {
                                    size_error = Some(e.to_string());
                                    None
                                }
                            }
                        } else {
                            None
                        };

                        ui.spacing_mut().interact_size.y = 18.;
                        if let Some(dl) = &download_text {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Downloads").size(11.).color(rgb(0x7c7f86)));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(dl).size(11.5).color(rgb(0xcfd1d5)));
                                });
                            });
                        } else if let Some(installed_ver) = row.version() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Status").size(11.).color(rgb(0x7c7f86)));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!("Version {installed_ver} installed"))
                                            .size(11.5)
                                            .color(rgb(0xcfd1d5)),
                                    );
                                });
                            });
                        }

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Source").size(11.).color(rgb(0x7c7f86)));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (label, url) = if row.source == SIGNED {
                                    ("Arduino’s signed list", ARDUINO_SITE)
                                } else {
                                    (row.source.as_str(), row.source.as_str())
                                };
                                let max_w = ui.available_width().max(60.);
                                if source_link(ui, label, max_w).on_hover_text(url).clicked() {
                                    ui.ctx().open_url(OpenUrl::new_tab(url));
                                }
                            });
                        });
                    });

                let chosen = &offer.releases[release];

                if let Some(err) = size_error {
                    amber_card(ui, &err);
                }
                if let Some(rival) = self.rival() {
                    let from = if rival.source == SIGNED { "Arduino’s list" } else { &rival.source };
                    amber_card(ui, &format!("This replaces version {} of the same boards from {from}.", rival.version));
                }
                if chosen.old {
                    amber_card(ui, "Its makers no longer look after this.");
                }
                if let Some(family) = built_in(offer) {
                    let sim = if family == Family::Esp8266 { "" } else { " and simulates" };
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "SiFlux already builds{sim} common {} boards without this.",
                                family.name()
                            ))
                            .size(11.5)
                            .color(DETAIL),
                        )
                        .wrap(),
                    );
                }
                boards_card(ui, chosen.boards.iter().map(String::as_str));
            });
        });
        self.release = release;
    }

    /// What can be done with the choice, and what happened.
    fn footer(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let mut keep = true;
        let question = self.question;
        let idle = self.loading.is_none();
        let row = self.selected();
        let installed = row.and_then(|row| row.installed.clone());
        let release = row.and_then(Row::offer).and_then(|offer| offer.releases.get(self.release));
        let differs = release.is_some_and(|release| row.and_then(Row::version) != Some(&release.version));
        let offered = release.is_some();
        let works = differs && self.choice().is_some_and(|c| c.size(self.lists.arduino.as_deref()).is_ok());
        let source = row.map(|row| row.source.clone()).unwrap_or_default();
        let is_link = self.lists.links.iter().any(|link| link.url == source);
        let replaces = self.rival().is_some();

        let top = ui.cursor().top();
        let frame = Frame::NONE
            .fill(FIELD)
            .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
            .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.set_width(WIDTH - 28.);
                if !self.feedback.is_empty() {
                    ui.add(Label::new(RichText::new(&self.feedback).size(11.5).color(INK)).wrap());
                    ui.add_space(7.);
                }
                ui.allocate_ui_with_layout(vec2(WIDTH - 28., 25.), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    match question {
                        Question::Trust => {
                            if quiet_button(ui, "Trust and add", 122., true, true).clicked() {
                                self.allow();
                            } else if quiet_button(ui, "Back", 62., true, false).clicked() {
                                self.question = Question::None;
                            }
                        }
                        Question::Remove => {
                            if danger_confirm_button(ui, "Remove", 74.).clicked() {
                                if let Some(installed) = &installed {
                                    self.feedback.clear();
                                    self.start(install::remove(&installed.folder));
                                }
                            } else if quiet_button(ui, "Keep", 62., true, false).clicked() {
                                self.question = Question::None;
                            }
                        }
                        Question::None => {
                            if let Some(platform) =
                                installed.as_ref().and_then(|i| i.platform).filter(|_| !differs)
                            {
                                if quiet_button(ui, "Choose a board…", 132., true, true).clicked() {
                                    app.dialog = Some(Dialog::Board(Picker::of(app, platform)));
                                    keep = false;
                                }
                            } else if offered {
                                let label = match (installed.is_some(), replaces) {
                                    (true, _) => "Change version",
                                    (_, true) => "Replace boards",
                                    _ => "Add boards",
                                };
                                let w = (ui
                                    .painter()
                                    .layout_no_wrap(label.into(), FontId::monospace(11.5), INK)
                                    .size()
                                    .x
                                    + 24.)
                                    .ceil()
                                    .max(108.);
                                if quiet_button(ui, label, w, works && idle, true).clicked() {
                                    self.add();
                                }
                            }
                            if quiet_button(ui, "Close", 62., true, false).clicked() {
                                keep = false;
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                if installed.is_some() {
                                    if danger_ghost_button(ui, "Remove…", true).clicked() {
                                        self.question = Question::Remove;
                                        self.feedback.clear();
                                    }
                                } else if is_link && danger_ghost_button(ui, "Forget link", idle).clicked() {
                                    match Store::new(&self.root).forget(&source) {
                                        Ok(()) => {
                                            self.lists.links.retain(|link| link.url != source);
                                            self.query.clear();
                                            self.collect();
                                        }
                                        Err(e) => self.feedback = format!("Cannot forget this link. {e}"),
                                    }
                                }
                            });
                        }
                    }
                });
            });
        ui.painter().hline(frame.response.rect.x_range(), top + 0.5, Stroke::new(1_f32, rgb(0x2b2d31)));
        keep
    }
}
