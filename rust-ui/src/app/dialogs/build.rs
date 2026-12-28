//! Trust review shown before local build tools run on an untrusted project or unreviewed library warning.
use crate::{
    App,
    project::{After, Snapshot},
    theme::{AMBER, INK, MUTED, TEAL, dialog_close, dialog_header, rgb, text},
};
use eframe::egui::*;
use serde_json::Value;

const WIDTH: f32 = 468.;

fn quiet_action(ui: &mut Ui, label: &str, width: f32, primary: bool) -> Response {
    let (rect, res) = ui.allocate_exact_size(vec2(width, 25.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let active = res.is_pointer_button_down_on();
    let (fill, stroke, ink) = if primary {
        if active {
            (rgb(0x23252a), rgb(0x52555c), Color32::WHITE)
        } else if res.hovered() || res.has_focus() {
            (rgb(0x33363c), rgb(0x5a5d64), Color32::WHITE)
        } else {
            (rgb(0x282a2f), rgb(0x45474c), INK)
        }
    } else if active {
        (rgb(0x181a1d), rgb(0x3c3e44), INK)
    } else if res.hovered() || res.has_focus() {
        (rgb(0x27292e), rgb(0x45474d), INK)
    } else {
        (rgb(0x1d1f23), rgb(0x2e3035), rgb(0x9b9fa6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, Stroke::new(1_f32, stroke), StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, ink);
    res.on_hover_cursor(CursorIcon::PointingHand)
}

fn amber_card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(223, 191, 147, 20))
        .stroke(Stroke::new(1_f32, Color32::from_rgba_unmultiplied(223, 191, 147, 62)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let (icon, _) = ui.allocate_exact_size(vec2(14., 16.), Sense::hover());
                let at = |x, y| icon.min + vec2(x, y);
                let stroke = Stroke::new(1.25_f32, AMBER);
                let p = ui.painter();
                p.add(Shape::closed_line(vec![at(7., 2.), at(13.2, 13.), at(0.8, 13.)], stroke));
                p.line_segment([at(7., 5.5), at(7., 9.2)], stroke);
                p.circle_filled(at(7., 11.2), 0.75, AMBER);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    body(ui);
                });
            });
        });
}

fn details_toggle(ui: &mut Ui, open: bool, count: usize) -> Response {
    let label = format!("View files & libraries ({count})");
    let font = FontId::monospace(11.5);
    let galley = ui.painter().layout_no_wrap(label, font, Color32::PLACEHOLDER);
    let width = 15. + galley.size().x;
    let (rect, res) = ui.allocate_exact_size(vec2(width, 18.), Sense::click());
    let fg = if res.hovered() { INK } else { rgb(0x8b9098) };
    let p = ui.painter();
    let cx = rect.left() + 5.;
    let cy = rect.center().y;
    let pts = if open {
        vec![pos2(cx - 3., cy - 1.5), pos2(cx, cy + 2.), pos2(cx + 3., cy - 1.5)]
    } else {
        vec![pos2(cx - 1.5, cy - 3.), pos2(cx + 2., cy), pos2(cx - 1.5, cy + 3.)]
    };
    p.add(Shape::line(pts, Stroke::new(1.3_f32, fg)));
    p.galley(pos2(rect.left() + 15., cy - galley.size().y / 2.), galley, fg);
    res.on_hover_cursor(CursorIcon::PointingHand)
}

fn file_row(ui: &mut Ui, left: &str, left_color: Color32, tag: &str) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 16.), Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.;
        ui.label(RichText::new(tag).size(11.).color(rgb(0x7c7f86)));
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(Label::new(RichText::new(left).size(11.5).color(left_color)).truncate());
        });
    });
}

fn circuit_summary(graph: &Value) -> String {
    let parts = graph["parts"].as_object().map_or(0, |m| m.len());
    let wires = graph["wires"].as_array().map_or(0, Vec::len);
    let p = if parts == 1 { "part" } else { "parts" };
    let w = if wires == 1 { "wire" } else { "wires" };
    format!("{parts} {p} · {wires} {w}")
}

impl App {
    pub(super) fn build_dialog(&mut self, ui: &mut Ui, snapshot: &Snapshot, error: &mut Option<String>) -> bool {
        let details_id = ui.id().with("trust-details");
        if !self.matches_snapshot(snapshot) {
            ui.data_mut(|d| d.remove::<bool>(details_id));
            self.notice = "Snapshot changed. Review the new request.".into();
            return false;
        }
        let operation = if snapshot.project.standalone_only() {
            "Build only · standalone project"
        } else if snapshot.live && snapshot.project.graph.is_none() {
            match embedded_lab::desktop::esp_uart_mode(snapshot.board.id) {
                Some(embedded_lab::desktop::EspUartMode::TxOnly) => {
                    "Run live in QEMU · S2 prototype (UART TX only)"
                }
                Some(embedded_lab::desktop::EspUartMode::BidirectionalFifoFull) => {
                    "Run live in QEMU · bidirectional UART0 (FIFO-full RX)"
                }
                Some(embedded_lab::desktop::EspUartMode::Bidirectional) => {
                    "Run live in QEMU · bidirectional UART0"
                }
                None => "Run live in the simulator · interactive UART",
            }
        } else if snapshot.requirement == embedded_lab::desktop::Requirement::Esp && snapshot.simulate {
            if snapshot.board.id == "esp32s2" {
                "Simulate GPIO & UART TX · S2 prototype with S3 CPU model"
            } else {
                "Simulate GPIO & bidirectional UART in QEMU"
            }
        } else if snapshot.simulate && snapshot.board.id == "esp32s2" {
            "Check GPIO13 in the experimental S2 prototype (S3 CPU model, limited peripherals)"
        } else if snapshot.simulate && embedded_lab::desktop::check_pin(snapshot.board.id) == Some("GPIO13") {
            "Build and check GPIO13 registers in QEMU (experimental)"
        } else if snapshot.simulate {
            "Build and simulate"
        } else {
            "Build only"
        };
        let operation = match snapshot.after {
            After::Save => "Build and save the program",
            After::Upload => "Build for upload review",
            After::Nothing | After::Chat | After::ExternalApp => operation,
        };

        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;

        // Header
        let header = dialog_header(ui, WIDTH, 40.);
        let p = ui.painter();
        let at = |x, y| header.min + vec2(x, y);
        let stroke = Stroke::new(1.35_f32, MUTED);
        p.add(Shape::closed_line(
            vec![
                at(23., 13.),
                at(29.5, 15.5),
                at(29.5, 20.),
                at(28.5, 23.2),
                at(25.8, 25.8),
                at(23., 27.),
                at(20.2, 25.8),
                at(17.5, 23.2),
                at(16.5, 20.),
                at(16.5, 15.5),
            ],
            stroke,
        ));
        p.add(Shape::line(vec![at(20.3, 20.), at(22.2, 21.9), at(25.8, 18.2)], stroke));
        text(p, at(40., 20.), Align2::LEFT_CENTER, "Trust this project?", 13.5, INK);
        let closed = dialog_close(ui, header, "Close").clicked();

        // Body
        let body_w = WIDTH - 32.;
        Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
            ui.set_width(body_w);
            ui.spacing_mut().item_spacing = vec2(8., 0.);

            let main = snapshot.project.main();
            let meta = format!("{} · {operation}", snapshot.board.name);
            let measure = |s: &str, size| ui.painter().layout_no_wrap(s.into(), FontId::monospace(size), INK).size().x;
            let inline = measure(&main, 13.5) + measure(&meta, 11.5) + 16. <= body_w;
            if inline {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&main).size(13.5).color(Color32::WHITE));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(&meta).size(11.5).color(rgb(0x7c7f86)));
                    });
                });
            } else {
                ui.label(RichText::new(&main).size(13.5).color(Color32::WHITE));
                ui.add_space(4.);
                ui.add(Label::new(RichText::new(&meta).size(11.5).color(rgb(0x7c7f86))).wrap());
            }

            if let Some(settings) = snapshot.board.summary() {
                ui.add_space(5.);
                let note = if snapshot.simulate {
                    "The simulator keeps the standard board settings.".into()
                } else {
                    settings
                };
                ui.add(Label::new(RichText::new(note).size(11.5).color(rgb(0x8b9098))).wrap());
            }

            ui.add_space(10.);
            ui.add(
                Label::new(
                    RichText::new(
                        "Trusted projects build and simulate without prompting again, unless changed outside SiFlux.",
                    )
                    .size(11.5)
                    .color(rgb(0x9b9fa6)),
                )
                .wrap(),
            );

            if !snapshot.warnings.is_empty() {
                ui.add_space(10.);
                amber_card(ui, |ui| {
                    ui.label(RichText::new("Review library includes before trusting").size(11.5).color(AMBER));
                    ui.add_space(4.);
                    ScrollArea::vertical()
                        .id_salt("library-warnings")
                        .max_height(110.)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 3.;
                            for warning in &snapshot.warnings {
                                ui.add(
                                    Label::new(RichText::new(warning).size(11.5).color(rgb(0xd6d8dc))).wrap(),
                                );
                            }
                        });
                });
            }

            if snapshot.project.standalone_only() {
                ui.add_space(10.);
                ui.add(Label::new(RichText::new(crate::project::ESP_ADC_SIMULATION_LIMIT).size(11.5).color(MUTED)).wrap());
            }

            let (reach, unlimited) = crate::assistant::runs::reach();
            if unlimited {
                ui.add_space(10.);
                amber_card(ui, |ui| {
                    ui.add(Label::new(RichText::new(reach).size(11.5).color(AMBER)).wrap());
                });
            }

            if let Some(message) = error.as_deref() {
                ui.add_space(8.);
                ui.add(Label::new(RichText::new(message).size(12.).color(Color32::LIGHT_RED)).wrap());
            }

            let graph = snapshot.project.graph.as_ref().filter(|_| snapshot.simulate);
            let files: Vec<_> = snapshot.project.firmware().filter(|(name, _)| **name != main).collect();
            let libraries = &snapshot.project.libraries;
            let count = 1 + files.len() + libraries.len() + usize::from(graph.is_some());
            let mut open = ui.data_mut(|d| d.get_temp::<bool>(details_id).unwrap_or(false));

            ui.add_space(10.);
            ui.horizontal(|ui| {
                if details_toggle(ui, open, count).clicked() {
                    open = !open;
                    ui.data_mut(|d| d.insert_temp(details_id, open));
                }
                if !unlimited {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("Sandboxed · no network").size(11.).color(rgb(0x6f737b)))
                            .on_hover_text(reach);
                    });
                }
            });

            if open {
                ui.add_space(8.);
                Frame::new()
                    .fill(rgb(0x131416))
                    .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
                    .corner_radius(3)
                    .inner_margin(Margin::symmetric(11, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ScrollArea::vertical()
                            .id_salt("trust-files")
                            .max_height(150.)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 4.;
                                file_row(ui, &main, TEAL, "main sketch");
                                for (name, _) in &files {
                                    let lower = name.to_ascii_lowercase();
                                    let kind = if lower.ends_with(".h") || lower.ends_with(".hpp") {
                                        "header"
                                    } else {
                                        "source"
                                    };
                                    file_row(ui, name, TEAL, kind);
                                }
                                for library in libraries {
                                    let state = if library.edited.is_some() { "edited copy" } else { "original" };
                                    file_row(
                                        ui,
                                        &format!("libraries/{}", library.dir),
                                        TEAL,
                                        &format!("{} · {state}", library.label()),
                                    );
                                }
                                if let Some(graph) = graph {
                                    file_row(ui, "Circuit wiring", rgb(0xcfd1d5), &circuit_summary(graph));
                                }
                            });
                    });
            }
        });

        // Footer divider + right-aligned action group (Option B)
        let (sep, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), Sense::hover());
        ui.painter().rect_filled(sep, 0., rgb(0x2b2d31));

        let (remember_label, once_label) =
            if snapshot.simulate { ("Trust and run", "Run once") } else { ("Trust and build", "Build once") };
        let (remember, once, cancel) = Frame::new()
            .fill(rgb(0x151618))
            .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
            .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(WIDTH - 28., 25.), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let remember = quiet_action(ui, remember_label, 124., true).clicked();
                    let once = quiet_action(ui, once_label, 90., false).clicked();
                    let cancel = quiet_action(ui, "Cancel", 68., false).clicked();
                    (remember, once, cancel)
                })
                .inner
            })
            .inner;

        if closed || cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
            ui.data_mut(|d| d.remove::<bool>(details_id));
            return false;
        }
        if !remember && !once {
            return true;
        }
        if remember {
            if let Err(e) = self.book.trust(&snapshot.project) {
                *error = Some(format!("Could not save trust. {e}"));
                ui.ctx().request_repaint();
                return true;
            }
            self.vouch();
        }
        ui.data_mut(|d| d.remove::<bool>(details_id));
        self.start_build(ui.ctx(), snapshot.clone());
        false
    }
}
