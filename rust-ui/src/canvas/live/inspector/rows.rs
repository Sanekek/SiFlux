//! Signal row, expandable detail drawer and extra-control row rendering for the pin inspector.
use super::*;

impl Canvas {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_signal_row(
        &mut self,
        ui: &mut Ui,
        i: usize,
        primary_item: Option<usize>,
        sample: Sample,
        contacts: &mut Contacts,
        stale: bool,
        analyzer: &mut Analyzer,
        reveal: bool,
    ) {
        let live = sample.ready;
        let row_pin = self.inspector.rows[i].pin.clone();
        let row_group = self.inspector.rows[i].group;
        let selected = self.inspector.selected == Some(i);

        let target = self.row_target(&self.inspector.rows[i]);
        let pin_short = self.inspector.rows[i].name.clone();
        let analyzer_avail = !stale && analyzer.contains(&pin_short);
        let pin_col_w = if pin_short.starts_with("GPIO") { 48. } else { 32. };

        ui.push_id(&row_pin, |ui| {
            let w = ui.available_width();
            let (_, area) = ui.allocate_space(vec2(w, ROW_H));
            let pointer_busy = ui.ctx().is_using_pointer();
            let row_hovered = ui.rect_contains_pointer(area) && !pointer_busy;

            // Determine right control kind in Live mode.
            let slider_level = if live {
                primary_item.and_then(|idx| {
                    let item = &self.live.items[idx];
                    if matches!(item.channel, Channel::Device(..)) && row_group != INPUT {
                        return None;
                    }
                    item.slider().map(|lvl| (idx, lvl))
                })
            } else {
                None
            };
            let toggle_item = if live && slider_level.is_none() {
                primary_item.filter(|&idx| {
                    let item = &self.live.items[idx];
                    !matches!(item.channel, Channel::Device(..)) && item.adjustable()
                })
            } else {
                None
            };

            let narrow = w < 228.;
            let right_w = if slider_level.is_some() {
                if narrow { 66. } else { 104. }
            } else if let Some(idx) = toggle_item {
                let (lbl, _) = self.live.items[idx].toggle_label(contacts);
                let lw = ui.painter().layout_no_wrap(lbl.to_owned(), FontId::monospace(11.), INK).size().x;
                (lw + 14.).clamp(48., 96.)
            } else if live && row_group == ADC {
                if narrow { 58. } else { 72. }
            } else {
                0.
            };

            // Determine row active styling before painting background.
            let (is_active_input, is_active_output) = if live {
                if let Some(idx) = toggle_item {
                    (self.live.items[idx].input_active(contacts), false)
                } else if row_group == OUTPUT {
                    let (_, _, active) = self.inspector.rows[i].output_state(
                        sample,
                        contacts,
                        primary_item.map(|idx| &self.live.items[idx]),
                    );
                    (false, active)
                } else {
                    (false, false)
                }
            } else {
                (false, false)
            };

            // Split area into clickable body on left and optional interactive control on right.
            let min_left = area.left() + 7. + pin_col_w + 6.;
            let (body_area, ctrl_area) = if right_w > 0. && (slider_level.is_some() || toggle_item.is_some()) {
                let (left, right) = area.split_left_right_at_x((area.right() - right_w - 6.).max(min_left));
                (
                    left,
                    Some(Rect::from_min_max(
                        pos2(right.left(), area.center().y - 10.),
                        pos2(area.right() - 4., area.center().y + 10.),
                    )),
                )
            } else {
                (area, None)
            };

            // Optional hover wave button just left of right control / value.
            let show_wave = analyzer_avail && !narrow && (row_hovered || selected);
            let (body_rect, wave_rect) = if show_wave && ctrl_area.is_some() {
                let (b, wr) =
                    body_area.split_left_right_at_x((body_area.right() - 22.).max(body_area.left() + 30.));
                (b, Some(Rect::from_center_size(wr.center(), vec2(18., 18.))))
            } else {
                (body_area, None)
            };

            let res = ui.interact(body_rect, ui.id().with("row"), Sense::click());
            let row = &self.inspector.rows[i];
            let (val_text, val_color) = if !live {
                (row.mode.clone(), DIM)
            } else if row_group == OUTPUT {
                let (t, c, _) = row.output_state(sample, contacts, primary_item.map(|idx| &self.live.items[idx]));
                (t, c)
            } else if row_group == ADC || (row_group == INPUT && toggle_item.is_none()) {
                let (t, c, _) = row.digital_reading(sample);
                (t, c)
            } else {
                (String::new(), DIM)
            };

            res.widget_info(|| {
                WidgetInfo::selected(
                    WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    selected,
                    format!("{pin_short} {} {val_text}", row.title),
                )
            });
            if res.gained_focus() && !res.clicked() {
                res.scroll_to_me(None);
            }

            if ui.is_rect_visible(area) {
                let p = ui.painter();
                // Background & left accent bar.
                if selected {
                    p.rect_filled(area, 2., ROW_SELECTED);
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS));
                } else if row_hovered || res.has_focus() {
                    let bg = if is_active_input {
                        FOCUS.gamma_multiply(0.12)
                    } else if is_active_output {
                        TEAL.gamma_multiply(0.11)
                    } else {
                        ROW_HOVER
                    };
                    p.rect_filled(area, 2., bg);
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS.gamma_multiply(0.45)));
                } else if is_active_input {
                    p.rect_filled(area, 2., FOCUS.gamma_multiply(0.07));
                } else if is_active_output {
                    p.rect_filled(area, 2., TEAL.gamma_multiply(0.06));
                }

                let y = area.center().y;
                let pin_color = if selected { FOCUS } else { DIM };
                text(p, pos2(area.left() + 7., y), Align2::LEFT_CENTER, &pin_short, 11.5, pin_color);

                let pin_col_w = if pin_short.starts_with("GPIO") { 48. } else { 32. };
                let mut x = area.left() + 7. + pin_col_w;

                // Unified single indicator dot for outputs (LED tint or generic output dot).
                if let Some(tint) = row.led {
                    let at = pos2(x + 4., y);
                    if !live {
                        p.circle_filled(at, 3.5, tint.gamma_multiply(0.85));
                    } else if is_active_output {
                        p.circle_filled(at, 6.0, tint.gamma_multiply(0.22));
                        p.circle_filled(at, 3.8, tint);
                    } else {
                        p.circle_stroke(at, 3.5, Stroke::new(1.4_f32, tint.gamma_multiply(0.48)));
                    }
                    x += 14.;
                } else if live && row_group == OUTPUT {
                    let at = pos2(x + 4., y);
                    if is_active_output {
                        p.circle_filled(at, 5.8, TEAL.gamma_multiply(0.20));
                        p.circle_filled(at, 3.5, TEAL);
                    } else {
                        p.circle_stroke(at, 3.5, Stroke::new(1.2_f32, DIM.gamma_multiply(0.65)));
                    }
                    x += 14.;
                }

                // Right-side non-interactive readout (Design mode, outputs, read-only ADC).
                let mut right_edge = body_rect.right() - 4.;
                if ctrl_area.is_none() {
                    if !val_text.is_empty() {
                        if live && row_group == ADC {
                            let bar_rect = Rect::from_min_max(
                                pos2(area.right() - right_w - 4., area.center().y - 10.),
                                pos2(area.right() - 4., area.center().y + 10.),
                            );
                            let share = sample
                                .adc_mv
                                .and_then(|mv| {
                                    let (_, _, reference) = adc_code(&self.info, row.number, mv[row.number])?;
                                    Some(f32::from(mv[row.number]) / reference as f32)
                                })
                                .unwrap_or(0.);
                            paint_scrub_bar(
                                ui,
                                bar_rect,
                                ui.id().with("adc-ro"),
                                share,
                                None,
                                &val_text,
                                false,
                                "",
                            );
                            right_edge = bar_rect.left() - 6.;
                        } else {
                            let p = ui.painter();
                            let vw =
                                p.layout_no_wrap(val_text.clone(), FontId::monospace(11.5), val_color).size().x;
                            text(p, pos2(area.right() - 6., y), Align2::RIGHT_CENTER, &val_text, 11.5, val_color);
                            right_edge = area.right() - vw - 12.;
                        }
                    }

                    // Hover wave button on rows without an interactive right control.
                    if show_wave && right_edge - x > 36. {
                        let wrect = Rect::from_center_size(pos2(right_edge - 9., y), vec2(18., 18.));
                        let wres = ui
                            .interact(wrect, ui.id().with("wave-ro"), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Show in logic analyzer");
                        let wh = wres.hovered() || wres.has_focus();
                        let p = ui.painter();
                        if wh {
                            p.rect_filled(wrect, 2., BTN_HOVER);
                        }
                        paint_wave_icon(p, wrect.center(), if wh { TEAL } else { MUTED });
                        if wres.clicked() {
                            analyzer.select(&pin_short);
                        }
                        right_edge = wrect.left() - 4.;
                    }
                }

                // Hover wave button for rows that have an interactive right control.
                if let Some(wrect) = wave_rect {
                    let wres = ui
                        .interact(wrect, ui.id().with("wave"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Show in logic analyzer");
                    let wh = wres.hovered() || wres.has_focus();
                    let p = ui.painter();
                    if wh {
                        p.rect_filled(wrect, 2., BTN_HOVER);
                    }
                    paint_wave_icon(p, wrect.center(), if wh { TEAL } else { MUTED });
                    if wres.clicked() {
                        analyzer.select(&pin_short);
                    }
                }

                // Row component/net title (clipped cleanly before controls; skip when space is exhausted).
                if right_edge > x + 6. {
                    let name_color = if matches!(row_group, POWER | NET | UNUSED)
                        || (live && row_group == OUTPUT && !is_active_output && val_color == DIM)
                    {
                        MUTED
                    } else {
                        INK
                    };
                    let p = ui.painter();
                    let clip = Rect::from_min_max(pos2(x, area.top()), pos2(right_edge, area.bottom()));
                    let title_p = p.with_clip_rect(clip.intersect(ui.clip_rect()));
                    let mut job =
                        text::LayoutJob::simple_singleline(row.title.clone(), FontId::monospace(12.), name_color);
                    job.wrap = text::TextWrapping::truncate_at_width(clip.width().max(1.));
                    let line = title_p.layout_job(job);
                    title_p.galley(pos2(x, y - line.size().y * 0.5), line, name_color);
                }
            }

            // Interactive right controls (A2 draggable bar or blueish inline toggle button).
            let mut dragging_this = false;
            if let Some(crect) = ctrl_area {
                if let Some((idx, level)) = slider_level {
                    let item_id = self.live.items[idx].id.clone();
                    let pos = *contacts.adc.entry(item_id.clone()).or_default();
                    let value = level.level(pos);
                    let span = f64::from(level.max - level.min).max(1.);
                    let share = ((value - f64::from(level.min)) / span) as f32;
                    let setting_text = compact_level(level, value);
                    let (left_lbl, right_lbl) = if row_group == ADC {
                        let v_str = sample.adc_mv.map_or_else(
                            || "Waiting".into(),
                            |mv| format!("{:.2} V", f64::from(mv[self.inspector.rows[i].number]) / 1000.),
                        );
                        (Some(setting_text.as_str()), v_str)
                    } else {
                        (None, setting_text.clone())
                    };
                    let tip = format!("{}: {}\nDrag horizontally to adjust", level.name, level.text(value));
                    let (bar_res, next_share) =
                        paint_scrub_bar(ui, crect, ui.id().with("scrub"), share, left_lbl, &right_lbl, true, &tip);
                    dragging_this = bar_res.as_ref().is_some_and(|r| r.dragged() || r.is_pointer_button_down_on());
                    if let Some(s) = next_share {
                        let next_val = f64::from(level.min) + f64::from(s) * span;
                        contacts.adc.insert(item_id, level.position(next_val));
                        self.live.selected = Some(idx);
                    }
                    if dragging_this || bar_res.as_ref().is_some_and(|r| r.hovered() && !pointer_busy) {
                        self.inspector.hovered = Some(i);
                        self.live.hovered = Some(idx);
                    }
                } else if let Some(idx) = toggle_item {
                    let (lbl, active) = self.live.items[idx].toggle_label(contacts);
                    let tip = if control::momentary(&self.live.items[idx].kind) {
                        if active { "Click to release" } else { "Click to latch pressed" }
                    } else {
                        "Click to toggle"
                    };
                    let btn = paint_inline_toggle(ui, crect, ui.id().with("toggle"), lbl, active, tip);
                    if btn.clicked() {
                        self.live.items[idx].press(&self.info["interactive"]["inputs"], contacts, true);
                        self.live.selected = Some(idx);
                    }
                }
            }

            let tip = {
                let row = &self.inspector.rows[i];
                if row.detail.is_empty() {
                    format!("{pin_short} · {}\nDouble-click to locate", row.title)
                } else {
                    format!("{pin_short} · {}\n{}\nDouble-click to locate", row.title, row.detail)
                }
            };
            let res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);

            if row_hovered || dragging_this {
                self.inspector.hovered = Some(i);
                if self.live.hovered.is_none() {
                    self.live.hovered = primary_item;
                }
            }
            if res.clicked() {
                self.inspector.selected =
                    if self.inspector.selected == Some(i) && !res.double_clicked() { None } else { Some(i) };
                self.live.selected = self.inspector.selected.and(primary_item);
            }
            if res.double_clicked() {
                self.inspector.locate = target;
            }

            let row = &self.inspector.rows[i];
            let copy_name = if row.pin.starts_with("uno.") { &row.name } else { &row.pin }.clone();
            context_menu(&res, |ui| {
                if analyzer_avail && item(ui, "Show in logic analyzer", "", true) {
                    analyzer.select(&pin_short);
                }
                if item(ui, "Show in circuit", "", true) {
                    self.inspector.locate = target;
                    self.inspector.selected = Some(i);
                    self.live.selected = primary_item;
                }
                if item(ui, "Copy pin name", "", true) {
                    ui.ctx().copy_text(copy_name.clone());
                }
            });

            if self.inspector.selected == Some(i) {
                if reveal {
                    res.scroll_to_me_animation(Some(Align::Min), style::ScrollAnimation::none());
                }
                self.render_drawer(ui, i, sample, contacts, stale, analyzer, primary_item, target);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_drawer(
        &mut self,
        ui: &mut Ui,
        i: usize,
        sample: Sample,
        contacts: &mut Contacts,
        stale: bool,
        analyzer: &mut Analyzer,
        primary_item: Option<usize>,
        target: Option<Pos2>,
    ) {
        let live = sample.ready;
        let pin_short = self.inspector.rows[i].name.clone();
        let analyzer_avail = !stale && analyzer.contains(&pin_short);

        let outer = Frame::NONE
            .fill(FIELD)
            .stroke(Stroke::new(1_f32, SOFT_BORDER))
            .corner_radius(CornerRadius { ne: 2, se: 2, ..Default::default() })
            .outer_margin(Margin { left: 10, right: 2, top: 2, bottom: 5 })
            .inner_margin(Margin::symmetric(9, 7))
            .show(ui, |ui| {
                ui.set_width((ui.available_width()).max(1.));
                ui.spacing_mut().item_spacing.y = 4.;
                ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);

                let row = &self.inspector.rows[i];
                // Part description & wiring plan.
                for id in &row.devices {
                    let desc = part_description(&self.info, id);
                    if !desc.is_empty() {
                        ui.label(RichText::new(desc).size(11.).color(MUTED));
                    }
                    if self.info["components"][part(id)]["kind"] == "Buzzer" {
                        ui.label(RichText::new("Sounds when HIGH").size(11.).color(MUTED));
                    }
                }
                if !row.detail.is_empty() {
                    ui.label(RichText::new(&row.detail).size(11.).color(INK));
                }
                for line in
                    gpio_details(&self.info, &row.pin, self.standalone_only || live).into_iter().flatten().skip(1)
                {
                    ui.label(RichText::new(line).size(11.).color(MUTED));
                }
                let board = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
                if embedded_lab::desktop::analog_only(board, &row.pin) {
                    ui.label(RichText::new("Analog only").size(11.).color(MUTED));
                }

                // Live ADC exact readout & code.
                if live
                    && row.group == ADC
                    && let Some(mv) = sample.adc_mv
                {
                    let reading_mv = mv[row.number];
                    let exact = if let Some((code, max, _)) = adc_code(&self.info, row.number, reading_mv) {
                        format!("{:.3} V  ·  ≈ {code}/{max}", f64::from(reading_mv) / 1000.)
                    } else {
                        format!("{:.3} V", f64::from(reading_mv) / 1000.)
                    };
                    ui.label(RichText::new(exact).size(11.).color(FOCUS));
                }

                // Live exact DragValue for slider items (ADC pot/sensor or HC-SR04 distance).
                if live && let Some(idx) = primary_item {
                    let is_device_trig = matches!(self.live.items[idx].channel, Channel::Device(..))
                        && self.inspector.rows[i].group != INPUT;
                    if !is_device_trig && let Some(level) = self.live.items[idx].slider() {
                        let id = self.live.items[idx].id.clone();
                        let pos = contacts.adc.entry(id).or_default();
                        let mut val = level.level(*pos);
                        let range = f64::from(level.min)..=f64::from(level.max);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(level.name).size(11.).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let field = ui.add(
                                    DragValue::new(&mut val)
                                        .speed(0.1)
                                        .fixed_decimals(1)
                                        .range(range)
                                        .suffix(level.suffix()),
                                );
                                if field.changed() || field.has_focus() || field.dragged() {
                                    self.live.selected = Some(idx);
                                }
                            });
                        });
                        *pos = level.position(val);
                    }
                    let row = &self.inspector.rows[i];
                    let followed = |item: &&Item| {
                        row.names(item) && matches!(item.channel, Channel::Device(..) | Channel::Display(..))
                    };
                    let several = self.live.items.iter().filter(followed).count() > 1;
                    for item in self.live.items.iter().filter(followed) {
                        let mut status = item.status(sample, contacts);
                        if several {
                            status = format!("{} · {status}", item.id);
                        }
                        ui.label(RichText::new(status).size(11.).color(item.tone(contacts)));
                    }
                }

                // Live pinMode mismatch warning if any.
                if let Some(msg) = diagnostics::row_mismatch(&self.inspector.rows[i], sample, stale) {
                    ui.label(RichText::new(msg).size(11.).color(GOLD));
                }

                if !live
                    && self.inspector.rows[i].pin.starts_with("uno.")
                    && !self.diagram.pins.contains_key(&self.inspector.rows[i].pin)
                {
                    ui.label(
                        RichText::new("Right-click the board to add a pin. Aliases share one terminal.")
                            .size(11.)
                            .color(MUTED),
                    );
                }

                // Direct net summary.
                let row = &self.inspector.rows[i];
                if !row.ends.is_empty() {
                    let net_line = row
                        .ends
                        .iter()
                        .map(|end| {
                            let id = part(end);
                            if id == "uno" || row.devices.iter().any(|d| part(d) == id) {
                                end.clone()
                            } else {
                                let desc = part_description(&self.info, id);
                                if desc.is_empty() { end.clone() } else { format!("{end} ({desc})") }
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    ui.label(RichText::new(net_line).size(10.5).color(DIM));
                } else {
                    ui.label(RichText::new("No wire on this label").size(10.5).color(DIM));
                }

                // Action buttons row.
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    if paint_drawer_button(ui, "Locate", false, false).clicked() {
                        self.inspector.locate = target;
                    }
                    if analyzer_avail && paint_drawer_button(ui, "Analyzer", true, true).clicked() {
                        analyzer.select(&pin_short);
                    }
                });
            });

        // Paint crisp 2px blue left accent bar on the drawer.
        let r = outer.response.rect;
        ui.painter().vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, FOCUS));
    }

    /// Renders an interactive analog control that does not own a dedicated ADC pin row
    /// (for example a potentiometer in a divider network or a secondary button on an ADC pin).
    pub(super) fn render_extra_control_row(
        &mut self,
        ui: &mut Ui,
        item_idx: usize,
        pin_tag: &str,
        contacts: &mut Contacts,
        reveal: bool,
    ) {
        let item_id = self.live.items[item_idx].id.clone();
        let item_part = self.live.items[item_idx].part.clone();
        let item_detail = self.live.items[item_idx].detail.clone();
        let selected = self.live.selected == Some(item_idx) && self.inspector.selected.is_none();
        let pin_col_w = if pin_tag.starts_with("GPIO") { 48. } else { 32. };
        ui.push_id(("extra", &item_id), |ui| {
            let w = ui.available_width();
            let (_, area) = ui.allocate_space(vec2(w, ROW_H));
            let pointer_busy = ui.ctx().is_using_pointer();
            let row_hovered = ui.rect_contains_pointer(area) && !pointer_busy;
            let slider = self.live.items[item_idx].slider();
            let narrow = w < 228.;
            let right_w = if slider.is_some() {
                if narrow { 66. } else { 96. }
            } else {
                let (lbl, _) = self.live.items[item_idx].toggle_label(contacts);
                let lw = ui.painter().layout_no_wrap(lbl.to_owned(), FontId::monospace(11.), INK).size().x;
                (lw + 14.).clamp(48., 96.)
            };
            let min_left = area.left() + 7. + pin_col_w + 6.;
            let (body_rect, right_area) = area.split_left_right_at_x((area.right() - right_w - 6.).max(min_left));
            let ctrl_rect = Rect::from_min_max(
                pos2(right_area.left(), area.center().y - 10.),
                pos2(area.right() - 4., area.center().y + 10.),
            );
            let res = ui
                .interact(body_rect, ui.id().with("row"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{pin_tag} · {item_id}\n{item_detail}\nDouble-click to locate"));
            res.widget_info(|| {
                WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), selected, &item_id)
            });
            let active_in = slider.is_none() && self.live.items[item_idx].input_active(contacts);

            if ui.is_rect_visible(area) {
                let p = ui.painter();
                if selected {
                    p.rect_filled(area, 2., ROW_SELECTED);
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS));
                } else if row_hovered || res.has_focus() {
                    p.rect_filled(area, 2., if active_in { FOCUS.gamma_multiply(0.12) } else { ROW_HOVER });
                    p.vline(area.left() + 1., area.y_range(), Stroke::new(2_f32, FOCUS.gamma_multiply(0.45)));
                } else if active_in {
                    p.rect_filled(area, 2., FOCUS.gamma_multiply(0.07));
                }
                let y = area.center().y;
                text(
                    p,
                    pos2(area.left() + 7., y),
                    Align2::LEFT_CENTER,
                    pin_tag,
                    11.5,
                    if selected { FOCUS } else { DIM },
                );
                let x = area.left() + 7. + pin_col_w;
                let right_edge = body_rect.right() - 4.;
                if right_edge > x + 6. {
                    let clip = Rect::from_min_max(pos2(x, area.top()), pos2(right_edge, area.bottom()));
                    let tp = p.with_clip_rect(clip.intersect(ui.clip_rect()));
                    let mut job = text::LayoutJob::simple_singleline(item_id.clone(), FontId::monospace(12.), INK);
                    job.wrap = text::TextWrapping::truncate_at_width(clip.width().max(1.));
                    let line = tp.layout_job(job);
                    tp.galley(pos2(x, y - line.size().y * 0.5), line, INK);
                }
            }

            let mut dragging_this = false;
            if let Some(level) = slider {
                let pos = *contacts.adc.entry(item_id.clone()).or_default();
                let value = level.level(pos);
                let span = f64::from(level.max - level.min).max(1.);
                let share = ((value - f64::from(level.min)) / span) as f32;
                let text_val = compact_level(level, value);
                let tip = format!("{}: {}\nDrag horizontally to adjust", level.name, level.text(value));
                let (bar_res, next_share) =
                    paint_scrub_bar(ui, ctrl_rect, ui.id().with("scrub"), share, None, &text_val, true, &tip);
                dragging_this = bar_res.as_ref().is_some_and(|r| r.dragged() || r.is_pointer_button_down_on());
                if let Some(s) = next_share {
                    let next_val = f64::from(level.min) + f64::from(s) * span;
                    contacts.adc.insert(item_id.clone(), level.position(next_val));
                    self.live.selected = Some(item_idx);
                }
            } else {
                let (lbl, active) = self.live.items[item_idx].toggle_label(contacts);
                let tip = if control::momentary(&self.live.items[item_idx].kind) {
                    if active { "Click to release" } else { "Click to latch pressed" }
                } else {
                    "Click to toggle"
                };
                let btn = paint_inline_toggle(ui, ctrl_rect, ui.id().with("toggle"), lbl, active, tip);
                if btn.clicked() {
                    self.live.items[item_idx].press(&self.info["interactive"]["inputs"], contacts, true);
                    self.live.selected = Some(item_idx);
                }
            }

            if row_hovered || dragging_this {
                self.live.hovered = Some(item_idx);
            }
            if res.clicked() {
                self.inspector.selected = None;
                self.live.selected = if selected && !res.double_clicked() { None } else { Some(item_idx) };
            }
            if res.double_clicked() {
                self.inspector.locate = self.diagram.parts.get(&item_part).map(|p| p.mid);
            }
            if selected {
                if reveal {
                    res.scroll_to_me_animation(Some(Align::Min), style::ScrollAnimation::none());
                }
                let outer = Frame::NONE
                    .fill(FIELD)
                    .stroke(Stroke::new(1_f32, SOFT_BORDER))
                    .corner_radius(CornerRadius { ne: 2, se: 2, ..Default::default() })
                    .outer_margin(Margin { left: 10, right: 2, top: 2, bottom: 5 })
                    .inner_margin(Margin::symmetric(9, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.));
                        ui.spacing_mut().item_spacing.y = 4.;
                        ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
                        let desc = part_description(&self.info, &item_id);
                        if !desc.is_empty() {
                            ui.label(RichText::new(desc).size(11.).color(MUTED));
                        }
                        ui.label(RichText::new(&item_detail).size(11.).color(DIM));
                        if let Some(level) = slider {
                            let pos = contacts.adc.entry(item_id.clone()).or_default();
                            let mut val = level.level(*pos);
                            let range = f64::from(level.min)..=f64::from(level.max);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(level.name).size(11.).color(MUTED));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add(
                                        DragValue::new(&mut val)
                                            .speed(0.1)
                                            .fixed_decimals(1)
                                            .range(range)
                                            .suffix(level.suffix()),
                                    );
                                });
                            });
                            *pos = level.position(val);
                        }
                        ui.add_space(2.);
                        if paint_drawer_button(ui, "Locate", false, false).clicked() {
                            self.inspector.locate = self.diagram.parts.get(&item_part).map(|p| p.mid);
                        }
                    });
                let r = outer.response.rect;
                ui.painter().vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, FOCUS));
            }
        });
    }
}
