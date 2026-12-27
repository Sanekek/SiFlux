//! Trust review shown before local build tools run.
use crate::{
    App,
    project::{After, Snapshot},
    theme::{self, INK, MUTED, TEAL, dialog_button, dialog_header, text},
};
use eframe::egui::*;

impl App {
    pub(super) fn build_dialog(&mut self, ui: &mut Ui, snapshot: &Snapshot, error: &mut Option<String>) -> bool {
        if !self.matches_snapshot(snapshot) {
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
        ui.set_width(496.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, 496., 41.);
        let p = ui.painter();
        let at = |x, y| header.min + vec2(x, y);
        let stroke = Stroke::new(1.35_f32, MUTED);
        p.add(Shape::closed_line(
            vec![
                at(25., 13.),
                at(32., 15.5),
                at(32., 20.),
                at(31., 23.5),
                at(28., 26.5),
                at(25., 28.),
                at(22., 26.5),
                at(19., 23.5),
                at(18., 20.),
                at(18., 15.5),
            ],
            stroke,
        ));
        p.add(Shape::line(vec![at(22., 20.), at(24., 22.), at(28., 18.)], stroke));
        text(p, at(43., 20.5), Align2::LEFT_CENTER, "Trust this project?", 14., INK);
        let (cancel, remember, once) = Frame::NONE
            .inner_margin(Margin::symmetric(16, 15))
            .show(ui, |ui| {
                ui.set_width(464.);
                let main = snapshot.project.main();
                let board = format!("Board · {}", snapshot.board.id);
                let width =
                    |s: &str, size| ui.painter().layout_no_wrap(s.into(), FontId::monospace(size), INK).size().x;
                let inline =
                    width(&main, 13.) + width(&board, 12.) + width(operation, 13.) + 24. <= ui.available_width();
                ui.horizontal(|ui| {
                    ui.colored_label(TEAL, &main);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if inline {
                            ui.colored_label(INK, operation);
                            ui.label(RichText::new("·").size(12.).color(MUTED));
                        }
                        ui.label(RichText::new(board).size(12.).color(MUTED));
                    });
                });
                if !inline {
                    ui.add_space(5.);
                    ui.add(Label::new(RichText::new(operation).color(INK)).wrap());
                }
                if let Some(settings) = snapshot.board.summary() {
                    ui.add_space(5.);
                    let note = match snapshot.simulate {
                        true => "The simulator keeps the standard board settings.".into(),
                        false => settings,
                    };
                    ui.add(Label::new(RichText::new(note).size(12.).color(MUTED)).wrap());
                }
                let graph = snapshot.project.graph.as_ref().filter(|_| snapshot.simulate);
                let mut files = snapshot.project.firmware().filter(|(name, _)| **name != main).peekable();
                let libraries = &snapshot.project.libraries;
                if files.peek().is_some() || graph.is_some() || !libraries.is_empty() {
                    ui.add_space(6.);
                    ScrollArea::both().max_height(220.).auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        for (name, _) in files {
                            ui.colored_label(TEAL, name);
                        }
                        for library in libraries {
                            let state = if library.edited.is_some() { "edited copy" } else { "original" };
                            ui.horizontal(|ui| {
                                ui.colored_label(TEAL, format!("libraries/{}", library.dir));
                                ui.label(RichText::new(format!("{} · {state}", library.label())).color(MUTED));
                            });
                        }
                        if let Some(graph) = graph {
                            ui.monospace(format!("{graph:#}"));
                        }
                    });
                }
                if !snapshot.warnings.is_empty() {
                    ui.add_space(6.);
                    ui.colored_label(theme::AMBER, "Review library includes before trusting:");
                    ScrollArea::vertical().id_salt("library-warnings").max_height(120.).show(ui, |ui| {
                        for warning in &snapshot.warnings {
                            ui.add(Label::new(RichText::new(warning).size(12.).color(INK)).wrap());
                        }
                    });
                }
                if snapshot.project.standalone_only() {
                    ui.add_space(6.);
                    ui.add(Label::new(crate::project::ESP_ADC_SIMULATION_LIMIT).wrap());
                }
                ui.add_space(12.);
                let (reach, unlimited) = crate::assistant::runs::reach();
                ui.horizontal(|ui| {
                    if !unlimited {
                        ui.add(Label::new(RichText::new(reach).size(12.).color(MUTED)).wrap());
                        return;
                    }
                    let amber = theme::AMBER;
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
                    let at = |x, y| icon.min + vec2(x, y);
                    let stroke = Stroke::new(1.35_f32, amber);
                    ui.painter().add(Shape::closed_line(vec![at(9., 2.), at(17., 16.), at(1., 16.)], stroke));
                    ui.painter().line_segment([at(9., 6.), at(9., 11.)], stroke);
                    ui.painter().circle_filled(at(9., 13.5), 0.85, amber);
                    ui.add(Label::new(RichText::new(reach).size(12.).color(amber)).wrap());
                });
                ui.add_space(8.);
                ui.add(
                    Label::new(
                        RichText::new("If you trust it, assistants can also build and simulate it by themselves. SiFlux asks again after changes from another program, new libraries or another board.")
                            .size(12.)
                            .color(MUTED),
                    )
                    .wrap(),
                );
                if let Some(message) = error.as_deref() {
                    ui.add_space(7.);
                    ui.add(Label::new(RichText::new(message).color(Color32::LIGHT_RED)).wrap());
                }
                ui.add_space(16.);
                let (remember, once) = if snapshot.simulate {
                    ("Trust and run", "Run once")
                } else {
                    ("Trust and build", "Build once")
                };
                ui.horizontal(|ui| {
                    let cancel = dialog_button(ui, "Cancel", 73., false, MUTED).clicked();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let once = dialog_button(ui, once, 102., true, INK).clicked();
                        let remember = dialog_button(ui, remember, 141., false, MUTED).clicked();
                        (cancel, remember, once)
                    })
                    .inner
                })
                .inner
            })
            .inner;
        if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        if !remember && !once {
            return true;
        }
        if remember {
            if let Err(e) = self.book.trust(&snapshot.project, snapshot.board) {
                *error = Some(format!("Could not save trust. {e}"));
                ui.ctx().request_repaint();
                return true;
            }
            self.vouch();
        }
        self.start_build(ui.ctx(), snapshot.clone());
        false
    }
}
