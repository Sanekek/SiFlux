//! Top-level pin inspector sidebar panel, search/filter bar and grouped row list.
use super::*;

impl Canvas {
    pub fn pins(
        &mut self,
        ui: &mut Ui,
        sample: Sample,
        contacts: &mut Contacts,
        stale: bool,
        analyzer: &mut Analyzer,
    ) {
        let board = self.info["graph"]["parts"]["uno"].as_str().unwrap_or_default().to_owned();
        let live = sample.ready;
        let (state_text, state_color) = if live && stale {
            ("Previous snapshot", GOLD)
        } else if live && contacts.paused {
            ("Paused", GOLD)
        } else if live {
            ("Live", TEAL)
        } else {
            ("Design", MUTED)
        };

        let io_count =
            self.inspector.rows.iter().filter(|r| matches!(r.group, ADC | INPUT | OUTPUT | OTHER)).count();
        let adc_count = self.inspector.rows.iter().filter(|r| r.group == ADC).count();
        let summary = if adc_count > 0 {
            format!("{io_count} I/O · {adc_count} ADC")
        } else if io_count > 0 {
            format!("{io_count} I/O")
        } else {
            let connected = self.inspector.rows.iter().filter(|r| r.group != NET && !r.ends.is_empty()).count();
            format!("{connected} wired")
        };

        // Compact header: board + status on the left, I/O summary on the right only when it fits cleanly.
        let avail_w = ui.available_width();
        let show_summary = {
            let p = ui.painter();
            let bw = p.layout_no_wrap(board.clone(), FontId::monospace(13.), INK).size().x;
            let sw = p.layout_no_wrap(state_text.to_owned(), FontId::monospace(13.), state_color).size().x;
            let sum_w = p.layout_no_wrap(summary.clone(), FontId::monospace(11.), DIM).size().x;
            bw + sw + sum_w + if live { 38. } else { 26. } <= avail_w
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.strong(&board);
            if live {
                let (dot_rect, _) = ui.allocate_exact_size(vec2(6., 14.), Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 3., state_color);
            }
            ui.colored_label(state_color, state_text);
            if show_summary {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(&summary).size(11.).color(DIM)).on_hover_text(
                        "Counts wired signal pins. Analog and digital aliases can share a physical pin.",
                    );
                });
            }
        });

        let notes = self.model_notes();
        self.inspector.hovered = None;
        self.live.hovered = None;
        let hint = if avail_w < 210. { "Find pin…" } else { "Find pin or part…" };
        let search = search_field(
            ui,
            ui.id().with("pin-search"),
            &mut self.inspector.query,
            hint,
            vec2(ui.available_width(), 26.),
        );
        if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.inspector.query.clear();
        }

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = vec2(7., 2.);
            ui.spacing_mut().item_spacing.x = 3.;
            for (i, label) in ["All", "Inputs", "Outputs"].into_iter().enumerate() {
                if choice_value(ui, &mut self.inspector.filter, i, label).changed() {
                    self.inspector.clear();
                    self.live.selected = None;
                }
            }
        });
        if search.changed() {
            self.inspector.clear();
            self.live.selected = None;
        }

        // Subtle separator between fixed header and scrollable list.
        let (sep_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.), Sense::hover());
        ui.painter().hline(sep_rect.x_range(), sep_rect.center().y, Stroke::new(1_f32, SOFT_BORDER));

        // Compute primary item ownership per row so extra/secondary analog controls have accurate
        // counts and canvas-to-inspector reveal sync.
        let primary_items: Vec<Option<usize>> = self
            .inspector
            .rows
            .iter()
            .map(|row| {
                self.live
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| row.names(item))
                    // Of several displays on a pin, the one with a problem matters.
                    .min_by_key(|(_, item)| {
                        let good = contacts.pictures.get(&item.id).is_none_or(|p| p.good() != Some(false));
                        (item.slider().is_none(), good)
                    })
                    .map(|(idx, _)| idx)
            })
            .collect();
        let extra_analog_all: Vec<(usize, String)> = if live {
            self.live
                .items
                .iter()
                .enumerate()
                .filter(|(idx, item)| item.channel == Channel::Analog && !primary_items.contains(&Some(*idx)))
                .map(|(idx, item)| {
                    let pin = self
                        .inspector
                        .rows
                        .iter()
                        .find(|r| r.group == ADC && r.names(item))
                        .map_or_else(|| "Net".to_owned(), |r| r.name.clone());
                    (idx, pin)
                })
                .collect()
        } else {
            vec![]
        };

        if self.inspector.reveal {
            if let Some(live_idx) = self.live.selected
                && extra_analog_all.iter().any(|(idx, _)| *idx == live_idx)
            {
                self.inspector.selected = None;
                self.inspector.collapsed[ADC] = false;
            } else if let Some(i) = self.inspector.selected {
                match self.inspector.rows[i].group {
                    g if g < MAIN_GROUPS => self.inspector.collapsed[g] = false,
                    POWER | NET => self.inspector.show_plumbing = true,
                    UNUSED => self.inspector.show_unwired = true,
                    _ => {}
                }
            }
        }
        let query = self.inspector.query.trim().to_lowercase();
        let reveal = std::mem::take(&mut self.inspector.reveal);
        let mut visible = 0usize;

        let gutter = ui.spacing().scroll.bar_width;
        ScrollArea::vertical().id_salt("pin-list").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width((ui.available_width() - gutter).max(1.));
            ui.spacing_mut().item_spacing.y = 1.;
            if live && contacts.paused {
                ui.label(RichText::new("Paused · input changes apply on resume.").size(11.).color(MUTED));
            }
            if self.standalone_only {
                ui.colored_label(GOLD, crate::project::ESP_ADC_SIMULATION_LIMIT);
            }
            if let Some(target) = diagnostics::show(ui, &self.inspector, sample, stale) {
                let idx =
                    self.inspector.rows.iter().position(|row| row.pin == target || row.ends.contains(&target));
                self.inspector.reveal(idx);
                self.inspector.locate = self
                    .diagram
                    .pins
                    .get(&target)
                    .map(|v| v.0)
                    .or_else(|| self.diagram.parts.get(&target).map(|p| p.mid));
                ui.ctx().request_repaint();
            }

            // Main signal groups: Analog inputs, Digital inputs, Outputs, Other connections.
            for (group, name) in GROUPS.iter().enumerate().take(MAIN_GROUPS) {
                if self.inspector.filter == 1 && !matches!(group, ADC | INPUT)
                    || self.inspector.filter == 2 && group != OUTPUT
                {
                    continue;
                }
                let indices: Vec<usize> = self
                    .inspector
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.group == group && r.search.contains(&query))
                    .map(|(i, _)| i)
                    .collect();

                // Divider controls and secondary controls sharing an ADC pin.
                let extra_analog: Vec<(usize, String)> = if live && group == ADC && self.inspector.filter < 2 {
                    extra_analog_all
                        .iter()
                        .filter(|(idx, pin)| {
                            let item = &self.live.items[*idx];
                            format!("{pin} {} {} {}", item.id, item.kind, item.detail)
                                .to_lowercase()
                                .contains(&query)
                        })
                        .cloned()
                        .collect()
                } else {
                    vec![]
                };

                let count = indices.len() + extra_analog.len();
                if count == 0 {
                    continue;
                }
                visible += count;

                let open = !self.inspector.collapsed[group] || !query.is_empty();
                let header_title = match group {
                    ADC if live => {
                        if let Some(mv) = self.info["interactive"]["adc"]["reference_mv"].as_u64() {
                            format!("ANALOG INPUTS · {} V", mv as f64 / 1000.)
                        } else {
                            "ANALOG INPUTS".into()
                        }
                    }
                    INPUT if live => "CONTROLS · DIGITAL INPUTS".into(),
                    _ => name.to_uppercase(),
                };
                if paint_group_header(ui, &header_title, count, query.is_empty().then_some(open)) {
                    self.inspector.collapsed[group] = open;
                    if open {
                        if self.inspector.selected.is_some_and(|i| self.inspector.rows[i].group == group) {
                            self.inspector.selected = None;
                            self.live.selected = None;
                        } else if group == ADC
                            && self
                                .live
                                .selected
                                .is_some_and(|idx| extra_analog_all.iter().any(|(e, _)| *e == idx))
                        {
                            self.live.selected = None;
                        }
                    }
                }
                if !open {
                    continue;
                }

                for i in indices {
                    self.render_signal_row(ui, i, primary_items[i], sample, contacts, stale, analyzer, reveal);
                }

                for (item_idx, pin_tag) in extra_analog {
                    self.render_extra_control_row(ui, item_idx, &pin_tag, contacts, reveal);
                }
            }

            // Tucked-away sections (only under "All" filter).
            if self.inspector.filter == 0 {
                let plumbing: Vec<usize> = self
                    .inspector
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| matches!(r.group, POWER | NET) && r.search.contains(&query))
                    .map(|(i, _)| i)
                    .collect();
                if !plumbing.is_empty() {
                    visible += plumbing.len();
                    ui.add_space(4.);
                    let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.), Sense::hover());
                    ui.painter().hline(sep.x_range(), sep.center().y, Stroke::new(1_f32, SOFT_BORDER));
                    let open = self.inspector.show_plumbing || !query.is_empty();
                    if paint_group_header(
                        ui,
                        "POWER & INTERNAL NETS",
                        plumbing.len(),
                        query.is_empty().then_some(open),
                    ) {
                        self.inspector.show_plumbing = !open;
                        if open
                            && self
                                .inspector
                                .selected
                                .is_some_and(|i| matches!(self.inspector.rows[i].group, POWER | NET))
                        {
                            self.inspector.selected = None;
                            self.live.selected = None;
                        }
                    }
                    if open {
                        for i in plumbing {
                            self.render_signal_row(
                                ui,
                                i,
                                primary_items[i],
                                sample,
                                contacts,
                                stale,
                                analyzer,
                                reveal,
                            );
                        }
                    }
                }

                let unwired: Vec<usize> = self
                    .inspector
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.group == UNUSED && r.search.contains(&query))
                    .map(|(i, _)| i)
                    .collect();
                if !unwired.is_empty() {
                    visible += unwired.len();
                    let open = self.inspector.show_unwired || !query.is_empty();
                    if paint_group_header(ui, "UNWIRED PINS", unwired.len(), query.is_empty().then_some(open)) {
                        self.inspector.show_unwired = !open;
                        if open && self.inspector.selected.is_some_and(|i| self.inspector.rows[i].group == UNUSED)
                        {
                            self.inspector.selected = None;
                            self.live.selected = None;
                        }
                    }
                    if open {
                        for i in unwired {
                            self.render_signal_row(
                                ui,
                                i,
                                primary_items[i],
                                sample,
                                contacts,
                                stale,
                                analyzer,
                                reveal,
                            );
                        }
                    }
                }
            }

            if visible == 0 {
                ui.add_space(10.);
                ui.label(RichText::new("No matching pins").size(11.5).color(DIM));
            }

            if live || !notes.is_empty() || (self.info["interactive"].is_object() && !self.standalone_only) {
                ui.add_space(8.);
                let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.), Sense::hover());
                ui.painter().hline(sep.x_range(), sep.center().y, Stroke::new(1_f32, SOFT_BORDER));
                ui.add_space(4.);
                for note in notes {
                    ui.label(RichText::new(note).size(11.).color(MUTED));
                }
                if live {
                    ui.label(RichText::new("Qualitative GPIO · pulses may be missed.").size(10.5).color(DIM));
                    if self.info["interactive"]["adc"].is_object() {
                        ui.label(
                            RichText::new(
                                "ADC solver estimates · 100 µs step. Light, moisture and water are relative.",
                            )
                            .size(10.5)
                            .color(DIM),
                        );
                    }
                } else if self.info["interactive"].is_object() && !self.standalone_only {
                    ui.label(RichText::new("Press Run to simulate").size(11.).color(DIM));
                }
            }
        });
    }
}
