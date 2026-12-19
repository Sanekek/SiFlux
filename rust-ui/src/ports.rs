use eframe::egui::*;
use embedded_lab::desktop::ports::{Inventory, Port, discover};
use std::sync::mpsc::{self, Receiver, TryRecvError};

type Scan = Result<Inventory, String>;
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

    pub fn show(&mut self, ui: &mut Ui) -> bool {
        ui.heading("USB serial ports");
        self.list(ui, false);
        ui.separator();
        ui.horizontal(|ui| {
            self.refresh(ui);
            !ui.button("Close").clicked() && !ui.input(|i| i.key_pressed(Key::Escape))
        })
        .inner
    }

    pub fn refresh(&mut self, ui: &mut Ui) {
        if ui.add_enabled(matches!(self, Self::Ready(_)), Button::new("Refresh")).clicked() {
            *self = Self::load(ui.ctx());
        }
    }

    pub fn list(&mut self, ui: &mut Ui, picking: bool) -> Option<Port> {
        self.list_action(ui, picking.then_some("Review…"))
    }

    pub fn list_with(&mut self, ui: &mut Ui, action: &str) -> Option<Port> {
        self.list_action(ui, Some(action))
    }

    fn list_action(&mut self, ui: &mut Ui, action: Option<&str>) -> Option<Port> {
        let mut selected = None;
        ui.label("Refresh after connecting or unplugging a device. USB details cannot verify a board’s identity.");
        if let Self::Loading(rx) = self {
            match rx.try_recv() {
                Ok(rows) => *self = Self::Ready(rows),
                Err(TryRecvError::Disconnected) => *self = Self::Ready(Err("Scan interrupted".into())),
                Err(TryRecvError::Empty) => {}
            }
        }
        ui.add_space(8.);
        match self {
            Self::Loading(_) => {
                ui.label("Reading Linux device information…");
            }
            Self::Ready(Err(error)) => {
                ui.colored_label(Color32::LIGHT_RED, format!("Could not list USB serial ports. {error}"));
            }
            Self::Ready(Ok(rows)) => {
                if rows.truncated {
                    ui.colored_label(Color32::YELLOW, "Scan limit reached. The list is incomplete.");
                }
                if rows.skipped > 0 {
                    ui.colored_label(
                        Color32::YELLOW,
                        format!("Skipped {} due to missing or unreadable data. Refresh to retry.", rows.skipped),
                    );
                } else if rows.ports.is_empty() && !rows.truncated {
                    ui.label("No ttyACM or ttyUSB ports found. Check the USB cable and Linux driver.");
                }
                ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.45).show(ui, |ui| {
                    for port in &rows.ports {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.strong(format!("/dev/{}", port.tty));
                            ui.monospace(format!("{:04x}:{:04x}", port.vendor, port.product));
                            ui.label(port.driver.as_deref().unwrap_or("Unknown driver"));
                            if let Some(label) = action {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let valid = !rows.truncated && rows.skipped == 0 && port.driver.is_some();
                                    if ui
                                        .add_enabled(valid, Button::new(label))
                                        .on_disabled_hover_text("Check the driver and refresh the full port list.")
                                        .clicked()
                                    {
                                        selected = Some(port.clone());
                                    }
                                });
                            }
                        });
                        ui.add(
                            Label::new(format!(
                                "USB serial number · {}",
                                port.serial.as_deref().unwrap_or("Unavailable")
                            ))
                            .wrap(),
                        );
                    }
                });
            }
        }
        selected
    }
}
