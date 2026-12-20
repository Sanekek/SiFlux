use crate::theme::{self, BORDER, FIELD, INK, MUTED, SEP, rgb, text};
use eframe::egui::*;
use embedded_lab::desktop::ports::{Inventory, Port, discover};
use std::sync::mpsc::{self, Receiver, TryRecvError};

type Scan = Result<Inventory, String>;

#[derive(Clone, Copy)]
pub enum HeaderIcon {
    Usb,
    Upload,
    Serial,
    Warning,
}

pub fn friendly_bridge(port: &Port) -> &str {
    match (port.vendor, port.product) {
        (0x2341, _) | (0x2a03, _) => "Arduino USB-CDC",
        (0x1a86, 0x7523) | (0x1a86, 0x5523) | (0x1a86, 0x55d4) => "CH340 USB-Serial",
        (0x10c4, 0xea60) | (0x10c4, 0xea70) => "CP210x USB-UART",
        (0x0403, _) => "FTDI USB-Serial",
        (0x303a, _) => "ESP32 USB-Serial",
        (0x067b, _) => "Prolific USB-Serial",
        _ => match port.driver.as_deref() {
            Some("ch341") => "CH340 USB-Serial",
            Some("cp210x") => "CP210x USB-UART",
            Some("ftdi_sio") => "FTDI USB-Serial",
            Some("cdc_acm") => "USB-CDC Serial",
            Some("pl2303") => "Prolific USB-Serial",
            Some(driver) => driver,
            None => "Unknown USB bridge",
        },
    }
}

pub fn modal_header(ui: &mut Ui, width: f32, title: &str, right_hint: Option<&str>, icon: HeaderIcon) {
    let (header, _) = ui.allocate_exact_size(vec2(width, 41.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(header, CornerRadius { nw: 3, ne: 3, ..Default::default() }, rgb(0x1e1f22));
    p.hline(header.x_range(), header.bottom() - 0.5, SEP);
    let at = |x, y| header.min + vec2(x, y);
    let color = match icon {
        HeaderIcon::Upload | HeaderIcon::Serial => crate::TEAL,
        HeaderIcon::Warning => rgb(0xdfbf93),
        HeaderIcon::Usb => MUTED,
    };
    let stroke = Stroke::new(1.35_f32, color);
    match icon {
        HeaderIcon::Upload => {
            p.line_segment([at(24., 25.), at(24., 14.5)], stroke);
            p.add(Shape::line(vec![at(19.5, 19.), at(24., 14.5), at(28.5, 19.)], stroke));
            p.line_segment([at(18.5, 27.5), at(29.5, 27.5)], stroke);
        }
        HeaderIcon::Serial => {
            p.rect_stroke(Rect::from_min_max(at(16.5, 14.5), at(31.5, 26.5)), 2., stroke, StrokeKind::Inside);
            p.add(Shape::line(vec![at(20., 18.5), at(22.5, 20.5), at(20., 22.5)], stroke));
            p.line_segment([at(24.5, 22.5), at(28.5, 22.5)], stroke);
        }
        HeaderIcon::Usb => {
            p.rect_stroke(Rect::from_min_max(at(19., 14.5), at(29., 22.)), 1., stroke, StrokeKind::Inside);
            p.line_segment([at(21.5, 22.), at(21.5, 26.)], stroke);
            p.line_segment([at(26.5, 22.), at(26.5, 26.)], stroke);
            p.line_segment([at(24., 26.), at(24., 28.)], stroke);
        }
        HeaderIcon::Warning => {
            p.add(Shape::closed_line(vec![at(24., 13.5), at(31.5, 27.), at(16.5, 27.)], stroke));
            p.line_segment([at(24., 18.), at(24., 22.5)], stroke);
            p.circle_filled(at(24., 24.8), 0.9, color);
        }
    }
    text(p, at(42., 20.5), Align2::LEFT_CENTER, title, 14., INK);
    if let Some(hint) = right_hint {
        text(p, header.right_center() - vec2(16., 0.), Align2::RIGHT_CENTER, hint, 11.5, MUTED);
    }
}

pub fn action_button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = if primary { BORDER } else { rgb(0x222326) };
        widgets.hovered.weak_bg_fill = rgb(if primary { 0x46484c } else { 0x292a2d });
        widgets.hovered.expansion = 0.;
        let color = if primary { INK } else { MUTED };
        let btn = Button::new(RichText::new(label).color(color)).min_size(vec2(76., 29.)).corner_radius(2);
        ui.add_enabled(enabled, btn)
    })
    .inner
}

pub fn target_card(ui: &mut Ui, rows: &[(&str, String, bool)]) {
    Frame::NONE.fill(FIELD).stroke(SEP).corner_radius(3).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        Grid::new("hardware-target-card")
            .num_columns(2)
            .spacing([18., 5.])
            .max_col_width((ui.available_width() - 110.).max(120.))
            .show(ui, |ui| {
                for (label, value, accent) in rows {
                    ui.label(RichText::new(*label).color(MUTED).size(12.));
                    let color = if *accent { crate::TEAL } else { INK };
                    ui.add(Label::new(RichText::new(value).monospace().color(color).size(12.5)).wrap())
                        .on_hover_text(value);
                    ui.end_row();
                }
            });
    });
}

/// A destination chosen in the toolbar popover.
pub enum Pick {
    Simulator,
    Port(Port),
}

/// Paints the simulator destination mark: a small diamond.
pub fn diamond(p: &Painter, center: Pos2, r: f32, color: Color32) {
    let points = vec![center - vec2(0., r), center + vec2(r, 0.), center + vec2(0., r), center - vec2(r, 0.)];
    p.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

fn simulator_row(ui: &mut Ui, selected: bool, available: bool) -> bool {
    let accent = if available { theme::SIM } else { MUTED };
    let resp = Frame::NONE
        .fill(if selected { rgb(0x1d2233) } else { FIELD })
        .stroke(Stroke::new(1_f32, if selected { accent } else { BORDER }))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (mark, _) = ui.allocate_exact_size(vec2(8., 14.), Sense::hover());
                diamond(ui.painter(), mark.center(), 4., accent);
                ui.label(
                    RichText::new("Simulator").color(if available { INK } else { MUTED }).size(12.5).strong(),
                );
                if selected {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("Selected").color(accent).size(11.));
                    });
                }
            });
            let sub = if available { "Offline · nothing touches USB" } else { "No simulator for this board" };
            ui.add(Label::new(RichText::new(sub).color(MUTED).size(11.)).truncate());
        })
        .response;
    let click = ui.interact(resp.rect, ui.id().with("port-pop-sim"), Sense::click());
    if click.hovered() && !selected {
        ui.painter().rect_stroke(resp.rect, 3., Stroke::new(1_f32, rgb(0x696b70)), StrokeKind::Inside);
    }
    click.clicked()
}

pub enum Ports {
    Loading(Receiver<Scan>),
    Ready(Scan),
}

impl Ports {
    pub fn load(ctx: &Context) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        match std::thread::Builder::new().name("usb-inventory".into()).spawn(move || {
            let _ = tx.send(discover().map_err(|e| e.to_string()));
            ctx.request_repaint();
        }) {
            Ok(_) => Self::Loading(rx),
            Err(e) => Self::Ready(Err(e.to_string())),
        }
    }

    pub fn poll(&mut self) {
        if let Self::Loading(rx) = self {
            match rx.try_recv() {
                Ok(rows) => *self = Self::Ready(rows),
                Err(TryRecvError::Disconnected) => *self = Self::Ready(Err("Scan interrupted".into())),
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, selected: &mut Option<Port>) -> bool {
        let width = 508.;
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        modal_header(ui, width, "USB serial ports", None, HeaderIcon::Usb);
        Frame::NONE
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(width - 32.);
                ui.spacing_mut().item_spacing = vec2(8., 8.);
                if let Some(port) = self.list_action(ui, Some("Select"), selected.as_ref()) {
                    *selected = Some(port);
                    return false;
                }
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    self.refresh(ui);
                    if selected.is_some() && action_button(ui, "Clear target", false, true).clicked() {
                        *selected = None;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        !action_button(ui, "Close", true, true).clicked()
                            && !ui.input(|i| i.key_pressed(Key::Escape))
                    })
                    .inner
                })
                .inner
            })
            .inner
    }

    /// Toolbar destination popover: the simulator, then USB ports. Picking only selects a
    /// destination; no port is opened. `current` is the selected port while the board is the
    /// destination.
    pub fn popover(
        &mut self,
        ui: &mut Ui,
        on_sim: bool,
        sim_available: bool,
        current: Option<&Port>,
    ) -> Option<Pick> {
        self.poll();
        let width = 336.;
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(6., 0.);
        // Header strip
        let (head, _) = ui.allocate_exact_size(vec2(width, 34.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(head, CornerRadius { nw: 3, ne: 3, ..Default::default() }, rgb(0x1e1f22));
        p.hline(head.x_range(), head.bottom() - 0.5, SEP);
        text(p, head.left_center() + vec2(12., 0.), Align2::LEFT_CENTER, "Run on", 12.5, INK);
        let refresh_rect = Rect::from_min_size(head.right_top() + vec2(-76., 5.), vec2(66., 24.));
        let mut refresh_pane = theme::pane(ui, refresh_rect, "port-pop-refresh");
        if refresh_pane
            .add_enabled(
                matches!(self, Self::Ready(_)),
                Button::new(RichText::new("Refresh").size(11.5).color(MUTED))
                    .min_size(refresh_rect.size())
                    .corner_radius(2),
            )
            .clicked()
        {
            *self = Self::load(ui.ctx());
        }

        let mut picked: Option<Pick> = None;
        Frame::NONE.inner_margin(Margin::symmetric(8, 8)).show(ui, |ui| {
            ui.set_width(width - 16.);
            ui.spacing_mut().item_spacing = vec2(6., 6.);
            if simulator_row(ui, on_sim, sim_available) {
                picked = Some(Pick::Simulator);
            }
            ui.add_space(2.);
            ui.label(RichText::new("USB board").color(MUTED).size(11.));
            match self {
                Self::Loading(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Scanning USB ports…").color(MUTED).size(12.));
                    });
                }
                Self::Ready(Err(error)) => {
                    ui.colored_label(Color32::LIGHT_RED, format!("Could not list ports. {error}"));
                }
                Self::Ready(Ok(rows)) => {
                    if rows.truncated {
                        ui.colored_label(rgb(0xdfbf93), "Scan limit reached. List is incomplete.");
                    }
                    if rows.skipped > 0 {
                        ui.colored_label(
                            rgb(0xdfbf93),
                            format!("Skipped {} unreadable device(s). Refresh to retry.", rows.skipped),
                        );
                    } else if rows.ports.is_empty() && !rows.truncated {
                        ui.label(
                            RichText::new("No USB serial boards found.\nPlug in a board and click Refresh.")
                                .color(MUTED)
                                .size(12.),
                        );
                    }
                    let complete = !rows.truncated && rows.skipped == 0;
                    ScrollArea::vertical().max_height(220.).show(ui, |ui| {
                        for port in &rows.ports {
                            let is_current = current.is_some_and(|c| c == port);
                            let valid = complete && port.driver.is_some();
                            let fill = if is_current { rgb(0x20282a) } else { FIELD };
                            let resp = Frame::NONE
                                .fill(fill)
                                .stroke(Stroke::new(1_f32, if is_current { crate::TEAL } else { BORDER }))
                                .corner_radius(3)
                                .inner_margin(Margin::symmetric(9, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let dot_color = if is_current {
                                            crate::TEAL
                                        } else if valid {
                                            MUTED
                                        } else {
                                            rgb(0xdfbf93)
                                        };
                                        let (dot, _) = ui.allocate_exact_size(vec2(8., 14.), Sense::hover());
                                        ui.painter().circle_filled(dot.center(), 3.2, dot_color);
                                        ui.label(
                                            RichText::new(friendly_bridge(port)).color(INK).size(12.5).strong(),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if is_current {
                                                ui.label(RichText::new("Selected").color(crate::TEAL).size(11.));
                                            } else {
                                                ui.monospace(
                                                    RichText::new(format!("/dev/{}", port.tty))
                                                        .color(MUTED)
                                                        .size(11.5),
                                                );
                                            }
                                        });
                                    });
                                    let sub = match &port.serial {
                                        Some(sn) => format!(
                                            "/dev/{} · {:04x}:{:04x} · SN {}",
                                            port.tty, port.vendor, port.product, sn
                                        ),
                                        None => format!(
                                            "/dev/{} · {:04x}:{:04x} · {}",
                                            port.tty,
                                            port.vendor,
                                            port.product,
                                            port.driver.as_deref().unwrap_or("Unknown driver")
                                        ),
                                    };
                                    ui.add(Label::new(RichText::new(sub).color(MUTED).size(11.)).truncate());
                                })
                                .response;
                            let click = ui.interact(
                                resp.rect,
                                ui.id().with(("port-pop-row", &port.tty)),
                                if valid { Sense::click() } else { Sense::hover() },
                            );
                            if valid && click.hovered() {
                                ui.painter().rect_stroke(
                                    resp.rect,
                                    3.,
                                    Stroke::new(1_f32, rgb(0x696b70)),
                                    StrokeKind::Inside,
                                );
                            }
                            if click.clicked() && valid {
                                picked = Some(Pick::Port(port.clone()));
                            } else if !valid {
                                click.on_hover_text("Check the driver and refresh the full port list.");
                            }
                        }
                    });
                }
            }
        });
        // Footer note
        let (foot, _) = ui.allocate_exact_size(vec2(width, 28.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(foot, CornerRadius { sw: 3, se: 3, ..Default::default() }, rgb(0x17181a));
        p.hline(foot.x_range(), foot.top() + 0.5, SEP);
        text(
            p,
            foot.left_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            "Ports stay closed until Upload or Connect",
            11.,
            MUTED,
        );
        picked
    }

    pub fn refresh(&mut self, ui: &mut Ui) {
        if action_button(ui, "Refresh", false, matches!(self, Self::Ready(_))).clicked() {
            *self = Self::load(ui.ctx());
        }
    }

    pub fn list_with(&mut self, ui: &mut Ui, action: &str) -> Option<Port> {
        self.list_action(ui, Some(action), None)
    }

    fn list_action(&mut self, ui: &mut Ui, action: Option<&str>, selected_port: Option<&Port>) -> Option<Port> {
        let mut selected = None;
        ui.label(
            RichText::new(
                "Refresh after connecting or unplugging a board. USB details cannot verify a board’s identity.",
            )
            .color(MUTED)
            .size(12.),
        );
        self.poll();
        ui.add_space(4.);
        match self {
            Self::Loading(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Reading Linux device information…");
                });
            }
            Self::Ready(Err(error)) => {
                ui.colored_label(Color32::LIGHT_RED, format!("Could not list USB serial ports. {error}"));
            }
            Self::Ready(Ok(rows)) => {
                if rows.truncated {
                    ui.colored_label(rgb(0xdfbf93), "Scan limit reached. The list is incomplete.");
                }
                if rows.skipped > 0 {
                    ui.colored_label(
                        rgb(0xdfbf93),
                        format!("Skipped {} due to missing or unreadable data. Refresh to retry.", rows.skipped),
                    );
                } else if rows.ports.is_empty() && !rows.truncated {
                    ui.label("No ttyACM or ttyUSB ports found. Check the USB cable and Linux driver.");
                }
                ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.42).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.;
                    for port in &rows.ports {
                        let is_current = selected_port.is_some_and(|c| c == port);
                        Frame::NONE
                            .fill(if is_current { rgb(0x20282a) } else { FIELD })
                            .stroke(Stroke::new(1_f32, if is_current { crate::TEAL } else { BORDER }))
                            .corner_radius(3)
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.strong(friendly_bridge(port));
                                    ui.label(
                                        RichText::new(format!("/dev/{}", port.tty)).monospace().color(crate::TEAL),
                                    );
                                    if let Some(label) = action {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            let valid =
                                                !rows.truncated && rows.skipped == 0 && port.driver.is_some();
                                            let btn_label =
                                                if is_current && label == "Select" { "Selected" } else { label };
                                            if action_button(ui, btn_label, is_current, valid)
                                                .on_disabled_hover_text(
                                                    "Check the driver and refresh the full port list.",
                                                )
                                                .clicked()
                                            {
                                                selected = Some(port.clone());
                                            }
                                        });
                                    }
                                });
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "{:04x}:{:04x} · {} · USB serial number · {}",
                                            port.vendor,
                                            port.product,
                                            port.driver.as_deref().unwrap_or("Unknown driver"),
                                            port.serial.as_deref().unwrap_or("Unavailable")
                                        ))
                                        .color(MUTED)
                                        .size(11.5),
                                    )
                                    .wrap(),
                                );
                            });
                    }
                });
            }
        }
        selected
    }
}
